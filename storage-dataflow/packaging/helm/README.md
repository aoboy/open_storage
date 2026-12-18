# Helm packaging

The control-plane chart lives in [`sdf/`](sdf/). It deploys only the Python
control plane and mounts reviewed `wm.toml`, `fluid.toml`, and `arc.toml`
configuration from an existing ConfigMap. It includes an opt-in
PodDisruptionBudget, an opt-in NetworkPolicy (ingress limited to the health
port, DNS egress), and a `helm test` hook that probes `/readyz` through the
Service.

```sh
HELM=/path/to/helm make helm
```

The local gate runs `helm lint --strict`, renders default plus dev/staging/prod values and the `minAvailable` PDB arm, asserts the hook and policy resources per environment, and schema-validates them with kubeconform when available. It is not cluster deployment evidence; the chart
still needs an available kind/cluster plus a real image and environment
ConfigMap before readiness, rollback, or control-operation claims are made.

Uninstall with `helm uninstall sdf -n sdf`; delete a dedicated ConfigMap
separately if it belongs to this release. See `sdf/README.md`.

RPM packaging lives under [`../rpm/`](../rpm/) and its local leg is
`scripts/test_rpm.sh`; target EL9 build/install and cluster deployment remain
external evidence.
