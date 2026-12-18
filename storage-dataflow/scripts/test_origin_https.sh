#!/usr/bin/env bash
# W6.15: build the HTTP origin driver with OpenSSL and run the HTTPS tests.
#
# Skips cleanly when OpenSSL development files or the openssl CLI are absent;
# the default build keeps SDF_HAVE_OPENSSL=OFF and https:// fail-closed.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! command -v pkg-config >/dev/null 2>&1 || ! pkg-config --exists openssl; then
    echo "test_origin_https: OpenSSL development files not found; skipping" >&2
    exit 0
fi
if ! command -v openssl >/dev/null 2>&1; then
    echo "test_origin_https: openssl CLI not found; skipping" >&2
    exit 0
fi

BUILD="$ROOT/build-openssl"
cmake -S "$ROOT" -B "$BUILD" -DCMAKE_BUILD_TYPE=RelWithDebInfo \
    -DSDF_HAVE_OPENSSL=ON >/dev/null
cmake --build "$BUILD" --parallel >/dev/null
ctest --test-dir "$BUILD" -R 'origin_http|origin_https' --output-on-failure
echo "test_origin_https: OK (SDF_HAVE_OPENSSL=ON; verified HTTPS fetch + failure cases)"
