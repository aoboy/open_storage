#!/usr/bin/env bash
# Plan prompt W6.17 — control-plane Helm chart lint/template gate.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CHART="$ROOT/packaging/helm/sdf"
HELM="${HELM:-helm}"
KUBECONFORM="${KUBECONFORM:-kubeconform}"

if ! command -v "$HELM" >/dev/null 2>&1; then
    echo "test_helm: helm not installed; skipping chart lint/template" >&2
    exit 0
fi

OUT="$ROOT/out/helm"
mkdir -p "$OUT"

require() {
    if ! grep -q "$2" "$1"; then
        echo "test_helm: $1 missing: $2" >&2
        exit 1
    fi
}

forbid() {
    if grep -q "$2" "$1"; then
        echo "test_helm: $1 must not contain: $2" >&2
        exit 1
    fi
}

"$HELM" lint --strict "$CHART"
for env in dev staging prod; do
    values="$CHART/values-$env.yaml"
    "$HELM" lint --strict "$CHART" -f "$values"
    rendered="$OUT/$env.yaml"
    "$HELM" template sdf "$CHART" -f "$values" >"$rendered"
    for expected in "kind: Deployment" "kind: Service" "name: control-plane" \
        "path: /healthz" "path: /readyz" "readOnlyRootFilesystem: true" \
        "kind: Pod" "helm.sh/hook: test" "test-readyz" "8080/readyz"; do
        require "$rendered" "$expected"
    done
    case "$env" in
        dev)
            forbid "$rendered" "kind: PodDisruptionBudget"
            forbid "$rendered" "kind: NetworkPolicy"
            ;;
        staging)
            require "$rendered" "kind: PodDisruptionBudget"
            require "$rendered" "maxUnavailable: 1"
            forbid "$rendered" "kind: NetworkPolicy"
            ;;
        prod)
            require "$rendered" "kind: PodDisruptionBudget"
            require "$rendered" "maxUnavailable: 1"
            require "$rendered" "kind: NetworkPolicy"
            require "$rendered" "protocol: UDP"
            require "$rendered" "port: 53"
            ;;
    esac
done
"$HELM" template sdf "$CHART" >"$OUT/default.yaml"
require "$OUT/default.yaml" "helm.sh/hook: test"
forbid "$OUT/default.yaml" "kind: PodDisruptionBudget"
forbid "$OUT/default.yaml" "kind: NetworkPolicy"

# The minAvailable arm of the PDB template (defaults, enabled explicitly).
"$HELM" template sdf "$CHART" --set podDisruptionBudget.enabled=true >"$OUT/pdb-minavailable.yaml"
require "$OUT/pdb-minavailable.yaml" "kind: PodDisruptionBudget"
require "$OUT/pdb-minavailable.yaml" "minAvailable: 1"
forbid "$OUT/pdb-minavailable.yaml" "maxUnavailable"

if command -v "$KUBECONFORM" >/dev/null 2>&1; then
    "$KUBECONFORM" -strict -summary "$OUT"/*.yaml
else
    echo "test_helm: kubeconform not installed; skipping schema validation" >&2
fi

echo "test_helm: OK (lint + dev/staging/prod templates -> $OUT)"
