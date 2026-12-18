#!/usr/bin/env bash
# W6.18 installed consumer matrix: pkg-config, find_package, CFFI, wheel,
# and Debian, for the sidecar-only and the full pacer+sidecar swap.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if ! command -v cargo >/dev/null 2>&1; then
    echo "test_rust_arc_consumers: cargo absent; skipping" >&2
    exit 0
fi
for variant in "ON OFF sidecar" "ON ON pacer+sidecar"; do
    set -- $variant
    export SDF_USE_RUST_ARC="$1"
    export SDF_USE_RUST_ARC_PACER="$2"
    label="$3"
    echo "test_rust_arc_consumers: $label"
    "$ROOT/scripts/test_install.sh"
    "$ROOT/scripts/test_wheel.sh"
    "$ROOT/scripts/test_deb.sh"
    "$ROOT/scripts/test_rpm.sh"
done
unset SDF_USE_RUST_ARC SDF_USE_RUST_ARC_PACER
echo "test_rust_arc_consumers: OK (install + wheel + debian + rpm for sidecar-only and full swap)"
