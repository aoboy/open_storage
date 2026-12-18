//! C ABI exports for the Rust ARC sidecar (W6.18).
//!
//! This module defines the thirteen sidecar symbols of `include/sdf/arc.h`
//! plus the test-only apply observer. The seven pacer symbols stay C-owned in
//! this slice: their Rust definitions need the auto-parameter/budget counters
//! and caller-memory placement to match the C golden stats first.
//!
//! The singleton serialises control/pump through one mutex. Submission
//! pushes into a lock-free SPSC ingress shared with the sidecar, so apply
//! work never blocks the recovery thread; only concurrent producers
//! serialise, and a full ring returns `-EAGAIN`.
//!
//! Every export contains panics. A panic returns the function's error code or
//! a zeroed value and never crosses the FFI boundary.

#![allow(unsafe_code)]

use core::ffi::{c_char, c_int, c_uint, c_ulonglong, c_void, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use sdf_arc::ffi::{arc_cfg_t, arc_shadow_record_t, arc_shadow_stats_t, arc_stats_t, FILE};
use sdf_arc::scheduler::SchedulerStats;
use sdf_arc::sidecar::{
    Counters, Histogram, Ingress, ShadowRecord, ShadowStats, Sidecar, SidecarConfig, SidecarMode,
    SubmitError,
};
use sdf_arc::{ArcMode, ArcParams};

const EAGAIN: c_int = 11;
const EEXIST: c_int = 17;
const EINVAL: c_int = 22;

type Observer = unsafe extern "C" fn(*mut c_void, *const c_void, usize, u64);

struct State {
    sidecar: Sidecar,
    observer: Option<Observer>,
    observer_ctx: usize,
    /// `sdf_metrics_endpoint_t *` as usize so the state stays `Send`.
    endpoint: usize,
}

static SIDECAR: Mutex<Option<State>> = Mutex::new(None);
/// Producer handle: submission clones this Arc and pushes without the pump
/// mutex, so apply work never blocks the recovery thread.
static INGRESS: Mutex<Option<Arc<Ingress>>> = Mutex::new(None);
/// The C sidecar keeps `applied` and the requested mode inspectable after
/// stop(); the Rust state is dropped, so the last values are mirrored here.
static LAST_APPLIED: AtomicU64 = AtomicU64::new(0);
/// Test-only clock override; `None` uses `sdf_now_ns`.
type ClockFn = unsafe extern "C" fn(*mut c_void) -> u64;
static CLOCK: Mutex<Option<(ClockFn, usize)>> = Mutex::new(None);

fn now_ns() -> u64 {
    let entry = *CLOCK.lock().unwrap_or_else(|p| p.into_inner());
    match entry {
        Some((clock, ctx)) => unsafe { clock(ctx as *mut c_void) },
        None => unsafe { sdf_now_ns() },
    }
}
static LAST_MODE: AtomicI32 = AtomicI32::new(0);

extern "C" {
    fn sdf_now_ns() -> u64;
    fn fprintf(stream: *mut FILE, format: *const c_char, ...) -> c_int;
    fn sdf_metrics_endpoint_start(
        addr: *const c_char,
        render: unsafe extern "C" fn(*mut c_void, *mut FILE) -> c_int,
        ud: *mut c_void,
    ) -> *mut c_void;
    fn sdf_metrics_endpoint_stop(endpoint: *mut c_void);
}

fn guard<T>(default: T, body: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => default,
    }
}

fn lock() -> MutexGuard<'static, Option<State>> {
    SIDECAR
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn arc_mode(value: c_int) -> Option<ArcMode> {
    match value {
        0 => Some(ArcMode::Base),
        1 => Some(ArcMode::Q),
        2 => Some(ArcMode::QG),
        3 => Some(ArcMode::Immediate),
        _ => None,
    }
}

fn sidecar_mode(value: c_int) -> Option<SidecarMode> {
    match value {
        0 => Some(SidecarMode::Shadow),
        1 => Some(SidecarMode::Live),
        2 => Some(SidecarMode::Killed),
        _ => None,
    }
}

fn sidecar_mode_int(mode: SidecarMode) -> c_int {
    match mode {
        SidecarMode::Shadow => 0,
        SidecarMode::Live => 1,
        SidecarMode::Killed => 2,
    }
}

fn switch(value: bool) -> c_int {
    if value {
        1
    } else {
        0
    }
}

/// Mirror `cfg_defaults`: a zero paper parameter means "use the default".
/// `J` and `min_smooth_bytes` keep zero as a valid explicit setting.
fn params(cfg: &arc_cfg_t) -> ArcParams {
    let defaults = ArcParams::default();
    ArcParams {
        rho_u: if cfg.rho_u == 0.0 {
            defaults.rho_u
        } else {
            cfg.rho_u
        },
        rho_l: if cfg.rho_l == 0.0 {
            defaults.rho_l
        } else {
            cfg.rho_l
        },
        lambda_u: if cfg.lambda_u == 0.0 {
            defaults.lambda_u
        } else {
            cfg.lambda_u
        },
        lambda_l: if cfg.lambda_l == 0.0 {
            defaults.lambda_l
        } else {
            cfg.lambda_l
        },
        u_ns: if cfg.U == 0 { defaults.u_ns } else { cfg.U },
        delta_ns: if cfg.delta == 0 {
            defaults.delta_ns
        } else {
            cfg.delta
        },
        gamma_ns: if cfg.gamma == 0 {
            defaults.gamma_ns
        } else {
            cfg.gamma
        },
        j_ns: cfg.J,
        g_ns: if cfg.G == 0 { defaults.g_ns } else { cfg.G },
        t_idle_ns: if cfg.T_idle_ns == 0 {
            defaults.t_idle_ns
        } else {
            cfg.T_idle_ns
        },
        mode: arc_mode(cfg.mode as c_int).unwrap_or(ArcMode::QG),
        min_smooth_bytes: if cfg.min_smooth_bytes == 0 {
            64
        } else {
            cfg.min_smooth_bytes as usize
        },
        budget_ns: cfg.budget_ns,
        auto_params: cfg.auto_params != 0,
        c_u: if cfg.c_U == 0.0 { 1.0 } else { cfg.c_U },
        c_delta: if cfg.c_delta == 0.0 { 1.0 } else { cfg.c_delta },
        rtt_sm_ns: cfg.rtt_sm_ns,
    }
}

fn stats_c(stats: &SchedulerStats, d: f64, e: f64) -> arc_stats_t {
    arc_stats_t {
        D: d,
        E: e,
        releases: stats.releases,
        in_flight: stats.heap_depth as u64,
        heap_depth: stats.heap_depth,
        idle_reanchors: stats.idle_reanchors,
        guard_waits: stats.guard_waits,
        guard_timeouts: stats.guard_timeouts,
        s_n_rejects: stats.s_n_rejects,
        delta_clamps: stats.delta_clamps,
        budget_alerts: stats.budget_alerts,
        added_count: stats.added_count,
        added_p50_ns: stats.added_p50_ns,
        added_p95_ns: stats.added_p95_ns,
        added_p99_ns: stats.added_p99_ns,
        interval_error_max_ns: stats.interval_error_max_ns,
    }
}

fn line_u64(out: *mut FILE, name: &CStr, value: u64) {
    unsafe {
        fprintf(
            out,
            c"%s %llu\n".as_ptr(),
            name.as_ptr(),
            value as c_ulonglong,
        );
    }
}

fn line_u32(out: *mut FILE, name: &CStr, value: u32) {
    unsafe {
        fprintf(out, c"%s %u\n".as_ptr(), name.as_ptr(), value as c_uint);
    }
}

fn line_int(out: *mut FILE, name: &CStr, value: c_int) {
    unsafe {
        fprintf(out, c"%s %d\n".as_ptr(), name.as_ptr(), value);
    }
}

fn line_f64(out: *mut FILE, name: &CStr, value: f64) {
    unsafe {
        fprintf(out, c"%s %.0f\n".as_ptr(), name.as_ptr(), value);
    }
}

/// A full series name with labels already attached, followed by a count.
fn label_line(out: *mut FILE, name: &CStr, value: u64) {
    unsafe {
        fprintf(
            out,
            c"%s %llu\n".as_ptr(),
            name.as_ptr(),
            value as c_ulonglong,
        );
    }
}

fn type_line(out: *mut FILE, text: &CStr) {
    unsafe {
        fprintf(out, c"%s\n".as_ptr(), text.as_ptr());
    }
}

fn render_histogram(out: *mut FILE, name: &CStr, histogram: &Histogram) {
    let mut cumulative = 0u64;
    for index in 0..31 {
        cumulative += histogram.bucket(index);
        unsafe {
            fprintf(
                out,
                c"%s_bucket{le=\"%llu\"} %llu\n".as_ptr(),
                name.as_ptr(),
                Histogram::bucket_bound(index) as c_ulonglong,
                cumulative as c_ulonglong,
            );
        }
    }
    unsafe {
        fprintf(
            out,
            c"%s_bucket{le=\"+Inf\"} %llu\n".as_ptr(),
            name.as_ptr(),
            histogram.count() as c_ulonglong,
        );
        fprintf(
            out,
            c"%s_sum %.17g\n".as_ptr(),
            name.as_ptr(),
            histogram.sum() as f64,
        );
        fprintf(
            out,
            c"%s_count %llu\n".as_ptr(),
            name.as_ptr(),
            histogram.count() as c_ulonglong,
        );
    }
}

fn render_locked(state: &State, out: *mut FILE) -> c_int {
    let sidecar = &state.sidecar;
    let stats = sidecar.stats();
    let shadow = sidecar.shadow_stats();
    let counters: Counters = sidecar.counters();

    line_u64(out, c"sdf_arc_releases_total", stats.releases);
    line_int(out, c"sdf_arc_mode", sidecar_mode_int(sidecar.mode()));
    line_int(
        out,
        c"sdf_arc_kill_switch",
        switch(sidecar.applied_mode() == SidecarMode::Killed),
    );
    line_f64(out, c"sdf_arc_D_ns", sidecar.d());
    line_f64(out, c"sdf_arc_E_ns", sidecar.e());
    line_u32(out, c"sdf_arc_heap_depth", stats.heap_depth);
    line_u64(out, c"sdf_arc_guard_waits_total", stats.guard_waits);
    line_f64(out, c"sdf_arc_added_latency_p99_ns", stats.added_p99_ns);
    line_u64(out, c"sdf_arc_accepted_total", counters.accepted);
    label_line(
        out,
        c"sdf_arc_caller_refused_total{reason=\"ring_full\"}",
        counters.caller_refused,
    );
    label_line(
        out,
        c"sdf_arc_dropped_total{reason=\"invalid_input\"}",
        counters.invalid,
    );
    label_line(
        out,
        c"sdf_arc_dropped_total{reason=\"engine\"}",
        counters.engine,
    );
    line_u32(out, c"sdf_arc_shadow_active", shadow.active);
    line_u64(out, c"sdf_arc_shadow_epoch", shadow.epoch);
    line_u32(out, c"sdf_arc_shadow_schedule_mode", shadow.schedule_mode);
    line_u64(
        out,
        c"sdf_arc_shadow_schedule_releases_total",
        shadow.schedule_releases,
    );
    line_u64(
        out,
        c"sdf_arc_shadow_immediate_applies_total",
        shadow.immediate_applies,
    );
    line_u64(
        out,
        c"sdf_arc_shadow_schedule_samples_total",
        shadow.schedule_samples,
    );
    line_u64(
        out,
        c"sdf_arc_shadow_budget_alerts_total",
        shadow.budget_alerts,
    );
    line_u64(
        out,
        c"sdf_arc_shadow_scheduled_backlog",
        shadow.scheduled_backlog,
    );
    line_u32(out, c"sdf_arc_shadow_record_count", shadow.record_count);
    line_f64(
        out,
        c"sdf_arc_shadow_added_latency_p50_ns",
        shadow.added_p50_ns,
    );
    line_f64(
        out,
        c"sdf_arc_shadow_added_latency_p95_ns",
        shadow.added_p95_ns,
    );
    line_f64(
        out,
        c"sdf_arc_shadow_added_latency_p99_ns",
        shadow.added_p99_ns,
    );

    type_line(out, c"# TYPE sdf_arc_release_batch_size histogram");
    render_histogram(
        out,
        c"sdf_arc_release_batch_size",
        sidecar.release_batch_histogram(),
    );
    type_line(out, c"# TYPE sdf_arc_live_added_latency_ns histogram");
    render_histogram(
        out,
        c"sdf_arc_live_added_latency_ns",
        sidecar.live_added_histogram(),
    );
    type_line(out, c"# TYPE sdf_arc_shadow_added_latency_ns histogram");
    render_histogram(
        out,
        c"sdf_arc_shadow_added_latency_ns",
        sidecar.shadow_added_histogram(),
    );
    0
}

/// # Safety
/// `cfg` must be null or point to a readable `arc_cfg_t`.
#[no_mangle]
pub unsafe extern "C" fn arc_sidecar_start(cfg: *const arc_cfg_t, mode: c_int) -> c_int {
    guard(-EINVAL, || {
        if cfg.is_null() {
            return -EINVAL;
        }
        let Some(mode) = sidecar_mode(mode) else {
            return -EINVAL;
        };
        let cfg = unsafe { &*cfg };
        if cfg.entry_max == 0 || cfg.entry_max > (1 << 20) {
            return -EINVAL;
        }
        let old = lock().take();
        if let Some(old) = old {
            if old.endpoint != 0 {
                unsafe { sdf_metrics_endpoint_stop(old.endpoint as *mut c_void) };
            }
            drop(old);
        }
        let config = SidecarConfig {
            capacity: cfg.capacity as usize,
            entry_max: cfg.entry_max as usize,
            batch_max: cfg.batch_max as usize,
            budget_ns: cfg.budget_ns,
        };
        match Sidecar::start(params(cfg), config, mode) {
            Ok(sidecar) => {
                LAST_APPLIED.store(0, Ordering::Relaxed);
                LAST_MODE.store(sidecar_mode_int(mode), Ordering::Relaxed);
                let ingress = sidecar.ingress();
                *lock() = Some(State {
                    sidecar,
                    observer: None,
                    observer_ctx: 0,
                    endpoint: 0,
                });
                *INGRESS.lock().unwrap_or_else(|p| p.into_inner()) = Some(ingress);
                0
            }
            Err(_) => -EINVAL,
        }
    })
}

/// # Safety
/// `entry` must be null or point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn arc_sidecar_submit(
    entry: *const c_void,
    len: usize,
    producer_ts: u64,
) -> c_int {
    guard(-EINVAL, || {
        if entry.is_null() && len > 0 {
            return -EINVAL;
        }
        let ingress = INGRESS.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(ingress) = ingress else {
            return -EINVAL;
        };
        let bytes = if len == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(entry as *const u8, len) }
        };
        match ingress.submit(bytes, producer_ts) {
            Ok(()) => 0,
            Err(SubmitError::Full) => -EAGAIN,
            Err(SubmitError::Invalid) => -EINVAL,
        }
    })
}

#[no_mangle]
pub extern "C" fn arc_sidecar_pump_once() -> c_int {
    guard(-EINVAL, || {
        let mut state = lock();
        let Some(state) = state.as_mut() else {
            return -EINVAL;
        };
        let now = now_ns();
        let State {
            sidecar,
            observer,
            observer_ctx,
            ..
        } = state;
        let observer = *observer;
        let ctx = *observer_ctx as *mut c_void;
        let mut apply = |bytes: &[u8], release_ts: u64| {
            if let Some(callback) = observer {
                unsafe {
                    callback(
                        ctx,
                        bytes.as_ptr() as *const c_void,
                        bytes.len(),
                        release_ts,
                    );
                }
            }
        };
        match sidecar.pump_once(now, &mut apply) {
            Ok(count) => count.min(c_int::MAX as usize) as c_int,
            Err(_) => -EINVAL,
        }
    })
}

#[no_mangle]
pub extern "C" fn arc_sidecar_stop() {
    guard((), || {
        let (endpoint, state) = {
            let mut guard = lock();
            let endpoint = guard.as_ref().map(|state| state.endpoint).unwrap_or(0);
            if let Some(state) = guard.as_mut() {
                state.endpoint = 0;
            }
            (endpoint, guard.take())
        };
        if let Some(mut state) = state {
            let State {
                sidecar,
                observer,
                observer_ctx,
                ..
            } = &mut state;
            let observer = *observer;
            let ctx = *observer_ctx as *mut c_void;
            let mut apply = |bytes: &[u8], release_ts: u64| {
                if let Some(callback) = observer {
                    unsafe {
                        callback(
                            ctx,
                            bytes.as_ptr() as *const c_void,
                            bytes.len(),
                            release_ts,
                        );
                    }
                }
            };
            let now = now_ns();
            let _ = sidecar.shutdown(now, &mut apply);
            LAST_APPLIED.store(sidecar.applied(), Ordering::Relaxed);
            LAST_MODE.store(sidecar_mode_int(sidecar.mode()), Ordering::Relaxed);
        }
        *INGRESS.lock().unwrap_or_else(|p| p.into_inner()) = None;
        if endpoint != 0 {
            unsafe { sdf_metrics_endpoint_stop(endpoint as *mut c_void) };
        }
    })
}

#[no_mangle]
pub extern "C" fn arc_sidecar_stats() -> arc_stats_t {
    guard(arc_stats_t::default(), || {
        let state = lock();
        match state.as_ref() {
            Some(state) => stats_c(&state.sidecar.stats(), state.sidecar.d(), state.sidecar.e()),
            None => arc_stats_t::default(),
        }
    })
}

#[no_mangle]
pub extern "C" fn arc_sidecar_applied() -> u64 {
    guard(0, || {
        lock()
            .as_ref()
            .map(|state| state.sidecar.applied())
            .unwrap_or_else(|| LAST_APPLIED.load(Ordering::Relaxed))
    })
}

#[no_mangle]
pub extern "C" fn arc_sidecar_mode() -> c_int {
    guard(0, || {
        lock()
            .as_ref()
            .map(|state| sidecar_mode_int(state.sidecar.mode()))
            .unwrap_or_else(|| LAST_MODE.load(Ordering::Relaxed))
    })
}

#[no_mangle]
pub extern "C" fn arc_sidecar_set_mode(mode: c_int) -> c_int {
    guard(-EINVAL, || {
        let Some(mode) = sidecar_mode(mode) else {
            return -EINVAL;
        };
        let mut state = lock();
        let Some(state) = state.as_mut() else {
            return -EINVAL;
        };
        state.sidecar.set_mode(mode);
        0
    })
}

/// # Safety
/// `out` must be null or point to a writable `arc_shadow_stats_t`.
#[no_mangle]
pub unsafe extern "C" fn arc_sidecar_shadow_stats(out: *mut arc_shadow_stats_t) -> c_int {
    guard(-EINVAL, || {
        if out.is_null() {
            return -EINVAL;
        }
        let state = lock();
        let Some(state) = state.as_ref() else {
            return -EINVAL;
        };
        let stats: ShadowStats = state.sidecar.shadow_stats();
        unsafe {
            ptr::write(
                out,
                arc_shadow_stats_t {
                    epoch: stats.epoch,
                    schedule_releases: stats.schedule_releases,
                    immediate_applies: stats.immediate_applies,
                    schedule_samples: stats.schedule_samples,
                    budget_alerts: stats.budget_alerts,
                    last_schedule_release_ns: stats.last_schedule_release_ns,
                    last_immediate_apply_ns: stats.last_immediate_apply_ns,
                    scheduled_backlog: stats.scheduled_backlog,
                    record_total: stats.record_total,
                    record_dropped: stats.record_dropped,
                    added_p50_ns: stats.added_p50_ns,
                    added_p95_ns: stats.added_p95_ns,
                    added_p99_ns: stats.added_p99_ns,
                    record_count: stats.record_count,
                    active: stats.active,
                    schedule_mode: stats.schedule_mode,
                    reserved: stats.reserved,
                },
            );
        }
        0
    })
}

fn record_c(record: &ShadowRecord) -> arc_shadow_record_t {
    arc_shadow_record_t {
        block_n: record.block_n,
        seq: record.seq,
        S_n: record.s_n,
        A_n: record.a_n,
        T_n: record.t_n,
        release_ns: record.release_ns,
        len: record.len,
        released: record.released,
        immediate_applied: record.immediate_applied,
        reserved: record.reserved,
    }
}

/// # Safety
/// `out` must be null or point to `max` writable records.
#[no_mangle]
pub unsafe extern "C" fn arc_sidecar_shadow_records(
    out: *mut arc_shadow_record_t,
    max: u32,
) -> u32 {
    guard(0, || {
        if out.is_null() || max == 0 {
            return 0;
        }
        let state = lock();
        let Some(state) = state.as_ref() else {
            return 0;
        };
        let limit = (max as usize).min(256);
        let mut records = [ShadowRecord::default(); 256];
        let count = state.sidecar.shadow_records(&mut records[..limit]);
        for (index, record) in records[..count].iter().enumerate() {
            unsafe { ptr::write(out.add(index), record_c(record)) };
        }
        count as u32
    })
}

/// # Safety
/// `out` must be null or point to a writable `FILE`.
#[no_mangle]
pub unsafe extern "C" fn arc_sidecar_render_metrics(out: *mut FILE) -> c_int {
    guard(-EINVAL, || {
        if out.is_null() {
            return -EINVAL;
        }
        let state = lock();
        match state.as_ref() {
            Some(state) => render_locked(state, out),
            None => -EINVAL,
        }
    })
}

unsafe extern "C" fn render_callback(_ud: *mut c_void, out: *mut FILE) -> c_int {
    guard(-EINVAL, || {
        let state = lock();
        match state.as_ref() {
            Some(state) => render_locked(state, out),
            None => -EINVAL,
        }
    })
}

/// # Safety
/// `addr` must be null or a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn arc_sidecar_serve(addr: *const c_char) -> c_int {
    guard(-EINVAL, || {
        if addr.is_null() {
            return -EINVAL;
        }
        let mut state = lock();
        let Some(state) = state.as_mut() else {
            return -EINVAL;
        };
        if state.endpoint != 0 {
            return -EEXIST;
        }
        let endpoint =
            unsafe { sdf_metrics_endpoint_start(addr, render_callback, ptr::null_mut()) };
        if endpoint.is_null() {
            return -EINVAL;
        }
        state.endpoint = endpoint as usize;
        0
    })
}

#[no_mangle]
pub extern "C" fn arc_sidecar_serve_stop() {
    guard((), || {
        let endpoint = {
            let mut guard = lock();
            let endpoint = guard.as_ref().map(|state| state.endpoint).unwrap_or(0);
            if let Some(state) = guard.as_mut() {
                state.endpoint = 0;
            }
            endpoint
        };
        if endpoint != 0 {
            unsafe { sdf_metrics_endpoint_stop(endpoint as *mut c_void) };
        }
    })
}

/// # Safety
/// `observer` must be null or a function that accepts `ctx`.
#[no_mangle]
pub unsafe extern "C" fn arc_sidecar_set_apply_observer(
    observer: Option<unsafe extern "C" fn(*mut c_void, *const c_void, usize, u64)>,
    ctx: *mut c_void,
) {
    guard((), || {
        let mut state = lock();
        if let Some(state) = state.as_mut() {
            state.observer = observer;
            state.observer_ctx = ctx as usize;
        }
    })
}

// ---- Pacer exports (feature `pacer`; the C pacer is excluded) -------------

#[cfg(feature = "pacer")]
use sdf_arc::ffi::arc_apply_fn;
#[cfg(feature = "pacer")]
use sdf_arc::pacer::Pacer;

/// Caller-provided pacer object: the Rust pacer plus the C apply callback.
/// Placed with `ptr::write` inside memory sized by `arc_sizeof`; every dynamic
/// array lives after this header in the same buffer, so there is no heap
/// state to leak without a destroy entry.
#[cfg(feature = "pacer")]
#[repr(C)]
struct PacerObject {
    pacer: Pacer,
    apply: arc_apply_fn,
    ctx: usize,
}

#[cfg(feature = "pacer")]
fn pacer_shape(cfg: &arc_cfg_t) -> Option<(ArcParams, usize, usize, usize)> {
    let capacity = cfg.capacity as usize;
    let entry_max = cfg.entry_max as usize;
    if capacity < 2 || !capacity.is_power_of_two() || entry_max == 0 || entry_max > (1 << 20) {
        return None;
    }
    let params = params(cfg);
    if sdf_arc::OffsetEstimator::new(params).is_err() {
        return None;
    }
    Some((params, capacity, entry_max, cfg.batch_max as usize))
}

/// # Safety
/// `cfg` must be null or point to a readable `arc_cfg_t`.
#[cfg(feature = "pacer")]
#[no_mangle]
pub unsafe extern "C" fn arc_sizeof(cfg: *const arc_cfg_t) -> usize {
    guard(0, || {
        if cfg.is_null() {
            return 0;
        }
        let Some((_, capacity, entry_max, _)) = pacer_shape(unsafe { &*cfg }) else {
            return 0;
        };
        let head = (std::mem::size_of::<PacerObject>() + 7) & !7;
        Pacer::arrays_size(capacity, entry_max)
            .and_then(|arrays| head.checked_add(arrays))
            .unwrap_or_default()
    })
}

/// # Safety
/// `p` must point to `arc_sizeof(cfg)` writable bytes; `cfg` must be readable.
#[cfg(feature = "pacer")]
#[no_mangle]
pub unsafe extern "C" fn arc_init(
    p: *mut c_void,
    cfg: *const arc_cfg_t,
    apply: arc_apply_fn,
    ctx: *mut c_void,
) -> c_int {
    guard(-EINVAL, || {
        if p.is_null() || cfg.is_null() {
            return -EINVAL;
        }
        let Some((params, capacity, entry_max, batch_max)) = pacer_shape(unsafe { &*cfg }) else {
            return -EINVAL;
        };
        let head = (std::mem::size_of::<PacerObject>() + 7) & !7;
        let arrays = unsafe { (p as *mut u8).add(head) };
        match unsafe { Pacer::place(arrays, params, capacity, entry_max, batch_max) } {
            Ok(pacer) => {
                unsafe {
                    ptr::write(
                        p as *mut PacerObject,
                        PacerObject {
                            pacer,
                            apply,
                            ctx: ctx as usize,
                        },
                    );
                }
                0
            }
            Err(_) => -EINVAL,
        }
    })
}

/// # Safety
/// `p` must be an initialized pacer; `entry` must be null or `len` readable bytes.
#[cfg(feature = "pacer")]
#[no_mangle]
pub unsafe extern "C" fn arc_submit(
    p: *mut c_void,
    entry: *const c_void,
    len: usize,
    producer_ts: u64,
) -> c_int {
    guard(-EINVAL, || {
        if p.is_null() || (entry.is_null() && len > 0) {
            return -EINVAL;
        }
        let object = unsafe { &mut *(p as *mut PacerObject) };
        let bytes = if len == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(entry as *const u8, len) }
        };
        let now = unsafe { sdf_now_ns() };
        match object.pacer.submit(bytes, producer_ts, now) {
            Ok(schedule) => i32::from(schedule.how != 0),
            Err("entry too large") => -EINVAL,
            Err(_) => -EAGAIN,
        }
    })
}

/// # Safety
/// `p` must be an initialized pacer; `entry` must be null or `len` readable bytes.
#[cfg(feature = "pacer")]
#[no_mangle]
pub unsafe extern "C" fn arc_submit_at(
    p: *mut c_void,
    entry: *const c_void,
    len: usize,
    producer_ts: u64,
    arrival_ts: u64,
) -> c_int {
    guard(-EINVAL, || {
        if p.is_null() || (entry.is_null() && len > 0) {
            return -EINVAL;
        }
        let object = unsafe { &mut *(p as *mut PacerObject) };
        let bytes = if len == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(entry as *const u8, len) }
        };
        match object.pacer.submit(bytes, producer_ts, arrival_ts) {
            Ok(schedule) => i32::from(schedule.how != 0),
            Err("entry too large") => -EINVAL,
            Err(_) => -EAGAIN,
        }
    })
}

/// # Safety
/// `p` must be an initialized pacer.
#[cfg(feature = "pacer")]
#[no_mangle]
pub unsafe extern "C" fn arc_poll(p: *mut c_void, now_ns: u64) -> c_int {
    guard(-EINVAL, || {
        if p.is_null() {
            return -EINVAL;
        }
        let object = unsafe { &mut *(p as *mut PacerObject) };
        let apply = object.apply;
        let ctx = object.ctx as *mut c_void;
        let mut callback = |bytes: &[u8], _release: &sdf_arc::heap::Release, ts: u64| {
            if let Some(callback) = apply {
                unsafe {
                    callback(ctx, bytes.as_ptr() as *const c_void, bytes.len(), ts);
                }
            }
        };
        match object.pacer.apply_due(now_ns, &mut callback) {
            Ok(released) => released.min(c_int::MAX as usize) as c_int,
            Err(_) => -EINVAL,
        }
    })
}

/// # Safety
/// `p` must be null or an initialized pacer.
#[cfg(feature = "pacer")]
#[no_mangle]
pub unsafe extern "C" fn arc_stats(p: *const c_void) -> arc_stats_t {
    guard(arc_stats_t::default(), || {
        if p.is_null() {
            return arc_stats_t::default();
        }
        let object = unsafe { &*(p as *const PacerObject) };
        stats_c(&object.pacer.stats(), object.pacer.d(), object.pacer.e())
    })
}

/// # Safety
/// `p` must be null or an initialized pacer.
#[cfg(feature = "pacer")]
#[no_mangle]
pub unsafe extern "C" fn arc_set_rtt(p: *mut c_void, rtt_sm_ns: u64) {
    guard((), || {
        if p.is_null() {
            return;
        }
        let object = unsafe { &mut *(p as *mut PacerObject) };
        object.pacer.set_rtt(rtt_sm_ns);
    })
}

/// # Safety
/// `p` must be null or an initialized pacer.
#[cfg(feature = "pacer")]
#[no_mangle]
pub unsafe extern "C" fn arc_set_mode(p: *mut c_void, mode: c_int) -> c_int {
    guard(-EINVAL, || {
        let Some(mode) = arc_mode(mode) else {
            return -EINVAL;
        };
        if p.is_null() {
            return -EINVAL;
        }
        let object = unsafe { &mut *(p as *mut PacerObject) };
        object.pacer.set_mode(mode);
        0
    })
}

/// # Safety
/// `p` must be null or an initialized pacer; out pointers may be null.
#[cfg(feature = "pacer")]
#[no_mangle]
pub unsafe extern "C" fn arc_debug_params(
    p: *const c_void,
    u_ns: *mut u64,
    delta_ns: *mut u64,
    g_ns: *mut u64,
) {
    guard((), || {
        if p.is_null() {
            return;
        }
        let object = unsafe { &*(p as *const PacerObject) };
        let (u, delta, g) = object.pacer.debug_params();
        unsafe {
            if !u_ns.is_null() {
                *u_ns = u;
            }
            if !delta_ns.is_null() {
                *delta_ns = delta;
            }
            if !g_ns.is_null() {
                *g_ns = g;
            }
        }
    })
}

/// Test-only: prove a panic is caught inside the FFI wrapper and leaves the
/// singleton usable. Feature-gated; never part of the shipped artifact.
#[cfg(feature = "panic-test")]
#[no_mangle]
pub extern "C" fn arc_test_panic() -> c_int {
    guard(-EINVAL, || -> c_int {
        let _guard = lock();
        panic!("arc_test_panic");
    })
}

/// # Safety
/// `clock` must be null or a function returning the simulated time.
#[no_mangle]
pub unsafe extern "C" fn arc_sidecar_set_clock(clock: Option<ClockFn>, ctx: *mut c_void) {
    guard((), || {
        *CLOCK.lock().unwrap_or_else(|p| p.into_inner()) = clock.map(|f| (f, ctx as usize));
    })
}
