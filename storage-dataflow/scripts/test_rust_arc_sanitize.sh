#!/usr/bin/env bash
# W6.18: ASan+UBSan and TSan on the full Rust ARC swap.
#
# Only the C translation units are instrumented (CMake C flags); the Rust
# staticlib is not. Leak detection stays enabled: the placed Rust pacer keeps
# all dynamic storage inside the caller's arc_sizeof() buffer.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if ! command -v cargo >/dev/null 2>&1; then
    echo "test_rust_arc_sanitize: cargo absent; skipping" >&2
    exit 0
fi
BUILD="$ROOT/build-rust-arc-asan"
cmake -S "$ROOT" -B "$BUILD" -DCMAKE_BUILD_TYPE=Debug \
    -DSDF_USE_RUST_ARC=ON -DSDF_USE_RUST_ARC_PACER=ON \
    -DCMAKE_C_FLAGS="-fsanitize=address,undefined -fno-omit-frame-pointer -g" >/dev/null
cmake --build "$BUILD" --parallel
ctest --test-dir "$BUILD" --output-on-failure

TSAN="$ROOT/build-rust-arc-tsan"
cmake -S "$ROOT" -B "$TSAN" -DCMAKE_BUILD_TYPE=Debug \
    -DSDF_USE_RUST_ARC=ON -DSDF_USE_RUST_ARC_PACER=ON \
    -DCMAKE_C_FLAGS="-fsanitize=thread -fno-omit-frame-pointer -g" >/dev/null
cmake --build "$TSAN" --parallel
TSAN_OPTIONS=halt_on_error=1 ctest --test-dir "$TSAN" --output-on-failure

echo "test_rust_arc_sanitize: OK (C ASan+UBSan and TSan on the Rust pacer+sidecar; Rust uninstrumented, leak detection enabled)"
