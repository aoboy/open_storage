#!/usr/bin/env bash
# Rebuild the optional local Graphify code graph.
#
# Code-only extraction uses tree-sitter: no API key, network, or model tokens.
# The graph is a local cache (graphify-out/ is gitignored); no project gate
# depends on it. Tested with graphifyy 0.9.115.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

if ! command -v graphify >/dev/null 2>&1; then
    echo "graphify is not installed; structural queries fall back to rg." >&2
    echo "Install (user-local, optional):" >&2
    echo "  uv tool install --python 3.13 graphifyy==0.9.115" >&2
    exit 1
fi

echo "graphify $(graphify --version | awk '{print $2}')"
graphify extract . --code-only
graphify cluster-only . --no-label --no-viz

python3 - "$ROOT/graphify-out/graph.json" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as handle:
    graph = json.load(handle)

commit = (graph.get("built_at_commit") or "")[:12]
print(
    f"graph: {len(graph['nodes'])} nodes, {len(graph['links'])} edges, "
    f"built at {commit or 'unknown'}"
)
PY
