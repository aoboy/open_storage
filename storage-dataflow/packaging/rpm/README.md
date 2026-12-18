# RPM packaging (plan prompt W6.17)

Target: RHEL 9 / Rocky Linux 9 compatible x86_64 (`el9`), using an
`rpmbuild` 4.16-compatible spec (`libsdf-dev.spec.in`). Local builds in this
repository are exercised with the host `rpmbuild` (Ubuntu 26.04 RPM 6.0.1);
authoritative EL9 `rpm`/`dnf` installation evidence still requires an EL9
rootfs, container, VM, or `mock` runner and is not claimed by the local leg.

`libsdf-dev.spec.in` is the package manifest. `@SDF_VERSION@` is substituted
by `scripts/build_rpm.sh` from `include/sdf/version.h`; do not hard-code a
version here. The package name stays `libsdf-dev`, and the payload is the same
staged `/usr` install surface as `scripts/build_deb.sh`: public headers,
static archives (including the vendored `libnanorq.a`), pkg-config files and
the CMake `find_package(sdf)` config. On x86_64 RPM targets the payload uses
the RPM libdir (`/usr/lib64`), not Debian's `/usr/lib/x86_64-linux-gnu`. The
package is a development payload only: no shared library, no scriptlets, no
runtime dependencies, no Python control plane (the wheel is separate), and no
data-plane sidecar. The build script forwards the existing variant options
(`SDF_USE_RUST_FOUNTAIN`, `SDF_USE_RUST_ARC`, `SDF_USE_RUST_ARC_PACER`,
`SDF_HAVE_OPENSSL`).

    ./scripts/build_rpm.sh    # build/rpm/libsdf-dev-<version>-1[.dist].<arch>.rpm
    ./scripts/test_rpm.sh     # build + isolated-rootfs install + consumers
    make rpm                  # same test leg through make

`scripts/test_rpm.sh` verifies the package name/version against
`include/sdf/version.h`, checks that every staged payload file is packaged,
checks for no scriptlets or external runtime requirements, installs into an
isolated rootfs, and compiles/runs `tools/install_hello.c` (WM + ARC + origin)
and `tests/c/unit/test_fe_codec.c` (LT + nanorq) plus a `find_package(sdf)`
consumer against only that payload. Under root it uses `rpm --root`;
unprivileged (RPM 6 needs `CAP_SYS_CHROOT` for transactions even with
`--noscripts`) it extracts the verified payload with `rpm2cpio` and registers
the package in a temporary rpmdb. `rpmlint` runs with
`packaging/rpm/rpmlint.toml` when installed (the config filters policy
exceptions for this static development payload); otherwise the leg reports the
skip. A skipped leg (missing `rpm`, `rpmbuild`, `rpm2cpio`, or `cpio`) is not
evidence.

## Install, upgrade, rollback, uninstall

On a RHEL 9 / Rocky 9 host or image (the target environment; not exercised in
this sandbox unless an EL9 environment is provided):

    sudo rpm -i libsdf-dev-<version>-1.el9.x86_64.rpm             # or: sudo dnf install ./...
    sudo rpm -U libsdf-dev-<newversion>-1.el9.x86_64.rpm          # or: sudo dnf upgrade ./...
    sudo rpm -U --oldpackage libsdf-dev-<oldversion>-1.el9.x86_64.rpm  # rollback/downgrade
    sudo rpm -e libsdf-dev                                       # or: sudo dnf remove libsdf-dev

The package installs only under `/usr` and has no scriptlets or runtime
dependencies. `rpm -ql libsdf-dev` lists the owned files before removal;
uninstall/upgrade remove or replace exactly the packaged files. Package
signing, repository metadata, and `dnf` history rollback are distribution
operations outside this artifact test. The `License: LicenseRef-Proprietary`
field comes from `LICENSE`. Local template/package success is not a
target-distro or cluster deployment claim.
