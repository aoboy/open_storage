#!/usr/bin/env bash
# W6.18: exercise the Rust ARC sidecar staticlib through the C ABI.
#
# This is the opt-in arm's ABI probe, not the production gate: the C sidecar
# remains the default and the C suite remains authoritative until the pacer
# exports and the CMake swap land.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FFI="$ROOT/src/rust/sdf-arc-ffi"
COMMON="$ROOT/build/libsdf_common.a"

if ! command -v cargo >/dev/null 2>&1; then
    echo "test_rust_arc_ffi: cargo absent; skipping the Rust sidecar ABI probe" >&2
    exit 0
fi

if [[ ! -f "$COMMON" ]]; then
    cmake -S "$ROOT" -B "$ROOT/build" -DCMAKE_BUILD_TYPE=RelWithDebInfo >/dev/null
    cmake --build "$ROOT/build" --target sdf_common --parallel >/dev/null
fi

(cd "$FFI" && cargo fmt --check)
(cd "$FFI" && cargo clippy --all-targets -- -D warnings)
(cd "$FFI" && cargo build --quiet --release --locked)

CC="${CC:-cc}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
"$CC" -std=c11 -Wall -Wextra -Werror -I"$ROOT/include" \
    "$ROOT/tests/c/abi/arc_rust_sidecar_probe.c" \
    "$FFI/target/release/libsdf_arc_ffi.a" "$COMMON" \
    -lm -lpthread -ldl -lrt -lutil -lgcc_s \
    -o "$TMP/arc_rust_sidecar_probe"
"$TMP/arc_rust_sidecar_probe"
