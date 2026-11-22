---
name: Graphify
description: Use for bounded cross-file structural questions in open_storage — callers, callees, change impact, module wiring, and which tests exercise a symbol — when graphify-out/graph.json exists or can be rebuilt. Not for exact text, ABI/layout, macros, or cross-language C/Python/Rust seams.
---

# Graphify structural queries

Graphify is an optional local code graph. Code extraction uses tree-sitter and
costs no model tokens; a query returns a bounded subgraph with `file:line`
citations. It is a map, not evidence: cited source and tests win.

## Preconditions

- `graphify --version` must work. If it is absent, fall back to `rg`; do not
  block the task and do not add Graphify as a build dependency.
- The graph is `graphify-out/graph.json` at the repository root (gitignored).
  Run these commands from that root; graph and `path::symbol` paths are
  root-relative.
- If it is missing, or source changed since it was built, rebuild from the
  repository root:
  `storage-dataflow/scripts/graphify_refresh.sh` (about 2 s, no LLM, no
  network). For a small edit, `graphify update .` is incremental.
- Freshness is stamped in `graphify-out/GRAPH_REPORT.md` ("Built from commit").

## Use it for

- Callers/callees of a C, Python, Rust, or shell symbol.
- Which tests exercise a symbol or module.
- Change impact across first-party files (`affected`).
- Import/module wiring inside one language.
- Architectural hubs and community boundaries (`god-nodes`).
- Locating the few files worth reading before a broad search.

## Do not use it for

- Exact strings, error messages, flags, or configuration values: use `rg`.
- Struct sizes, offsets, enum values, or ABI layout: use the C/Rust layout
  probe and compiler, never the graph.
- Macros, function-pointer tables, vtables, or dynamic dispatch: the static
  graph under-approximates them.
- Cross-language seams. The 2026-11-22 graph has no Python CFFI→C edges and no
  Rust `extern "C"` declaration→C definition edges. Use `rg`, the public
  headers, `nm`, `scripts/check_rust_seam.py`, and the layout gate.
- The file currently being edited: read it directly.
- Build status or test results: run the gate.

## Commands

Resolve a symbol to `path::symbol` when a bare name is ambiguous (C and Rust
often declare the same ABI name). Exit code 3 lists the candidates.

```bash
# Direct neighbors: declarations, callers, references, tests.
graphify explain "storage-dataflow/src/c/arc/arc_sidecar_main.c::arc_sidecar_pump_once"

# Reverse callers/impact. Keep depth at 1 unless the answer needs a second hop.
graphify affected "storage-dataflow/src/c/arc/arc_sidecar_main.c::arc_sidecar_pump_once" \
  --relation calls --depth 1

# Focused traversal. Prefer --seed over keyword matching; cap the answer.
graphify query "how does the sidecar apply releases" \
  --seed "storage-dataflow/src/c/arc/arc_sidecar_main.c::arc_sidecar_pump_once" \
  --context call --depth 1 --budget 800

# Connection between two known nodes. Add --undirected when direction is unsure.
graphify path "storage-dataflow/python/sdf/cli/main.py::_serve" \
  "storage-dataflow/src/c/arc/arc_sidecar_main.c::arc_sidecar_start" --undirected

# Onboarding only: the handful of highest-degree nodes.
graphify god-nodes --top 10
```

Rules:

- Always pass `--budget` (600–1200) and keep `--depth` at 1–2. The budget
  limits traversal, but a complete answer can still print more once every node
  fits; use `affected` or `explain` for the smallest result. If truncated,
  narrow with `--context` or a seed; do not raise the budget blindly.
- Treat `INFERRED`/`AMBIGUOUS` edges as leads. Verify every citation with a
  targeted `rg` or source read before editing or claiming behavior.
- `affected` is not a complete impact list. Confirm with `rg` and the tests.
- Do not paste raw graph dumps into the final answer. Summarize the path and
  cite `file:line`.
- Do not run `graphify benchmark`: it compares against reading the whole
  corpus, which is not this project's workflow.

## Fallback

If graphify is missing, the graph cannot be rebuilt, or a query returns no
match, use normal tools (`rg`, headers, source, tests). The graph is an
optimization, never a gate.
