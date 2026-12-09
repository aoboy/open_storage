#!/usr/bin/env bash
# W6.18: run the full Python suite against each ARC variant's CFFI extension.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if ! command -v cargo >/dev/null 2>&1 || ! python3 -c 'import cffi' >/dev/null 2>&1; then
    echo "test_rust_arc_python: cargo or cffi absent; skipping" >&2
    exit 0
fi
if ! python3 -c 'import pytest' >/dev/null 2>&1; then
    echo "test_rust_arc_python: pytest absent; skipping the variant Python leg" >&2
    exit 0
fi

for spec in "build-rust-arc ON OFF sidecar" "build-rust-arc-pacer ON ON pacer+sidecar"; do
    set -- $spec
    build="$ROOT/$1"
    arc="$2"
    pacer="$3"
    label="$4"
    echo "test_rust_arc_python: $label"
    cmake -S "$ROOT" -B "$build" -DCMAKE_BUILD_TYPE=RelWithDebInfo \
        -DSDF_USE_RUST_ARC="$arc" -DSDF_USE_RUST_ARC_PACER="$pacer" >/dev/null
    cmake --build "$build" --parallel >/dev/null
    fixtures="$build/metrics-fixtures"
    mkdir -p "$fixtures"
    rm -f "$fixtures"/{arc,wm,fluid}.prom
    SDF_METRICS_FIXTURE_DIR="$fixtures" ctest --test-dir "$build" --output-on-failure >/dev/null
    python3 "$ROOT/bindings/cffi/build_ffi.py" --build-dir "$build" --out "$build/cffi"
    SDF_CFFI_DIR="$build/cffi" SDF_METRICS_FIXTURE_DIR="$fixtures" \
        PYTHONPATH="$ROOT/python:$ROOT/bindings/cffi" \
        python3 -m pytest "$ROOT/tests/python" -q
done
echo "test_rust_arc_python: OK (full Python suite for sidecar-only and full swap)"
