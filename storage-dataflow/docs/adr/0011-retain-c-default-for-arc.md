# ADR-0011: Retain C as the Default ARC Implementation

**Status:** Accepted
**Date:** 2026-12-09
**Related:** [ADR-0003](0003-rust-migration-order.md),
[ADR-0006](0006-arc-abi-v2.md), [ADR-0009](0009-golden-vector-parity.md),
[ADR-0010](0010-retain-c-default-for-lt.md),
[W6.18 comparison review](../design/w6.18-arc-comparison-window.md),
[Implementation plan W6.18](../design/08-implementation-plan.md)

## Context

W6.18 ported the corrected ARC pacer and sidecar to Rust behind the unchanged
C ABI. Two opt-in builds exist:

- `SDF_USE_RUST_ARC=ON` replaces only the sidecar; the C pacer stays.
- `SDF_USE_RUST_ARC_PACER=ON` (with the sidecar option) replaces the whole
  public ARC surface; the C pacer/heap/offset units and the C-white-box
  `arc_core` test are excluded.

The default is `OFF/OFF`. Local evidence covers declaration/layout/archive
symbols, 39 crate tests, both swap CTest suites, four system e2e harnesses,
per-variant Python and installed consumers, a fixed-clock auto-parameter
differential, and C ASan+UBSan on the full swap. Paired timings exist only as
unnamed local observations.

## Decision

C remains the default ARC implementation.

1. `SDF_USE_RUST_ARC` and `SDF_USE_RUST_ARC_PACER` stay opt-in; neither is
   required to build, install, or package the stack.
2. No C ARC source is removed. The public ABI, golden vectors, package names,
   and installed archive names are unchanged.
3. The Rust arm stays a comparison candidate. It must pass the same suites
   and consumers before any revisit.
4. Revisit requires a hosted matrix at a recorded revision and seven paired
   same-runner samples (or a documented decision to retain the status quo
   while evidence remains insufficient).

## Consequences

- Both implementations are maintained and gated; the C arm remains the
  production path.
- The comparison window stays open. The known gaps in the review (caller-
  memory pacer slab with no destroy entry, `try_lock` submission vs the C
  SPSC ring, uninstrumented Rust, absent RPM/cluster/TLS evidence) are
  recorded rather than waived.
- Rollback is trivial because no switch occurs: the default build never
  contains the Rust ARC objects.

## Alternatives considered

- **Flip the default to Rust ARC.** Rejected: hosted evidence at this
  revision and paired named-runner samples are absent; a local unnamed
  observation is not a performance result.
- **Remove the C ARC arm.** Rejected: no evidence supports it and the ABI
  contract plus the existing consumers depend on the C default.
- **Keep the Rust arm unbuilt.** Rejected: both arms must keep compiling and
  passing the suite so the comparison stays honest and reversible.
