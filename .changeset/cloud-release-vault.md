---
"release": patch
---

# Keep Cloud release credentials in one dedicated vault

`setup/scripts/with_cloud_release_secrets.sh` resolves the Cloud control plane's deployment kubeconfig and six runtime values from the `Deployment` and `Runtime` items of the dedicated `LeptosKit` 1Password vault, in one MonoSecret 0.5.0 run. The service-account token is scrubbed from the child environment, no value reaches an argument or log, and a missing item, missing field, refused provider or old CLI stops the command before it starts. `docs/agents/cloud-release-secrets.md` is the operator guide: vault setup, kubeconfig issuance, the reader, the manifest contract and the fixture's local run.
