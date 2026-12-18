#!/usr/bin/env bash
# Plan prompt W6.17 — build a real .rpm from the W5.2/W6.6 /usr install surface.
#
# Same staged DESTDIR payload as the Debian package, packaged with rpmbuild.
# The spec targets RHEL 9 / Rocky Linux 9 x86_64 (rpmbuild 4.16-compatible
# subset); the host rpmbuild produces the artifact and the local test leg
# installs it into an isolated rootfs. The target libdir comes from RPM itself
# (/usr/lib64 on x86_64 EL9, not Debian's /usr/lib/x86_64-linux-gnu).
# Usage: scripts/build_rpm.sh [OUT_DIR] (default build/rpm).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
umask 022

OUT="${1:-$ROOT/build/rpm}"
BUILD="$OUT/build"
STAGE="$OUT/stage"
TOPDIR="$OUT/rpmbuild"

if ! command -v rpm >/dev/null 2>&1 || ! command -v rpmbuild >/dev/null 2>&1; then
    echo "build_rpm: rpm and rpmbuild are required" >&2
    exit 1
fi

VERSION="$(sed -n 's/#define SDF_VERSION_STRING "\(.*\)"/\1/p' include/sdf/version.h)"
ARCH="$(rpm --eval '%{_arch}')"
RPM_LIBDIR="$(rpm --eval '%{_libdir}')"
if [[ -z "$VERSION" || -z "$ARCH" || -z "$RPM_LIBDIR" ]]; then
    echo "build_rpm: could not read version/architecture/libdir" >&2
    exit 1
fi
if [[ "$RPM_LIBDIR" != /usr/* ]]; then
    echo "build_rpm: unexpected rpm libdir: $RPM_LIBDIR" >&2
    exit 1
fi
LIBDIR_REL="${RPM_LIBDIR#/usr/}"

rm -rf "$BUILD" "$STAGE" "$TOPDIR"
mkdir -p "$OUT" "$TOPDIR/BUILD" "$TOPDIR/RPMS" "$TOPDIR/SOURCES" \
    "$TOPDIR/SPECS" "$TOPDIR/SRPMS"

# /usr (not /usr/local): this is a system package, and the .pc files
# bake the configure-time prefix.
cmake -S . -B "$BUILD" -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_INSTALL_PREFIX=/usr \
    -DCMAKE_INSTALL_LIBDIR="$LIBDIR_REL" \
    -DSDF_USE_RUST_FOUNTAIN="${SDF_USE_RUST_FOUNTAIN:-OFF}" \
    -DSDF_USE_RUST_ARC="${SDF_USE_RUST_ARC:-OFF}" \
    -DSDF_USE_RUST_ARC_PACER="${SDF_USE_RUST_ARC_PACER:-OFF}" \
    -DSDF_HAVE_OPENSSL="${SDF_HAVE_OPENSSL:-OFF}" >/dev/null
cmake --build "$BUILD" --parallel >/dev/null
DESTDIR="$STAGE" cmake --install "$BUILD" >/dev/null

SPEC="$TOPDIR/SPECS/libsdf-dev.spec"
sed -e "s/@SDF_VERSION@/$VERSION/g" \
    packaging/rpm/libsdf-dev.spec.in >"$SPEC"

rpmbuild --quiet -bb \
    --define "_topdir $TOPDIR" \
    --define "sdf_stage $STAGE" \
    --dbpath "$TOPDIR/rpmdb" \
    "$SPEC" >/dev/null

RPM_FILE="$(find "$TOPDIR/RPMS" -type f -name '*.rpm' -print -quit)"
if [[ -z "$RPM_FILE" || ! -f "$RPM_FILE" ]]; then
    echo "build_rpm: rpmbuild produced no .rpm" >&2
    exit 1
fi

cp -f "$RPM_FILE" "$OUT/"
echo "$OUT/$(basename "$RPM_FILE")"
