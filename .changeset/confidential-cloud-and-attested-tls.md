---
leptoskit_codepush: minor
leptoskit_cloud_runtime: minor
leptoskit_cloud_platform: minor
---

Add confidential-computing RA-TLS session verification and confidential Kubernetes runtime support:

- `leptoskit_codepush::verify::attestation`: `wasm32`-compatible `TeeKind` (AMD SEV-SNP, Intel TDX, AWS Nitro, Contrast), `HardwareMeasurement`, `AttestationPolicy`, `AttestationEvidence`, `TlsChannelBinding`, `expected_ratls_report_data`, and explicit fail-closed `AttestedSessionMachine` requiring pinned hardware root verification with zero mock/self-reported approvals.
- `leptoskit_cloud_runtime`: `ConfidentialTee`, `RuntimeProfile`, `Policy::confidential` (enforcing exact TEE `runtimeClassName` match and forbidding gateway-terminating HTTP wake interceptors), Traefik `IngressRouteTCP` TLS pass-through (`tls.passthrough: true`, `HostSNI`, port 443, TCP health probes), `confidential_runtime_class`, and fail-closed `confidential_exec_block_admission_policy` blocking `pods/exec`, `pods/attach`, `pods/portforward`, and `pods/ephemeralcontainers`.
- `leptoskit_cloud_platform`: `confidential_platform_addons` combining the TEE `RuntimeClass` and exec-blocking `ValidatingAdmissionPolicy` for confidential tenant namespaces.
- Updated `docs/agents/verification-plan.md` and `docs/src/guide/30-verifying-releases.md`.
