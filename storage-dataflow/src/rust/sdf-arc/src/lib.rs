//! ARC offset estimator and pacer slices (W6.18).
//!
//! `OffsetEstimator` mirrors Algorithm 1/2, `Pacer`/`Scheduler` mirror the
//! release queue and QG drain over preallocated slot storage, and `Sidecar`
//! mirrors the C sidecar's pump, one-pump mode flips, pending-slot retention,
//! and W6.10 shadow epoch/record/statistics semantics. The Rust arm is not yet
//! exported through the public ABI; the C pacer remains the default and the
//! C sidecar remains the production implementation until the FFI, renderer,
//! and endpoint slices land.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod ffi;
pub mod heap;
pub mod pacer;
pub mod scheduler;
pub mod sidecar;

pub(crate) const ARC_SANE_NS: u64 = 10_000_000_000;

/// Nearest-rank percentile over the first `n` samples (the C
/// `arc_res_pctl` rule, including its `+ 0.5` index rounding).
pub(crate) fn percentile(samples: &[u64], n: usize, p: f64) -> f64 {
    if n == 0 {
        return 0.0;
    }
    let take = n.min(samples.len());
    let mut copy = [0u64; 256];
    copy[..take].copy_from_slice(&samples[..take]);
    copy[..take].sort_unstable();
    let index = (((take - 1) as f64) * p + 0.5) as usize;
    copy[index.min(take - 1)] as f64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ArcMode {
    Base,
    Q,
    QG,
    Immediate,
}

#[derive(Clone, Copy, Debug)]
pub struct ArcParams {
    pub rho_u: f64,
    pub rho_l: f64,
    pub lambda_u: f64,
    pub lambda_l: f64,
    pub u_ns: u64,
    pub delta_ns: u64,
    pub gamma_ns: u64,
    pub j_ns: u64,
    pub g_ns: u64,
    pub t_idle_ns: u64,
    pub mode: ArcMode,
    pub min_smooth_bytes: usize,
    pub budget_ns: u64,
    /// Paper 9.2 auto parameters: U from RTT, delta/G from windows.
    pub auto_params: bool,
    pub c_u: f64,
    pub c_delta: f64,
    pub rtt_sm_ns: u64,
}

impl Default for ArcParams {
    fn default() -> Self {
        Self {
            rho_u: 0.5,
            rho_l: 1.5,
            lambda_u: 0.05,
            lambda_l: 0.03,
            u_ns: 100_000_000,
            delta_ns: 50_000_000,
            gamma_ns: 16_666_667,
            j_ns: 0,
            g_ns: 50_000_000,
            t_idle_ns: 1_000_000_000,
            mode: ArcMode::QG,
            min_smooth_bytes: 0,
            budget_ns: 0,
            auto_params: false,
            c_u: 1.0,
            c_delta: 1.0,
            rtt_sm_ns: 0,
        }
    }
}

impl ArcParams {
    fn validate(&self) -> Result<(), &'static str> {
        if !(0.0..=1.0).contains(&self.rho_u) || !(0.0..=2.0).contains(&self.rho_l) {
            return Err("rho out of range");
        }
        if !(0.0..=1.0).contains(&self.lambda_u) || !(0.0..=0.1).contains(&self.lambda_l) {
            return Err("lambda out of range");
        }
        if self.u_ns == 0 {
            return Err("U must be positive");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Schedule {
    pub block_n: u64,
    pub seq: u64,
    pub s_n: u64,
    pub a_n: u64,
    pub d: f64,
    pub e: f64,
    pub t_n: u64,
    pub len: u32,
    /// Mirror of C `scheduled_now`: 0 scheduled, 1 IMMEDIATE, 2 bypass.
    pub how: u8,
}

pub struct OffsetEstimator {
    params: ArcParams,
    d: f64,
    e: f64,
    tau_last_ns: u64,
    initialized: bool,
    block_n: u64,
    idle_reanchors: u64,
    s_n_rejects: u64,
    delta_win: [u64; 64],
    delta_pos: usize,
    delta_n: usize,
    reorder_win: [u64; 64],
    reorder_pos: usize,
    reorder_n: usize,
    prev_a: u64,
    have_prev_a: bool,
    blocks_since_param: u64,
}

impl OffsetEstimator {
    pub fn new(params: ArcParams) -> Result<Self, &'static str> {
        params.validate()?;
        Ok(Self {
            params,
            d: 0.0,
            e: 0.0,
            tau_last_ns: 0,
            initialized: false,
            block_n: 0,
            idle_reanchors: 0,
            s_n_rejects: 0,
            delta_win: [0; 64],
            delta_pos: 0,
            delta_n: 0,
            reorder_win: [0; 64],
            reorder_pos: 0,
            reorder_n: 0,
            prev_a: 0,
            have_prev_a: false,
            blocks_since_param: 0,
        })
    }

    pub fn d(&self) -> f64 {
        self.d
    }

    pub fn e(&self) -> f64 {
        self.e
    }

    pub fn idle_reanchors(&self) -> u64 {
        self.idle_reanchors
    }

    pub fn s_n_rejects(&self) -> u64 {
        self.s_n_rejects
    }

    pub fn u_ns(&self) -> u64 {
        self.params.u_ns
    }

    pub fn delta_ns(&self) -> u64 {
        self.params.delta_ns
    }

    pub fn g_ns(&self) -> u64 {
        self.params.g_ns
    }

    pub fn set_rtt(&mut self, rtt_sm_ns: u64) {
        self.params.rtt_sm_ns = rtt_sm_ns;
    }

    pub fn set_mode(&mut self, mode: ArcMode) {
        self.params.mode = mode;
    }

    fn auto_params(&mut self) {
        if !self.params.auto_params {
            return;
        }
        if self.params.rtt_sm_ns > 0 {
            let u = self.params.c_u * self.params.rtt_sm_ns as f64;
            self.params.u_ns = u.clamp(50e6, 200e6) as u64;
        }
        if self.delta_n >= 32 {
            let q95 = percentile(&self.delta_win, self.delta_n, 0.95);
            let q50 = percentile(&self.delta_win, self.delta_n, 0.50);
            let d = self.params.c_delta * (q95 - q50);
            if d > 1e3 {
                self.params.delta_ns = d.clamp(30e6, 100e6) as u64;
            }
        }
        if self.reorder_n >= 16 {
            let g = percentile(&self.reorder_win, self.reorder_n, 0.95);
            if g > 1e6 {
                self.params.g_ns = g.clamp(20e6, 200e6) as u64;
            }
        }
    }

    pub fn on_arrival(&mut self, s_n: u64, a_n: u64, len: usize) -> Schedule {
        let p = self.params;
        let block_n = self.block_n;
        self.block_n += 1;

        if p.mode == ArcMode::Immediate {
            return Schedule {
                block_n,
                seq: 0,
                len: u32::try_from(len).unwrap_or(u32::MAX),
                how: 1,
                s_n,
                a_n,
                d: self.d,
                e: self.e,
                t_n: a_n,
            };
        }
        if len < p.min_smooth_bytes {
            return Schedule {
                block_n,
                seq: 0,
                len: u32::try_from(len).unwrap_or(u32::MAX),
                how: 2,
                s_n,
                a_n,
                d: self.d,
                e: self.e,
                t_n: a_n,
            };
        }
        if a_n < s_n && s_n - a_n > ARC_SANE_NS {
            self.s_n_rejects += 1;
            return Schedule {
                block_n,
                seq: 0,
                len: u32::try_from(len).unwrap_or(u32::MAX),
                how: 0,
                s_n,
                a_n,
                d: self.d,
                e: self.e,
                t_n: a_n,
            };
        }

        if !self.initialized {
            self.d = (a_n.saturating_sub(s_n)) as f64;
            self.e = self.d + p.gamma_ns as f64 / 2.0;
            self.tau_last_ns = a_n;
            self.initialized = true;
        } else if a_n >= self.tau_last_ns && a_n - self.tau_last_ns >= p.t_idle_ns {
            self.d = (a_n.saturating_sub(s_n)) as f64;
            self.e = self.d + p.gamma_ns as f64 / 2.0;
            self.tau_last_ns = a_n;
            self.idle_reanchors += 1;
        } else {
            self.tau_last_ns = a_n;
        }

        // Inter-arrival windows feed the paper 9.2 auto parameters.
        if self.have_prev_a {
            let delta = a_n as i64 - self.prev_a as i64;
            if delta >= 0 {
                self.delta_win[self.delta_pos] = delta as u64;
                self.delta_pos = (self.delta_pos + 1) % 64;
                self.delta_n = (self.delta_n + 1).min(64);
            } else {
                self.reorder_win[self.reorder_pos] = (-delta) as u64;
                self.reorder_pos = (self.reorder_pos + 1) % 64;
                self.reorder_n = (self.reorder_n + 1).min(64);
            }
        }
        self.prev_a = a_n;
        self.have_prev_a = true;
        let trigger = self.blocks_since_param >= 128;
        self.blocks_since_param += 1;
        if trigger {
            self.blocks_since_param = 0;
            self.auto_params();
        }
        // auto_params may have changed U/delta/G; C reads the state live.
        let p = self.params;

        let x = a_n as f64 - (s_n as f64 + self.d);
        let u = p.u_ns as f64;
        if x > 0.0 {
            let clipped = x.clamp(0.0, u);
            let y = (clipped / u).powf(p.rho_u) * u;
            self.d += p.lambda_u * y;
        } else if x + p.j_ns as f64 <= 0.0 {
            let clipped = (x + p.j_ns as f64).abs().clamp(0.0, u);
            let y = -((clipped / u).powf(p.rho_l) * u);
            self.d += p.lambda_l * y;
        }

        let dmax = (a_n.saturating_sub(s_n)) as f64 + p.delta_ns as f64;
        self.d = self.d.min(dmax).max(0.0);

        if p.mode >= ArcMode::Q && (self.d > self.e || self.e - p.gamma_ns as f64 > self.d) {
            self.e = self.d + p.gamma_ns as f64 / 2.0;
        }
        let offset = if p.mode >= ArcMode::Q { self.e } else { self.d };
        // C truncates the double rather than rounding it.
        let projected = s_n as f64 + offset + p.j_ns as f64;
        let t_n = a_n.max(projected.max(0.0) as u64);
        Schedule {
            block_n,
            seq: 0,
            len: u32::try_from(len).unwrap_or(u32::MAX),
            how: 0,
            s_n,
            a_n,
            d: self.d,
            e: self.e,
            t_n,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid() -> ArcParams {
        ArcParams {
            rho_u: 1.0,
            rho_l: 1.0,
            lambda_u: 0.16,
            lambda_l: 0.04,
            u_ns: 100_000_000,
            delta_ns: 100_000_000,
            j_ns: 0,
            gamma_ns: 16_666_667,
            g_ns: 50_000_000,
            t_idle_ns: 1_000_000_000_000,
            mode: ArcMode::QG,
            min_smooth_bytes: 0,
            budget_ns: 0,
            auto_params: false,
            c_u: 1.0,
            c_delta: 1.0,
            rtt_sm_ns: 0,
        }
    }

    #[test]
    fn linear_cycle_matches_c_fixed_point() {
        let mut sim = OffsetEstimator::new(solid()).unwrap();
        let mut schedules = Vec::new();
        for index in 0..500u64 {
            let delay = if index % 2 == 0 {
                100_000_000
            } else {
                70_000_000
            };
            let s_n = index * 1_000_000;
            schedules.push(sim.on_arrival(s_n, s_n + delay, 64));
        }
        let high = schedules[schedules.len() - 2].d;
        let low = schedules[schedules.len() - 1].d;
        assert!((high - 94_793_388.43).abs() < 1.0);
        assert!((low - 93_801_652.89).abs() < 1.0);
        assert!((schedules[schedules.len() - 1].e - 108_333_333.5).abs() < 1.0);
    }

    #[test]
    fn initialization_and_base_mode() {
        let mut sim = OffsetEstimator::new(solid()).unwrap();
        let schedule = sim.on_arrival(0, 50_000_000, 64);
        assert_eq!(schedule.d, 50_000_000.0);
        assert_eq!(schedule.e, 58_333_333.5);
        assert_eq!(schedule.t_n, 58_333_333);

        let base = ArcParams {
            mode: ArcMode::Base,
            ..solid()
        };
        let mut base_sim = OffsetEstimator::new(base).unwrap();
        assert_eq!(base_sim.on_arrival(0, 50_000_000, 64).t_n, 50_000_000);
    }

    #[test]
    fn idle_and_absurd_stamps() {
        let params = ArcParams {
            t_idle_ns: 100_000_000,
            ..solid()
        };
        let mut sim = OffsetEstimator::new(params).unwrap();
        sim.on_arrival(0, 50_000_000, 64);
        sim.on_arrival(1_000_000_000, 1_020_000_000, 64);
        assert_eq!(sim.idle_reanchors(), 1);
        assert_eq!(sim.d(), 20_000_000.0);

        let mut absurd = OffsetEstimator::new(solid()).unwrap();
        let first = absurd.on_arrival(0, 50_000_000, 64);
        let rejected = absurd.on_arrival(20_000_000_000, 1_000_000_000, 64);
        assert_eq!(absurd.s_n_rejects(), 1);
        assert_eq!(rejected.d, first.d);
        assert_eq!(rejected.t_n, 1_000_000_000);
    }

    #[test]
    fn small_entry_bypass() {
        let params = ArcParams {
            min_smooth_bytes: 1024,
            ..solid()
        };
        let mut sim = OffsetEstimator::new(params).unwrap();
        assert_eq!(sim.on_arrival(0, 50_000_000, 64).t_n, 50_000_000);
    }

    #[test]
    fn auto_rtt_sets_u_at_the_parameter_window() {
        let mut params = solid();
        params.auto_params = true;
        params.rtt_sm_ns = 100_000_000;
        let mut sim = OffsetEstimator::new(params).unwrap();
        for index in 0..129u64 {
            let a_n = 1_000_000_000 + index * 10_000_000;
            sim.on_arrival(a_n, a_n + 10_000_000, 64);
        }
        assert_eq!(sim.u_ns(), 100_000_000);
    }

    #[test]
    fn auto_delta_and_guard_follow_the_windows() {
        let mut params = solid();
        params.auto_params = true;
        let mut sim = OffsetEstimator::new(params).unwrap();
        let mut a_n = 1_000_000_000u64;
        for index in 0..129u64 {
            let gap = if index >= 124 {
                100_000_000
            } else {
                10_000_000
            };
            sim.on_arrival(a_n, a_n + 10_000_000, 64);
            a_n += gap;
        }
        // The last window holds 61x10ms and 3x100ms: q95-q50 = 90ms.
        assert_eq!(sim.delta_ns(), 90_000_000);

        let mut params = solid();
        params.auto_params = true;
        let mut sim = OffsetEstimator::new(params).unwrap();
        let mut a_n = 1_000_000_000i64;
        for index in 0..129u64 {
            sim.on_arrival(a_n as u64, a_n as u64, 64);
            a_n += if index % 2 == 0 {
                10_000_000
            } else {
                -5_000_000
            };
        }
        // Reorder q95 = 5ms clamps the guard up to its 20ms floor.
        assert_eq!(sim.g_ns(), 20_000_000);
    }

    #[test]
    fn invalid_params_rejected() {
        assert!(OffsetEstimator::new(ArcParams { u_ns: 0, ..solid() }).is_err());
        assert!(OffsetEstimator::new(ArcParams {
            lambda_l: 1.0,
            ..solid()
        })
        .is_err());
    }
}
