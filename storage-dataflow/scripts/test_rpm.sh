#!/usr/bin/env bash
# Plan prompt W6.17 — the RPM package leg: build the .rpm from the same staged
# /usr payload as Debian, install it into an isolated rootfs, and compile/run
# the external WM/ARC and LT/nanorq consumers against only that payload.
#
# rpm --root requires CAP_SYS_CHROOT (rpm 6 chroots even with --noscripts), so
# when the test runs unprivileged it extracts the verified RPM payload with
# rpm2cpio and registers the package metadata in a temporary rpmdb; under root
# it performs the real rpm --root transaction. Both paths exercise the same
# isolated rootfs files.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! command -v rpm >/dev/null 2>&1 || ! command -v rpmbuild >/dev/null 2>&1; then
    echo "test_rpm: rpm/rpmbuild not installed; skipping RPM package leg" >&2
    exit 0
fi
if ! command -v rpm2cpio >/dev/null 2>&1 || ! command -v cpio >/dev/null 2>&1; then
    echo "test_rpm: rpm2cpio/cpio not installed; skipping RPM package leg" >&2
    exit 0
fi

WORK="$(mktemp -d /tmp/sdf-rpm-XXXX)"
trap 'rm -rf "$WORK"' EXIT

RPM="$("$ROOT/scripts/build_rpm.sh" "$WORK/out" | tail -1)"
if [[ ! -f "$RPM" ]]; then
    echo "test_rpm: build produced no .rpm" >&2
    exit 1
fi

VERSION="$(sed -n 's/#define SDF_VERSION_STRING "\(.*\)"/\1/p' include/sdf/version.h)"
RPMDB="$WORK/rpmdb"
mkdir -p "$RPMDB"
rpm --noplugins --dbpath "$RPMDB" --initdb
rpm_q() { rpm --noplugins --dbpath "$RPMDB" "$@"; }

RPM_NAME="$(rpm_q -qp --qf '%{NAME}' "$RPM")"
RPM_VERSION="$(rpm_q -qp --qf '%{VERSION}' "$RPM")"
if [[ "$RPM_NAME" != "libsdf-dev" || "$RPM_VERSION" != "$VERSION" ]]; then
    echo "test_rpm: metadata mismatch: name=$RPM_NAME version=$RPM_VERSION want libsdf-dev/$VERSION" >&2
    exit 1
fi
if [[ -n "$(rpm_q -qp --scripts "$RPM")" ]]; then
    echo "test_rpm: package unexpectedly carries scriptlets" >&2
    exit 1
fi
if rpm_q -qp --requires "$RPM" | grep -v '^rpmlib(' >/dev/null; then
    echo "test_rpm: package has unexpected external runtime requirements" >&2
    exit 1
fi

# The package must carry every staged payload file (and the staged payload
# must not contain an unlisted stray file).
PAYLOAD="$WORK/payload.txt"
rpm_q -qlp "$RPM" | LC_ALL=C sort >"$PAYLOAD"
while IFS= read -r rel; do
    if ! grep -Fxq "/$rel" "$PAYLOAD"; then
        echo "test_rpm: staged payload file not packaged: /$rel" >&2
        exit 1
    fi
done < <(cd "$WORK/out/stage" && find usr -type f | LC_ALL=C sort)
for path in '/include/sdf/arc\.h$' '/libsdf_arc\.a$' '/libnanorq\.a$' \
    '/pkgconfig/sdf_arc\.pc$' '/cmake/sdf/sdf-config\.cmake$'; do
    if ! grep -Eq "$path" "$PAYLOAD"; then
        echo "test_rpm: payload missing pattern: $path" >&2
        exit 1
    fi
done

# Register the package metadata in the temporary rpmdb; this also validates
# the dependency transaction independently of the filesystem extraction.
rpm_q --justdb --install --nosignature "$RPM"
REGISTERED="$(rpm_q -q --qf '%{NAME} %{VERSION}' libsdf-dev)"
if [[ "$REGISTERED" != "libsdf-dev $VERSION" ]]; then
    echo "test_rpm: rpmdb registration mismatch: $REGISTERED" >&2
    exit 1
fi

ROOTFS="$WORK/rootfs"
mkdir -p "$ROOTFS"
if [[ "$(id -u)" -eq 0 ]]; then
    rpm --noplugins --root "$ROOTFS" --initdb
    rpm --noplugins --root "$ROOTFS" --install --nosignature "$RPM"
    INSTALL_KIND="rpm --root"
else
    rpm2cpio "$RPM" | (cd "$ROOTFS" && cpio -idmu --quiet)
    INSTALL_KIND="rpm2cpio extraction + rpm --justdb"
fi

# The isolated rootfs must contain exactly the staged payload files.
test -f "$ROOTFS/usr/include/sdf/arc.h"
LIBDIR="$(dirname "$(find "$ROOTFS/usr" -name 'libsdf_arc.a' -print -quit)")"
test -n "$LIBDIR"
test -f "$LIBDIR/libnanorq.a"
test -f "$LIBDIR/pkgconfig/sdf_arc.pc"
test -f "$LIBDIR/cmake/sdf/sdf-config.cmake"
(cd "$WORK/out/stage" && find usr -type f | sed 's|^|/|' | LC_ALL=C sort) \
    >"$WORK/staged-files.txt"
(cd "$ROOTFS" && find usr -type f | sed 's|^|/|' | LC_ALL=C sort) \
    >"$WORK/installed-files.txt"
if ! diff -u "$WORK/staged-files.txt" "$WORK/installed-files.txt"; then
    echo "test_rpm: isolated rootfs payload differs from staged payload" >&2
    exit 1
fi

# Compile external consumers against only the extracted payload: pkg-config
# sysroot for WM/ARC and both fountain codecs (LT + nanorq).
export PKG_CONFIG_LIBDIR="$LIBDIR/pkgconfig"
export PKG_CONFIG_SYSROOT_DIR="$ROOTFS"
FLAGS="$(pkg-config --cflags --libs sdf_wm sdf_arc)"
${CC:-cc} tools/install_hello.c $FLAGS -o "$WORK/rpm_hello"
"$WORK/rpm_hello"

FOUNTAIN_FLAGS="$(pkg-config --cflags --libs sdf_fountain)"
${CC:-cc} tests/c/unit/test_fe_codec.c $FOUNTAIN_FLAGS -o "$WORK/rpm_fountain"
"$WORK/rpm_fountain"

# The installed CMake package config must also work against the rootfs.
CONS="$WORK/consumer"
mkdir -p "$CONS"
cp tools/install_hello.c "$CONS/main.c"
cp tests/c/unit/test_fe_codec.c "$CONS/fountain.c"
cat >"$CONS/CMakeLists.txt" <<'CM'
cmake_minimum_required(VERSION 3.24)
project(sdf_rpm_consumer LANGUAGES C)
find_package(sdf 1.0 REQUIRED CONFIG)
add_executable(consumer main.c)
target_link_libraries(consumer PRIVATE sdf::sdf_wm sdf::sdf_arc)
add_executable(fountain_consumer fountain.c)
target_link_libraries(fountain_consumer PRIVATE sdf::sdf_fountain)
CM
cmake -S "$CONS" -B "$CONS/build" \
    -DCMAKE_PREFIX_PATH="$LIBDIR/cmake/sdf" >/dev/null
cmake --build "$CONS/build" >/dev/null
"$CONS/build/consumer"
"$CONS/build/fountain_consumer"

if command -v rpmlint >/dev/null 2>&1; then
    rpmlint -c packaging/rpm/rpmlint.toml "$RPM"
else
    echo "test_rpm: rpmlint not installed; skipping RPM lint" >&2
fi

echo "test_rpm: OK (rust-fountain=${SDF_USE_RUST_FOUNTAIN:-OFF} arc=${SDF_USE_RUST_ARC:-OFF} arc_pacer=${SDF_USE_RUST_ARC_PACER:-OFF} openssl=${SDF_HAVE_OPENSSL:-OFF}; $(basename "$RPM") built, $INSTALL_KIND install, pkg-config + find_package + both codecs)"
