#!/usr/bin/env bash
# W6.18: differential check of the ARC auto parameters (C pacer vs Rust).
#
# Both binaries run the same fixed-clock stream and print (U, delta, G) on
# change plus the final release/guard counters. The outputs must be identical.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FFI="$ROOT/src/rust/sdf-arc-ffi"
BUILD="$ROOT/build"

if ! command -v cargo >/dev/null 2>&1; then
    echo "test_rust_arc_auto_diff: cargo absent; skipping" >&2
    exit 0
fi

cmake -S "$ROOT" -B "$BUILD" -DCMAKE_BUILD_TYPE=RelWithDebInfo >/dev/null
cmake --build "$BUILD" --target sdf_arc sdf_common --parallel >/dev/null

(cd "$FFI" && cargo build --quiet --release --locked --features pacer)

CC="${CC:-cc}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
"$CC" -std=c11 -Wall -Wextra -Werror -I"$ROOT/include" \
    "$ROOT/tests/c/abi/arc_auto_params_diff.c" \
    "$BUILD/libsdf_arc.a" "$BUILD/libsdf_common.a" -lm -lpthread \
    -o "$TMP/auto_c"
"$CC" -std=c11 -Wall -Wextra -Werror -I"$ROOT/include" \
    "$ROOT/tests/c/abi/arc_auto_params_diff.c" \
    "$FFI/target/release/libsdf_arc_ffi.a" "$BUILD/libsdf_common.a" \
    -lm -lpthread -ldl -lrt -lutil -lgcc_s \
    -o "$TMP/auto_rust"

"$TMP/auto_c" >"$TMP/c.txt"
"$TMP/auto_rust" >"$TMP/rust.txt"
if ! diff -u "$TMP/c.txt" "$TMP/rust.txt"; then
    echo "test_rust_arc_auto_diff: FAIL (C and Rust parameter traces differ)" >&2
    exit 1
fi
changes="$(grep -c '^params ' "$TMP/c.txt")"
echo "test_rust_arc_auto_diff: OK ($changes parameter change(s); identical C/Rust trace)"
