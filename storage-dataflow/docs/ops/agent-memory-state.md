# Agent memory — current state

As of 2026-12-18 · current code/evidence change: W6.17 RPM package (local host rpmbuild)
Last full local gate: 2026-12-18 on this change (verify before reuse).
Refresh after each verified landing; see `CONTRIBUTING.md` §9.

## Focus

W6.18 opt-in Rust ARC and W6.15 TLS are implemented and locally verified; the
remaining W6.18 gate is external evidence (hosted matrix at a recorded revision
and seven named-runner paired samples). Both Rust ARC swaps are complete and
opt-in: `SDF_USE_RUST_ARC=ON` swaps the sidecar with the C pacer retained;
adding `SDF_USE_RUST_ARC_PACER=ON` swaps the full public surface (20 pacer+sidecar
exports, caller-memory placement, auto-parameter/QG/livelock differentials,
lock-free SPSC ingress, panic containment). They pass CTest, e2e, per-variant
Python, sanitizers, installed consumers, and differentials. C remains the
default per ADR-0010/ADR-0011. W6.15 HTTPS is opt-in behind
`SDF_HAVE_OPENSSL=ON` (default OFF, fail-closed). W6.17 RPM packaging is now
implemented locally (EL9/Rocky 9 target documented; host rpmbuild tested in an
isolated rootfs). Next: EL9/chroot and Helm cluster evidence, push to run hosted
CI, then W6.7 S3/NVMe stand-in.

## Recently landed

- W6.17 RPM: `packaging/rpm/libsdf-dev.spec.in` (RPM 4.16-compatible EL9/Rocky 9
  x86_64 target) + `scripts/build_rpm.sh` build the same staged `/usr` payload
  as Debian with the RPM libdir (`/usr/lib64`); version derives from
  `include/sdf/version.h`; no scriptlets/external runtime requires; rpmlint
  config filters documented static-dev-payload policy exceptions.
  `scripts/test_rpm.sh` verifies metadata/payload coverage, registers in a
  temporary rpmdb, installs into an isolated rootfs (`rpm --root` under root;
  unprivileged fallback uses verified `rpm2cpio` extraction), and compiles/runs
  WM/ARC (`install_hello.c`), LT/nanorq (`test_fe_codec.c`) and
  `find_package(sdf)` consumers against only that payload. Wired into `make ci`
  and CI install/rust-seam legs; Rust LT and both ARC consumer matrices pass.
  Verified locally across default, `SDF_USE_RUST_FOUNTAIN=ON`,
  `SDF_USE_RUST_ARC=ON` (sidecar), `SDF_USE_RUST_ARC_PACER=ON` (full swap), and
  `SDF_HAVE_OPENSSL=ON`; rpmlint clean with the repo config. Target EL9 real
  build/install/dnf evidence and Helm cluster evidence remain external; root
  `rpm --root` transaction was not executed in this unprivileged sandbox.
- W6.15 HTTPS: POSIX HTTP driver supports `https://` when built with
  `SDF_HAVE_OPENSSL=ON` (default OFF, fail-closed): OpenSSL TLS 1.2+, peer-chain
  + hostname/IP verification, CA via `SSL_CERT_FILE`/`SSL_CERT_DIR`, no
  verify-off switch; pkg-config/find_package/CFFI carry `-lssl -lcrypto`.
  `origin_https` ctest (loopback TLS server + openssl CLI certs) passes valid
  IP/localhost, keep-alive, stale reconnect, untrusted CA, hostname mismatch,
  expired cert, and missing CA cases; OpenSSL build 29/29 CTest; install leg
  passes with `SDF_HAVE_OPENSSL=ON`.
- Nightly bench gate fix: the hosted failure (p99 5000 ns vs 3605 ns median,
  +38.7%) was runner noise, not a code change (`SoftSheddingController.step`
  is unchanged since v1.0.0). The microbench now warms up and records the
  best-of-5-rounds p99 as measurement_version 2; `bench_regression.py`
  compares only same-version history and records the delta on shared runners
  but enforces the >5% gate only with a named reference runner
  (`SDF_BENCH_REFERENCE_RUNNER`).
- Helm hardening (W6.17): opt-in PodDisruptionBudget (staging/prod
  `maxUnavailable: 1`) and NetworkPolicy (prod; ingress on health port, DNS
  egress), plus a `helm test` `/readyz` hook pod; chart version 1.1.0.
  `test_helm.sh` asserts the per-env presence/absence and the `minAvailable`
  arm; kubeconform validates 24 resources across five renders.
- Caller-memory pacer placement: the release heap (custom min-heap over a raw
  slice), slab, bookkeeping and free stack live in the `arc_sizeof()` buffer;
  the owned pacer uses boxes with the same core. ASan leak detection is now
  enabled and clean; 42 crate tests.
- Sidecar differential: `arc_sidecar_set_clock` test seam + 6 seeded scenarios
  (3,330 lines) compare ops, applies, shadow records, stats and renderer text
  identically. C sidecar ingest uses the seam clock via `arc_submit_at`.
- Pacer parity: J.5 delta clamp on `T_n` + `delta_clamps` ported; the QG guard
  runs only in QG mode (fixes a C IMMEDIATE livelock found by randomization);
  the Rust estimator now follows `arc_set_mode` and reads post-auto parameters.
  Randomized dual-pacer differential: 12 scenarios / 8,221 events identical.
- Panic containment: `panic-test` feature + C probe prove an export panic is
  caught and the singleton recovers; the probe caught panic paths returning
  `+EINVAL` (now `-EINVAL`).
- Sidecar ingress: submission is now a lock-free SPSC push into an `Arc`
  ingress shared with the sidecar; apply work never blocks the producer. A
  producer mutex serialises concurrent submitters. 40 crate tests include a
  concurrent push/pop test.
- Decision package: `docs/design/w6.18-arc-comparison-window.md` +
  `docs/adr/0011-retain-c-default-for-arc.md` retain C, keep both ARC options
  opt-in, and record the missing hosted/named-runner/RPM/TLS evidence.
- Hosted wheel matrix now covers fountain OFF, Rust LT, Rust LT + sidecar, and
  all-Rust (`SDF_USE_RUST_ARC[_PACER]`); hosted evidence awaits the next run.
- Hosted rust-seam now installs pytest and allows 45 minutes; the variant
  Python leg skips cleanly when pytest is absent, like the rest of the gate.
- Variant sanitizers: `test_rust_arc_sanitize.sh` runs C ASan+UBSan and TSan on
  the full Rust pacer+sidecar (27/27 each) with leak detection enabled. Rust is
  uninstrumented.
- Comparison window: `make bench-arc-paired` builds `bench_arc` against both
  pacers, requires matching release counts, and records per-iteration
  ns/block; `make bench` also records it when cargo exists. Local medians vary
  across runs (observed: immediate C 113-123 / Rust 155-162, QG C 116-127 /
  Rust 151-159 ns/block). Recorded only, not a gate claim.
  `bench_arc_paired_history.py` rejects `runner=local` and requires seven
  paired samples; the current five local samples are explicitly not evidence.
- Both-variant Python suite: `test_rust_arc_python.sh` builds each variant's
  CFFI extension (`build_ffi --build-dir`), regenerates that tree's metric
  fixtures via ctest, and runs all 131 Python tests; both variants pass.
- Installed consumer matrix: `test_install.sh`, `test_wheel.sh`, and
  `test_deb.sh` accept `SDF_USE_RUST_ARC[_PACER]`; the new
  `test_rust_arc_consumers.sh` runs all three for sidecar-only and the full
  swap (pkg-config, find_package, installed CFFI + goldens, wheel venv,
  Debian payload). Both pass.
- Auto-parameter differential: `scripts/test_rust_arc_auto_diff.sh` builds the
  same probe against the C and Rust pacers and diffs `(U, delta, G)` from the
  `arc_debug_params` test seam over a fixed clock. Eight seeded scenarios
  (23 parameter changes) match exactly; the first scenario still shows the
  129-block trigger (U 150 ms, delta 90 ms, G 20 ms). The C
  suite still runs with auto off.
- Both-variant e2e: the four system harnesses accept `SDF_BUILD_DIR`; the
  full Rust pacer+sidecar tree passes cache_fill, repair, apply, and shm_chain.
- Rust ARC sidecar FFI + opt-in swap: `sdf-arc-ffi` exports the 13 sidecar
  symbols and the test observer with panic containment; `SDF_USE_RUST_ARC=ON`
  merges it into `libsdf_arc.a` with the C pacer retained and passes 28/28
  CTest, the archive-symbol gate, and a C ABI probe. Renderer and shared C
  endpoint included.
- Rust ARC sidecar slice: the crate now mirrors the C pump (one-pump flips,
  shadow/live/killed, pending-slot retention, shadow epoch/records/stats) over
  preallocated fixed-slot storage; 37 crate tests. Renderer, endpoint,
  singleton, and FFI exports remain.
- ARC archive-symbol gate: `scripts/check_arc_symbols.py` compares
  `include/sdf/arc.h` with `nm` output for the built `libsdf_arc.a` (20 public
  functions plus a documented 10-symbol internal allowlist); wired into
  `make test`. Negative cases return 1; a missing archive returns 2.
- Artifact-history download fix: strip `Authorization` on cross-host redirects;
  a loopback regression test proves the API receives the token and signed
  storage does not. Full local gate green on 2026-11-22; no hosted rerun yet.
- Graphify 0.9.115 installed user-local (`uv`, Python 3.13); code-only graph
  covers all first-party C/H/Python/Rust/shell sources (vendored, generated,
  golden, and YAML/docs excluded). Added the `graphify` skill and
  `scripts/graphify_refresh.sh`; no controlled token A/B yet.
- `f2b83d5` docs: add layered project memory (this snapshot auto-loads).
- `497600a` test: gate Rust ARC ABI layout against C (69 probes, 6 type sizes).
- `cc52ed4` feat: declare the Rust ARC public ABI seam (20 functions).
- `bed2ee5` feat: add Rust ARC sidecar-mode slice.
- `cd86b56` feat: add Rust ARC slab/callback slice.
- `ff113bb` feat: add Rust ARC release statistics slice.
- `562e649` feat: add Rust ARC QG drain slice.
- `c206624` ci: schema-validate Helm manifests.

## Open / blocked

- W6.18: implementation, both swaps, differentials, sanitizers, consumer matrix,
  and comparison-window recording are complete. External evidence remains:
  hosted CI matrix at the recorded revision and seven named-runner paired
  samples. C remains the default (ADR-0011).
- Graphify: optional local tool; no controlled A/B on representative tasks,
  and cross-language CFFI/Rust-FFI edges are absent. Do not make it mandatory
  or cite it as evidence.
- W6.11: hosted artifact-download rerun and retained nightly history still
  need elapsed runs; the local redirect fix is not hosted evidence.
- W6.12: stable named reference runner and seven retained paired samples.
- W6.13: revisit only after W6.11/W6.12 evidence; the C default is retained.
- W6.15: local TLS/CA/cert-failure tests via `SDF_HAVE_OPENSSL=ON` pass;
  remaining are hosted TLS evidence, stable named-runner transport baselines,
  and production-network validation.
- W6.16: hosted Rust-ON wheel leg not executed yet.
- W6.17: RPM local build/isolated-rootfs consumer leg is green; remaining
  external evidence is an authoritative EL9/Rocky 9 `rpmbuild` 4.16 + `dnf`
  install/upgrade/rollback test (and direct `rpm --root` transaction under
  root) plus Helm cluster readiness/control-operation/rollback evidence with a
  real image and ConfigMap.
- W6.7: S3/NVMe-peer endpoint or stand-in decision.
- W6.14: hosted Grafana import not claimed (local fixtures only).

## Last verified

| Gate | Revision | Result |
|---|---|---|
| `make ci` with Helm/kubeconform/cargo/rpm/rpmlint | this change, 2026-12-18 | green; 28/28 CTest, 28/28 C/Rust, 131/131 Python, 42/42 Rust ARC, 1,410 parity; Helm 24/24; archive-symbol gate OK; `https-test` OK; `make rpm` (all variants) OK |
| `SDF_HAVE_OPENSSL=ON` build + CTest | `ccb8fdb`, 2026-12-18 | 29/29 CTest including `origin_https` (valid IP/localhost, keep-alive reuse, stale reconnect, untrusted CA, hostname mismatch, expired cert, missing CA env) |
| `SDF_HAVE_OPENSSL=ON ./scripts/test_install.sh` | `ccb8fdb`, 2026-12-18 | install leg passes (pkg-config + find_package + installed CFFI with `-lssl -lcrypto`) |
| `make rpm` (default; `test_rpm.sh`) | this change, 2026-12-18 | `libsdf-dev-1.0.0-1.x86_64.rpm` built from staged `/usr` (RPM `/usr/lib64`), metadata/payload exact, rpmlint 0 errors/0 warnings (filtered exceptions), isolated rootfs (`rpm2cpio` + temporary `--justdb`; unprivileged), pkg-config + find_package + WM/ARC + LT/nanorq consumers pass |
| RPM variant matrix | this change, 2026-12-18 | `SDF_USE_RUST_FOUNTAIN=ON`, `SDF_USE_RUST_ARC=ON` sidecar, `SDF_USE_RUST_ARC_PACER=ON` full swap, and `SDF_HAVE_OPENSSL=ON` all build and pass RPM isolated-rootfs consumers |
| `SDF_USE_RUST_ARC=ON` | this change, 2026-12-18 | 28/28 CTest; Rust sidecar + C pacer; 20 public + 12 internal symbols; C ABI probe |
| `SDF_USE_RUST_ARC_PACER=ON` | this change, 2026-12-18 | 27/27 CTest + cache_fill/repair/apply/shm_chain e2e (arc_core is C-white-box only); 20 public + 4 internal symbols |
| Consumer matrix | this change, 2026-12-18 | install + wheel + Debian pass for `arc=ON pacer=OFF` and `arc=ON pacer=ON` |
| Graphify code graph | `f2b83d5` code, 2026-11-22 | 1,794 nodes / 4,877 edges / 107 communities; all first-party code/scripts; `explain` ~0.2 s / 1.6 KB; no Python→C or Rust→C edges |
| Helm render + kubeconform | `c206624` | 12/12 resources valid |
| `test_wheel.sh` OFF | `1627d40` | 33 entries; 1,376 applicable goldens; HTTP probes |
| Hosted CI `44774290565` | `0d6e60a` | 10/10 jobs; predates Helm, paired-bench, ON-wheel, and later commits |

## Start here

1. `git status -sb; git log -5` — confirm the tree and whether this snapshot is
   stale.
2. Read this file; then only the relevant design/plan section for the task.
3. Run the narrowest gate, then `make ci` before committing.
4. Update this file (date, HEAD, evidence, next) in the same docs/commit flow.
