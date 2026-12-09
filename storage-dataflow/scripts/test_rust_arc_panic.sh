#!/usr/bin/env bash
# W6.18: prove a panic inside an FFI export is contained.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FFI="$ROOT/src/rust/sdf-arc-ffi"
BUILD="$ROOT/build"
if ! command -v cargo >/dev/null 2>&1; then
    echo "test_rust_arc_panic: cargo absent; skipping" >&2
    exit 0
fi
cmake -S "$ROOT" -B "$BUILD" -DCMAKE_BUILD_TYPE=RelWithDebInfo >/dev/null
cmake --build "$BUILD" --target sdf_common --parallel >/dev/null
(cd "$FFI" && cargo build --quiet --release --locked --features pacer,panic-test)
CC="${CC:-cc}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
"$CC" -std=c11 -Wall -Wextra -Werror -I"$ROOT/include" \
    "$ROOT/tests/c/abi/arc_panic_probe.c" \
    "$FFI/target/release/libsdf_arc_ffi.a" "$BUILD/libsdf_common.a" \
    -lm -lpthread -ldl -lrt -lutil -lgcc_s -o "$TMP/arc_panic_probe"
"$TMP/arc_panic_probe"
