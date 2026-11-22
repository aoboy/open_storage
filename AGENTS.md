# Project Agent Instructions

## Start here (token-saving order)

1. `git status -sb; git log -3` — confirm HEAD, branch, and untracked files.
2. Read `storage-dataflow/docs/ops/agent-memory-state.md` for the dated
   snapshot (auto-loaded through `opencode.jsonc`).
3. Read `storage-dataflow/AGENTS.md` when working under `storage-dataflow/`;
   it auto-loads on the first project read.
4. Use `storage-dataflow/docs/ops/agent-memory.md` only when the task is broad
   or unfamiliar; jump to the section you need.

## Truth hierarchy

Executed tests and the git tree > the plan ledger
(`storage-dataflow/docs/design/08-implementation-plan.md`) > `README.md` >
agent memory. Memory is a cache: if it conflicts with the tree or a fresh gate,
fix the memory. Never claim hosted CI, TLS, performance, soak, or cluster
evidence that was not actually executed.

## Project map

- Implementation: `storage-dataflow/` (C data plane, Python control plane,
  Rust opt-in arms). Public C ABI: `storage-dataflow/include/sdf/`.
- Canonical backlog: `storage-dataflow/docs/design/08-implementation-plan.md`
  (2.2k lines — read the status header or grep for a prompt, not the whole file).
- Design baseline: `storage-dataflow/docs/design/00-overview.md` (1k lines —
  read on demand).
- C/C++ work: follow `storage-dataflow/AGENTS.md` and load the `c-coding-style`
  skill.
- Structural questions: load the `graphify` skill for bounded caller/impact
  queries against the local code graph (`graphify-out/`, gitignored). Verify
  citations; the graph is not ABI evidence.

## Repo hygiene

- Root `README.md` is a symlink to `storage-dataflow/README.md`; edit only the
  target.
- `this_session.txt` is local scratch. Never commit or delete it.
- Do not hand-edit vendored `third_party/` code, `tests/c/golden_json.h`,
  cbindgen-generated headers, or generated CFFI artifacts.
