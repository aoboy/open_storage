# Agent memory — current state

As of 2026-11-22 · last code/evidence commit `497600a`
Last full local gate: 2026-11-20 on that tree (verify before reuse).
Refresh after each verified landing; see `CONTRIBUTING.md` §9.

## Focus

W6.18 opt-in Rust ARC. The estimator, release queue, QG guard/deadline drain,
release statistics, slab/callback storage, shadow/live/killed sidecar modes,
public-ABI declaration seam (20 functions), and C/Rust layout gate have landed.
Next: the `SDF_USE_RUST_ARC=ON|OFF` definition swap and symbol parity, then
sidecar production parity, the installed consumer matrix, and panic containment.

## Recently landed

- `497600a` test: gate Rust ARC ABI layout against C (69 probes, 6 type sizes).
- `cc52ed4` feat: declare the Rust ARC public ABI seam (20 functions).
- `bed2ee5` feat: add Rust ARC sidecar-mode slice.
- `cd86b56` feat: add Rust ARC slab/callback slice.
- `ff113bb` feat: add Rust ARC release statistics slice.
- `562e649` feat: add Rust ARC QG drain slice.
- `c206624` ci: schema-validate Helm manifests.

## Open / blocked

- W6.18: definition swap/symbol parity; sidecar production parity; installed
  consumer matrix; panic containment. C remains the default.
- W6.11: retained nightly history needs elapsed runs.
- W6.12: stable named reference runner and seven retained paired samples.
- W6.13: revisit only after W6.11/W6.12 evidence; the C default is retained.
- W6.15: TLS/CA/cert-failure and stable transport baselines need TLS support
  and a named runner.
- W6.16: hosted Rust-ON wheel leg not executed yet.
- W6.17: RPM target distro/`rpmbuild`, Helm cluster, readiness/rollback
  evidence.
- W6.7: S3/NVMe-peer endpoint or stand-in decision.
- W6.14: hosted Grafana import not claimed (local fixtures only).

## Last verified

| Gate | Revision | Result |
|---|---|---|
| `make ci` with Helm/kubeconform/cargo | `497600a` tree, 2026-11-20 | green; 28/28 CTest, 28/28 C/Rust, 121/121 Python, 22/22 Rust ARC, 1,410 parity |
| Helm render + kubeconform | `c206624` | 12/12 resources valid |
| `test_wheel.sh` OFF | `1627d40` | 33 entries; 1,376 applicable goldens; HTTP probes |
| Hosted CI `44774290565` | `0d6e60a` | 10/10 jobs; predates Helm, paired-bench, ON-wheel, and later commits |

## Start here

1. `git status -sb; git log -5` — confirm the tree and whether this snapshot is
   stale.
2. Read this file; then only the relevant design/plan section for the task.
3. Run the narrowest gate, then `make ci` before committing.
4. Update this file (date, HEAD, evidence, next) in the same docs/commit flow.
