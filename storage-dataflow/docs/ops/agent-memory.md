# Agent memory — storage-dataflow orientation

**Purpose:** compact, versioned cache for agents. It links to canonical docs;
it does not replace them. Refresh the dated snapshot in
`agent-memory-state.md` after each verified landing.

**Truth order:** executed tests + git tree > plan ledger > README > this file.
If a claim here conflicts with the tree, fix this file.

## 60-second orientation

- The implementation is this directory (`storage-dataflow/`); the repo-root
  `README.md` is a symlink to `README.md` here.
- Three planes:
  - **C data plane:** Whack-a-Mole dispatch, FLUID repair, ARC pacing, fountain
    LT/nanorq, origin drivers, SHM/common primitives.
  - **Python control plane:** WM/FLUID/ARC control, simulators, metrics, and
    the CLI/service (`sdf serve`, `sdf status`).
  - **Rust opt-in:** fountain LT behind the unchanged C ABI; ARC slices and a
    declaration/layout seam, with C still the default.
- Public C ABI: `include/sdf/*.h` (`arc.h`, `fluid.h`, `fluid_repair.h`,
  `fountain.h`, `origin.h`, `sdf.h`, `version.h`, `wm.h`, `wm_proxy.h`,
  `wm_shm.h`, `origin/`).
- Golden vectors: `golden_vectors/`; parity gate: `tests/c/test_parity.c`.
- Build trees and rendered outputs (`build*`, `out/`) are ignored.

## Repo map (read only what you need)

| Path | Contains | Read when |
|---|---|---|
| `include/sdf/` | public ABI headers | ABI/consumer work |
| `src/c/arc/` | ARC estimator, heap, pacer, sidecar | ARC work |
| `src/c/fountain/` | fountain ABI, LT/nanorq arms | codec work |
| `src/c/fluid/` | budget/gate, repair coordinator | repair work |
| `src/c/whack_a_mole/` | spray, embodiments, controller, proxy | WM work |
| `src/c/origin/` | loopback + HTTP drivers, registry | origin work |
| `src/c/common/` | ring, seqlock, pool, timer, shm, log, metrics | primitives |
| `python/sdf/` | control, sim, bench, CLI, CFFI wrapper | Python work |
| `src/rust/sdf-fountain/` | opt-in Rust LT + cbindgen seam | Rust LT work |
| `src/rust/sdf-arc/` | estimator/queue/drain/stats/slab/sidecar/ABI declarations | Rust ARC work |
| `tests/c/{unit,integration,fuzz,abi}/` | C tests | C changes |
| `tests/python/` | pytest suite | Python changes |
| `tests/system/` | e2e shell harnesses | e2e changes |
| `scripts/` | build, test, packaging, gates | tooling |
| `packaging/{debian,helm,rpm,wheel}/` | packaging assets | packaging |
| `configs/{dev,staging,prod}/` | strict TOML examples | config/service |
| `docs/design/` | design 00–09 and plan 08 | design/backlog |
| `docs/adr/` | ADRs 0001–0010 | decisions |
| `docs/ops/` | runbooks, metrics contract, this memory | ops |
| `.github/workflows/` | CI, nightly bench, docs placeholder | CI work |

## Reading budget

- **Do not read** `docs/design/08-implementation-plan.md` end to end (2,259
  lines). Read the status header at the top or `grep -n "PROMPT W6"`.
- **Do not read** `docs/design/00-overview.md` end to end (1,008 lines) unless
  the task is architectural.
- Prefer this order: state file → relevant design section → the header/source/
  test under change. Read README once for context; its status table lags.
- The plan ledger is authoritative for completion status. Its header is pinned
  to an older hosted run, so recent local commits may be newer.

## Graphify structural help (optional)

- A local, code-only graph lives at the repository root in `graphify-out/`
  (gitignored). Extraction uses tree-sitter and no model tokens; no gate
  depends on it.
- Use it for callers/callees, reverse impact, tests that exercise a symbol,
  module wiring inside one language, and architectural hubs. Do not use it for
  exact text, ABI/layout, macros, function-pointer dispatch, or cross-language
  seams.
- Bounded commands (resolve ambiguity with `path::symbol`):
  - `graphify explain "path::symbol"`
  - `graphify affected "path::symbol" --relation calls --depth 1`
  - `graphify query "question" --seed "path::symbol" --context call --depth 1
    --budget 800`
  - `graphify path "A" "B" --undirected`
  - `graphify god-nodes --top 10`
- Prefer `explain`/`affected` for the smallest answer. `query --budget` bounds
  traversal, but a complete answer can still print more once every node fits.
- Rebuild with `storage-dataflow/scripts/graphify_refresh.sh`; incremental
  update with `graphify update .`. The graph report stamps the source commit.
- Known limits (measured 2026-11-22): no Python CFFI→C edges and no Rust
  `extern "C"` declaration→C definition edges; macros and function-pointer
  tables are under-approximated. Treat `INFERRED`/`AMBIGUOUS` edges as leads.
- The graph is a cache, not evidence. Verify cited ranges with `rg` or source,
  never commit `graphify-out/`, and never cite graph output as a test result.

## Commands and expected behavior

- From this directory unless noted:
  - `make build test` — CMake build + CTest + pytest (Python skipped without
    pytest; CFFI skipped without cffi).
  - `make ci` — serial full gate: lint, test, ASan, TSan, install, Debian,
    wheel-test, e2e, Helm, Rust seam/fountain/arc.
  - `make rust-seam` / `rust-fountain` / `rust-arc` — individual Rust gates.
  - `make e2e` — cache-fill, repair, apply, SHM chain (separate from ctest).
  - `make helm` — lint + render dev/staging/prod; kubeconform when available.
  - `scripts/test_wheel.sh` — isolated venv wheel, goldens, service/HTTP probes.
  - `make deb` — build + install + consumer-test the Debian package.
  - `scripts/format_c.sh --check` / `--write` — canonical C format.
- Tool versions observed locally (2026-11-22): Python 3.14.4, cargo/rustc
  1.100.0, clang-format 23.1.5, clang-tidy 23.1.4, Helm 4.3.2, kubeconform
  0.8.0, pytest 9.0.2, cffi 2.0.0. Optional Graphify 0.9.115 is installed as a
  user-local uv tool on Python 3.13.
- Local tool paths: `~/.cargo/bin`, `/tmp/helm/linux-amd64`, `/tmp/kubeconform`.
  These are session-specific; do not assume they exist elsewhere.
- `make ci` is serial by design. Capture output (for example
  `> /tmp/sdf-ci.log`) and read the tail; do not run gates concurrently.
- A missing tool produces a skip message. Read the green summary together with
  the skip list; never report a skipped leg as executed.

## Invariants and no-touch zones

- Public ABI stability: headers, `extern "C"` symbols, and fixed SHM layouts.
  ABI changes ride an ADR and a golden-vector bump.
- C default: fountain LT and ARC (ADR-0010/ADR-0011). Rust LT and both Rust
  ARC options are opt-in; do not change defaults without explicit
  authorization.
- HTTPS is fail-closed unless built with `SDF_HAVE_OPENSSL=ON` (OpenSSL
  TLS 1.2+, peer/hostname verification, CA via `SSL_CERT_FILE`/`SSL_CERT_DIR`,
  no verify-off switch). `SDF_HAVE_CURL` is not admitted. No hosted/TLS/
  performance/soak/cluster claims without executed evidence.
- Golden parity: 1,410 comparisons (WM, both fountain arms, ARC). Determinism,
  exact normalized stats, and goldens are gates, not suggestions.
- ARC modes: BASE/Q/QG (default)/IMMEDIATE (killed oracle). Sidecar flips land
  on the next pump; killed drains the backlog.
- Generated/vendored: `third_party/nanorq`, `tests/c/golden_json.h`,
  `src/rust/*/*_generated.h`, and CFFI build outputs. Regenerate; do not
  hand-edit.
- C style: brace every control body; `format_c.sh` owns layout.

## Traps and fixes

- Root `README.md` is a symlink. `git diff` shows the target; edit
  `storage-dataflow/README.md` only.
- The README status table and the plan header lag recent commits (for example
  the Rust ARC status). Check `git log` and the state file before repeating
  claims.
- `make ci` without cargo/Helm/kubeconform on `PATH` silently skips those legs.
  Export the paths or read the skip lines before claiming green.
- `make ci` includes e2e and sanitizers; it is slow and serial. Use a log.
- Wheel tests use an isolated venv with `--system-site-packages --no-deps`;
  they are offline artifact checks, not dependency-resolution evidence.
- Helm renders and mounts an existing strict TOML ConfigMap; there is no chart
  image registry, sidecar, or cluster-deployment evidence.
- RPM leg (`make rpm`): `packaging/rpm/libsdf-dev.spec.in` targets EL9/Rocky 9
  with an rpm 4.16-compatible spec and payload libdir `/usr/lib64`, built from
  the same staged `/usr` payload as Debian. `scripts/test_rpm.sh` validates an
  isolated rootfs (`rpm --root` as root, otherwise `rpm2cpio` + temporary
  rpmdb). Real EL9/dnf evidence and cluster deployment remain external
  blockers; do not report local host-rpm evidence as EL9.
- `docs.yml` has the render job commented out and a `render-disabled`
  placeholder; do not claim rendered docs.
- cbindgen headers are generated by `cargo build`; the seam gate compares
  declaration surfaces and the layout gate compiles two translation units.
- The Rust sidecar owns its pacer; the opt-in pacer exports keep the pacer
  object in caller memory (`PacerObject`), and auto parameters are ported.
  Submission uses a lock-free SPSC ingress (producer-serialised); the pump
  holds only the engine mutex.
  The pacer slab allocation lives until process exit because the ABI has no
  destroy entry; `delta_clamps` stays zero exactly like the C counter.
- The FFI crate has a `panic-test` feature exporting `arc_test_panic`; it is
  test-only, never shipped, and the probe needs `--features pacer,panic-test`.
- The variant sanitizer leg runs ASan+UBSan and TSan with leak detection
  enabled; the placed Rust pacer keeps all dynamic arrays in the caller
  buffer.
- Away from a named runner, `bench_arc_paired_history.py` exits 1 by design
  (local samples are not evidence); use it to check retention, not to waive it.
- `bench_arc`'s `sink` mixes `release_ts` (wall clock); the paired bench
  compares release counts, not checksums.
- ADR-0011 retains C as the ARC default; the W6.18 comparison review records
  the evidence and gaps. Do not describe the Rust arm as production.
- `arc_sidecar_set_clock` is a test-only seam (internal allowlist); C sidecar
  ingest calls `arc_submit_at` with that clock so sidecar tests are deterministic.
- The QG guard runs only in QG mode. Applying it in IMMEDIATE livelocks on a
  parked missing-predecessor entry (found by the randomized pacer
  differential); the Rust estimator must also be told `arc_set_mode`.
- The nightly bench gate compares only same-measurement-version samples and
  enforces the 5% rule only when `SDF_BENCH_REFERENCE_RUNNER` is set; shared
  GitHub runners record the delta. The microbench uses warmup + best-of-5
  rounds.
- Helm chart: PDB and NetworkPolicy are opt-in values; the `helm test` hook
  pod probes `/readyz` through the Service. Rendered templates (24 resources)
  are not cluster evidence.
- `arc_debug_params` is a test-only seam present in both pacers; the C/Rust
  auto-parameter differential diffs its output. It is on the internal
  allowlist, not the public ABI.
  `SDF_USE_RUST_ARC=ON` builds `build-rust-arc/`; the full swap adds
  `SDF_USE_RUST_ARC_PACER=ON` (`build-rust-arc-pacer/`). The POST_BUILD merge
  is re-triggered by `cmake/rust_arc_link_anchor.c` when only Rust changes.
- The system e2e harnesses take `SDF_BUILD_DIR=<tree>` to run against a
  prebuilt variant; without it they build and use `build/`.
- `bindings/cffi/build_ffi.py --build-dir DIR` links a variant tree;
  `scripts/test_rust_arc_python.sh` runs the full pytest suite per variant.
- `scripts/test_rust_arc_consumers.sh` runs the installed consumer matrix
  (pkg-config/find_package/CFFI/wheel/Debian) for both ARC swap variants via
  `SDF_USE_RUST_ARC[_PACER]`.
- `scripts/check_arc_symbols.py` runs inside `make test`; its internal-symbol
  allowlist is explicit, so a new non-static `arc_*` helper fails the gate by
  design. Add it to `INTERNAL_SYMBOLS` with its file, or make it `static`.
- Commit tags: `CONTRIBUTING.md` defines `src:`/`tests:`/`ci:`/`docs:`; recent
  history also uses `feat:`/`test:`. Confirm before introducing a new tag.
- If `git push` fails with `Permission denied (publickey)`, the SSH key needs
  an agent/passphrase; origin may be updated externally by the user.

## Where evidence lives

- Local full gate: command output plus `/tmp/sdf-ci.log` or another chosen log.
- CTest: `ctest --test-dir build --output-on-failure`.
- Python: `PYTHONPATH=python python3 -m pytest tests/python -q`.
- Rust: `src/rust/<crate>` cargo fmt/clippy/test; cbindgen headers; seam and
  layout scripts.
- Bench/repair artifacts: `out/bench/`, `out/helm/`.
- Hosted: GitHub Actions runs; only cite a run/job that actually executed.
- Release: `docs/releases/v1.0.0.md`.

## Maintenance

1. Stable facts (architecture, commands, invariants, traps) change here only
   when the tree changes.
2. Volatile facts (HEAD, W6 status, counts, next task) live in
   `agent-memory-state.md`; refresh it after each verified landing.
3. Keep this file link-first; do not copy design/plan prose.
4. Date/commit-stamp every evidence claim; re-run before claiming current
   green.
5. If memory and tests disagree, tests win; fix the memory.
