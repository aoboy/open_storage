#!/usr/bin/env bash
# W6.18 — Rust ARC quality gate (estimator, queue, sidecar, ABI seam, layout).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CRATE="$ROOT/src/rust/sdf-arc"

if ! command -v cargo >/dev/null 2>&1; then
    echo "test_rust_arc: cargo absent; skipping offset-estimator checks" >&2
    exit 0
fi

(cd "$CRATE" && cargo fmt --check)
(cd "$CRATE" && cargo clippy --all-targets -- -D warnings)
(cd "$CRATE" && cargo test --locked)

# W6.18 public-ABI seam: cbindgen regenerates the Rust view of
# include/sdf/arc.h and the declaration surfaces must be identical.
(cd "$CRATE" && cargo build --quiet)
GEN="$CRATE/sdf_arc_generated.h"
if [[ ! -f "$GEN" ]]; then
    echo "test_rust_arc: cbindgen produced no ARC header" >&2
    exit 1
fi
python3 "$ROOT/scripts/check_rust_seam.py" "$ROOT/include/sdf/arc.h" "$GEN"

# The staticlib is the opt-in CMake swap artifact; the public arc_*
# symbols stay C-owned until the definition swap lands.
if [[ ! -f "$CRATE/target/debug/libsdf_arc.a" ]]; then
    echo "test_rust_arc: staticlib missing after cargo build" >&2
    exit 1
fi

# W6.18 layout gate: compile one probe against each header in a separate
# translation unit and compare sizeof/offsetof/enum values. The declaration
# diff cannot catch an ABI shape the seam parser does not model.
CC="${CC:-cc}"
if command -v "$CC" >/dev/null 2>&1; then
    TMP="$(mktemp -d)"
    trap 'rm -rf "$TMP"' EXIT
    "$CC" -std=c11 -Wall -Wextra -Werror -I"$ROOT/include" \
        -DARC_HEADER='"sdf/arc.h"' -DARC_SUFFIX=_c \
        -c "$ROOT/tests/c/abi/arc_layout_probe.c" -o "$TMP/probe_c.o"
    "$CC" -std=c11 -Wall -Wextra -Werror -I"$CRATE" \
        -DARC_HEADER='"sdf_arc_generated.h"' -DARC_SUFFIX=_rust \
        -c "$ROOT/tests/c/abi/arc_layout_probe.c" -o "$TMP/probe_rust.o"
    "$CC" -std=c11 -Wall -Wextra -Werror -I"$ROOT/tests/c/abi" \
        "$ROOT/tests/c/abi/arc_layout_check.c" "$TMP/probe_c.o" "$TMP/probe_rust.o" \
        -o "$TMP/arc_layout_check"
    "$TMP/arc_layout_check"
else
    echo "test_rust_arc: no C compiler; skipping the C/Rust layout gate" >&2
fi

"$ROOT/scripts/test_rust_arc_ffi.sh"
"$ROOT/scripts/test_rust_arc_swap.sh"
"$ROOT/scripts/test_rust_arc_pacer_swap.sh"

echo "test_rust_arc: OK (estimator + queue + drain + stats + slab/callback + fixed-slot storage + sidecar pump/mode/shadow records + 20-function ABI seam + layout + staticlib + Rust sidecar C ABI probe + SDF_USE_RUST_ARC=ON C suite + Rust pacer swap suite)"
