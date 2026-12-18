#!/usr/bin/env bash
# W6.18: randomized C/Rust sidecar differential (ops, applies, records, render).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FFI="$ROOT/src/rust/sdf-arc-ffi"
BUILD="$ROOT/build"

if ! command -v cargo >/dev/null 2>&1; then
    echo "test_rust_arc_sidecar_diff: cargo absent; skipping" >&2
    exit 0
fi

cmake -S "$ROOT" -B "$BUILD" -DCMAKE_BUILD_TYPE=RelWithDebInfo >/dev/null
cmake --build "$BUILD" --target sdf_arc sdf_common --parallel >/dev/null
(cd "$FFI" && cargo build --quiet --release --locked)

CC="${CC:-cc}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
"$CC" -std=c11 -Wall -Wextra -Werror -I"$ROOT/include" \
    "$ROOT/tests/c/abi/arc_sidecar_diff.c" \
    "$BUILD/libsdf_arc.a" "$BUILD/libsdf_common.a" -lm -lpthread \
    -o "$TMP/sidecar_c"
"$CC" -std=c11 -Wall -Wextra -Werror -I"$ROOT/include" \
    "$ROOT/tests/c/abi/arc_sidecar_diff.c" \
    "$FFI/target/release/libsdf_arc_ffi.a" "$BUILD/libsdf_common.a" \
    -lm -lpthread -ldl -lrt -lutil -lgcc_s \
    -o "$TMP/sidecar_rust"

timeout 60 "$TMP/sidecar_c" >"$TMP/c.txt"
timeout 60 "$TMP/sidecar_rust" >"$TMP/rust.txt"
python3 "$ROOT/scripts/check_arc_sidecar_diff.py" "$TMP/c.txt" "$TMP/rust.txt"
