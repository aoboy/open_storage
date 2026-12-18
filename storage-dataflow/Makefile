.PHONY: all build test bench bench-paired bench-arc-paired bench-arc-paired-history https-test e2e helm format lint doc clean asan tsan ci install deb rpm wheel wheel-test rust-seam rust-fountain rust-arc

# Gates run serially (plan W0.5): a gate that races another gate is not
# a gate.
.NOTPARALLEL:

all: build

build:
	./scripts/build.sh

test:
	./scripts/run_tests.sh

bench:
	./scripts/run_bench.sh

bench-paired:
	./scripts/bench_fountain_paired.sh

# W6.18 comparison window: paired C/Rust ARC benchmark (recorded only).
bench-arc-paired:
	./scripts/bench_arc_paired.sh

# W6.12/W6.18 retention check: needs seven paired samples on a named runner.
bench-arc-paired-history:
	python3 scripts/bench_arc_paired_history.py \
		--history out/bench/arc_paired.txt $(if $(RUNNER),--runner "$(RUNNER)",)

e2e:
	./tests/system/e2e_cache_fill.sh
	./tests/system/e2e_repair.sh
	./tests/system/e2e_apply.sh
	./tests/system/e2e_shm_chain.sh

helm:
	./scripts/test_helm.sh

format:
	./scripts/format_c.sh --write

lint:
	./scripts/lint.sh

doc:
	./scripts/build_doc.sh

# Sanitizer gates (plan W0.5): separate build trees, full suite each.
asan:
	cmake -S . -B build-asan -DCMAKE_BUILD_TYPE=Debug \
	    -DCMAKE_C_FLAGS="-fsanitize=address,undefined -fno-omit-frame-pointer -g" >/dev/null
	cmake --build build-asan --parallel
	ctest --test-dir build-asan --output-on-failure

tsan:
	cmake -S . -B build-tsan -DCMAKE_BUILD_TYPE=Debug \
	    -DCMAKE_C_FLAGS="-fsanitize=thread -fno-omit-frame-pointer -g" >/dev/null
	cmake --build build-tsan --parallel
	ctest --test-dir build-tsan --output-on-failure

# Local CI gate (plan W0.5, mirroring the wack_a_mole `make ci` shape):
# format/tidy where installed (lint.sh skips cleanly), build + full
# suite, then both sanitizer legs.
ci: lint test asan tsan install deb rpm wheel-test e2e helm rust-seam rust-fountain rust-arc https-test
	@echo "ci gate green: lint(+skips) test asan tsan install deb rpm wheel-test e2e helm rust-seam rust-fountain rust-arc(+skips) https-test"

# W6.15 — OpenSSL-backed HTTPS origin tests (skips when OpenSSL is absent).
https-test:
	./scripts/test_origin_https.sh

# Plan W5.3 — the Rust seam leg (advisory without cargo; see the script).
rust-seam:
	./scripts/test_rust_seam.sh

# Plan W6.8 — functional Rust: C/Rust full-suite A/B, Rust ASan+UBSan,
# installed CFFI/pkg-config/find_package and the Debian package surface.
rust-fountain:
	./scripts/test_rust_fountain.sh

rust-arc:
	./scripts/test_rust_arc.sh

# Plan W5.2 — the install leg (DESTDIR-staged pkg-config + find_package).
install:
	./scripts/test_install.sh

# Plan W6.6 — the Debian package leg (build + dpkg-install + consumer).
deb:
	./scripts/test_deb.sh

# Plan W6.17 — the RPM package leg (build + isolated-rootfs install + consumers).
rpm:
	./scripts/test_rpm.sh

# Plan W6.16 — the installable Python/CFFI wheel and its isolated venv leg.
wheel:
	./scripts/build_wheel.sh

wheel-test:
	./scripts/test_wheel.sh

clean:
	rm -rf build build-asan build-tsan out
