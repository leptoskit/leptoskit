# Cloud release credentials

The Cloud control plane needs seven values to release. They live in one dedicated 1Password vault, `LeptosKit`, in two Secure Note items: `Deployment` carries the kubeconfig and `Runtime` carries the six runtime values. [`with_cloud_release_secrets.sh`](../../setup/scripts/with_cloud_release_secrets.sh) resolves all seven in one MonoSecret run and starts the release command with them in its environment.

- Manifest: [`deploy/cloud/monosecret.toml`](../../deploy/cloud/monosecret.toml), profile `cloud-release`.
- Fixture: [`with_cloud_release_secrets_test.sh`](../../setup/scripts/with_cloud_release_secrets_test.sh).
- Platform: [Cloud platform operations](cloud-platform.md).

The release workflow that calls the wrapper, the Kubernetes release adapter and the reviewed cluster permissions are separate changes. This page covers the vault, the read-only reader and the wrapper. It grants no cluster permission and deploys nothing.

## Vault layout

One vault, `LeptosKit`, holding two Secure Note items at the top level. There is no item named `LeptosKit` and no section: `Deployment` carries the kubeconfig and `Runtime` carries the other six values. The field labels are the contract.

| Item         | Field label            | Environment variable              | Value                                                                                    |
| ------------ | ---------------------- | --------------------------------- | ---------------------------------------------------------------------------------------- |
| `Deployment` | `kubeconfig`           | `LK_DEPLOY_KUBECONFIG`            | Complete kubeconfig YAML for the existing cluster                                        |
| `Runtime`    | `auth-keys`            | `LK_RUNTIME_AUTH_KEYS`            | `id:key` pairs, newest first, each key 32 random bytes in unpadded base64url             |
| `Runtime`    | `vault-keys`           | `LK_RUNTIME_VAULT_KEYS`           | The same form, newest first, and never a key from `auth-keys`                            |
| `Runtime`    | `s3-access-key-id`     | `LK_RUNTIME_S3_ACCESS_KEY_ID`     | Bucket-scoped object-storage access key ID                                               |
| `Runtime`    | `s3-secret-access-key` | `LK_RUNTIME_S3_SECRET_ACCESS_KEY` | The matching object-storage secret                                                       |
| `Runtime`    | `smtp-url`             | `LK_RUNTIME_SMTP_URL`             | `smtps://USER:PASSWORD@smtp.example.com:465`, or `smtp://…:587?tls=required`             |
| `Runtime`    | `mail-from`            | `LK_RUNTIME_MAIL_FROM`            | A sender the mail provider has verified, such as `LeptosKit Cloud <cloud@leptoskit.com>` |

Every field is concealed. Preserve the line breaks in `kubeconfig`: the value is raw YAML in one field, not base64 and not a file reference.

- `auth-keys` and `vault-keys` are comma-separated `id:key` pairs, newest first. Any listed key verifies an old code or opens an old sealed value; the first one signs and seals new ones. `vault-keys` must not contain any key that `auth-keys` contains.
- `kubeconfig` must be self-contained: embedded `certificate-authority-data` and either `client-certificate-data`/`client-key-data` or a bearer `token`, with no `exec:` plugin, no file paths and no `auth-provider`. Its identity is a scoped release identity for the existing cluster, not the cluster's bootstrap administrator. The wrapper exports the YAML itself as `LK_DEPLOY_KUBECONFIG`, not a path; the rollout writes it to a mode-0600 file and sets `KUBECONFIG`.
- `smtp-url` and `mail-from` are required outside `--dev`; the server refuses to start without both.

For an existing installation, copy both keyrings and the object-storage and SMTP values from the running system verbatim. Never regenerate an existing keyring: a new `auth-keys` invalidates every session and sign-in code, and a new `vault-keys` without the old key makes sealed organisation data unreadable. Rotation is additive and keeps old pairs until nothing depends on them.

## 1. Create the vault and items

In the 1Password Mac app, click **+** beside the team account name, choose **New Vault**, name it exactly **LeptosKit**, and click **Create**. Limit human access to the operators who maintain production. In that vault, create two Secure Note items named **Deployment** and **Runtime**. Add custom fields with the exact labels in the table above. Use concealed fields for credentials. Preserve line breaks in the kubeconfig field.

For an **existing installation**, you can read the current keyrings on an operator Mac from the production admin context. The first command displays only the name of the referenced Secret. The second copies just one decoded keyring to the clipboard. Paste it directly into the corresponding field, then repeat with `vault-keys`. Disable clipboard history for the operation and clear the clipboard after pasting. Use the equivalent private transfer route on other systems.

```sh
kubectl -n leptoskit-cloud-control get deployment control \
  -o jsonpath='{.spec.template.spec.containers[?(@.name=="control")].env[?(@.name=="LEPTOSKIT_CLOUD_AUTH_KEYS")].valueFrom.secretKeyRef.name}'

# Substitute the Secret name printed above. On macOS base64 -D decodes.
kubectl -n leptoskit-cloud-control get secret YOUR_CONTROL_SECRET \
  -o jsonpath='{.data.auth-keys}' | base64 -D | pbcopy
```

For a **brand-new installation with no Cloud sessions or encrypted data**, generate each keyring independently. On a Mac, run this once, paste into `auth-keys`, run it a second time, and paste into `vault-keys`. Each invocation generates a fresh 32-byte key in the format the server accepts.

```sh
(printf 'k1:' && openssl rand -base64 32 | tr '+/' '-_' | tr -d '=\n') | pbcopy
```

On later rotations, prepend a new `id:key` pair with a fresh ID to the comma-separated ring and retain old keys while any sessions or encrypted data depend on them. Keep the PostgreSQL credentials issued by CloudNativePG and the TLS material issued by cert-manager under their existing controllers. The optional notifications pairing code is used during hub enrollment.

## 2. Create or obtain the deployment kubeconfig

Have a platform administrator verify the production context and the required workloads. Use the real cluster's configuration. A kubeconfig by itself does not provision Kubernetes, DNS, TLS, storage, mail, or workers. If the platform has not been bootstrapped, follow the [Cloud platform operations](cloud-platform.md) runbook first.

```sh
kubectl config current-context
kubectl -n leptoskit-cloud-control get deployment/control job/control-migrate
kubectl -n kube-system get deployment/cluster-worker
# For installations with these components enabled:
kubectl -n kube-system get deployment/build-worker
kubectl -n leptoskit-notifications get deployment/hub
```

If your administrator already provides a self-contained, least-privilege release kubeconfig, use that credential and skip certificate issuance. It must work unattended with embedded authentication and a verified TLS connection. An admin kubeconfig or a config requiring a laptop-only login plugin is unsuitable. If the cluster API is private, give the deployment runner a private network path to it.

**Check the runner's network path.** The standard LeptosKit k3s configuration restricts the Kubernetes API port (TCP 6443) to administrator and cluster network ranges. For a private API, use a trusted Linux x64 deployment runner on an allowed network, or a runner with a fixed egress address allowed by the cluster. Keep a private deployment runner restricted to trusted workflows. Which runner the release workflow uses is part of that separate change.

**One issuance option for k3s** is a dedicated Kubernetes client certificate for user `leptoskit-release`. This requires a cluster with the Kubernetes API client signer enabled and an administrator who can approve certificate requests. The example requests 90 days. The signer decides the actual validity. Run the commands in a single private Bash session on the administrator's machine. This creates a fresh credential. Do not run this section once per release.

```bash
set -euo pipefail
umask 077
work="$(mktemp -d)"
admin_ctx="$(kubectl config current-context)"
csr="leptoskit-release-$(date -u +%Y%m%d%H%M%S)"
openssl req -new -newkey rsa:3072 -nodes -subj '/CN=leptoskit-release' \
  -keyout "$work/client.key" -out "$work/client.csr"
request="$(openssl base64 -A -in "$work/client.csr")"
kubectl --context "$admin_ctx" create -f - <<YAML
apiVersion: certificates.k8s.io/v1
kind: CertificateSigningRequest
metadata:
  name: ${csr}
spec:
  signerName: kubernetes.io/kube-apiserver-client
  request: ${request}
  expirationSeconds: 7776000
  usages: ["client auth"]
YAML

# Match the cluster's pending request to the public CSR just generated.
test "$(kubectl --context "$admin_ctx" get csr "$csr" -o jsonpath='{.spec.request}')" = "$request"
openssl req -in "$work/client.csr" -noout -subject
kubectl --context "$admin_ctx" certificate approve "$csr"
kubectl --context "$admin_ctx" wait --for=jsonpath='{.status.certificate}' "csr/$csr" --timeout=90s
kubectl --context "$admin_ctx" get csr "$csr" -o jsonpath='{.status.certificate}' \
  | openssl base64 -d -A > "$work/client.crt"
openssl x509 -in "$work/client.crt" -noout -subject -enddate
```

Assemble a kubeconfig using the cluster's public CA and the **newly issued** client key and certificate. Set `api_server` to the actual TLS-verified address reachable by the release runner. A loopback k3s address in a local admin config is only valid on that machine. Use your administrator's authoritative API-server CA if the admin config uses a system trust store and does not carry one.

```bash
api_server='https://REPLACE-WITH-YOUR-KUBERNETES-API:6443'
kubectl --context "$admin_ctx" config view --minify --flatten --raw \
  -o jsonpath='{.clusters[0].cluster.certificate-authority-data}' \
  | openssl base64 -d -A > "$work/cluster-ca.crt"
openssl x509 -in "$work/cluster-ca.crt" -noout -subject

cfg="$work/release.kubeconfig"
kubectl --kubeconfig "$cfg" config set-cluster leptoskit-production \
  --server="$api_server" --certificate-authority="$work/cluster-ca.crt" --embed-certs=true
kubectl --kubeconfig "$cfg" config set-credentials leptoskit-release \
  --client-certificate="$work/client.crt" --client-key="$work/client.key" --embed-certs=true
kubectl --kubeconfig "$cfg" config set-context leptoskit-release \
  --cluster=leptoskit-production --user=leptoskit-release --namespace=leptoskit-cloud-control
kubectl --kubeconfig "$cfg" config use-context leptoskit-release
kubectl --kubeconfig "$cfg" auth whoami
```

**Authorization is a separate step.** When the release change lands, have the cluster administrator apply its reviewed namespaced release Roles and RoleBindings to this identity (for the certificate above, subject kind `User`, name `leptoskit-release`). Use the production Secret and workload names. The rollout needs to update Cloud's designated runtime Secrets, run the control migration, update the enabled Deployments and check readiness. Creating Jobs in the control namespace is a sensitive grant. Keep it local to that namespace. Keep cluster-wide administration with the platform operators.

Check the identity with its own kubeconfig. The first three sample checks should print `yes` after the bindings are in place. The last should print `no`.

```sh
kubectl --kubeconfig "$cfg" auth can-i patch deployment/control -n leptoskit-cloud-control
kubectl --kubeconfig "$cfg" auth can-i create jobs.batch -n leptoskit-cloud-control
kubectl --kubeconfig "$cfg" auth can-i patch deployment/cluster-worker -n kube-system
if kubectl --kubeconfig "$cfg" auth can-i create clusterrolebindings.rbac.authorization.k8s.io; then
  echo "Stop and remove the cluster-wide grant before using this credential." >&2
  exit 1
fi
```

On macOS, `pbcopy < "$cfg"` copies only the finished deployment kubeconfig. Paste it into `LeptosKit → Deployment → kubeconfig`. Verify the item saved, clear the clipboard with `pbcopy < /dev/null`, and remove the temporary copies of the private key and kubeconfig from the issuance machine. Record the certificate's actual expiry and schedule renewal before that date. See [Kubernetes client certificate issuance](https://kubernetes.io/docs/tasks/tls/certificate-issue-client-csr/).

## 3. Give the release reader access

On 1Password.com open **Developer → Directory → Other → Create a Service Account**. Name it **LeptosKit GitHub Deploy**. Disable vault creation. Select only **LeptosKit**, open its permission settings, and enable **Read Items** only. Leave other vaults and 1Password Environments unselected. Create the account. The token is shown once. Save any recovery copy in an operator-only vault. This account can read both items in `LeptosKit` and any additional items you later put in that vault. See [1Password service account setup](https://developer.1password.com/docs/service-accounts/get-started/).

Open the repository's **Settings → Environments → cloud-production**. Under **Environment secrets**, choose **Add environment secret**, enter **OP_SERVICE_ACCOUNT_TOKEN**, and paste the service account token. Save it. Preserve the existing deployment rule permitting only the `main` branch. The kubeconfig and runtime values stay in 1Password. Pages needs no 1Password token. See [GitHub environment secrets](https://docs.github.com/en/actions/how-tos/write-workflows/choose-what-workflows-do/use-secrets#creating-secrets-for-an-environment).

## 4. Resolve the values

The wrapper fixes its own manifest and profile; it ignores `MONOSECRET_FILE`, `MONOSECRET_PROFILE`, `MONOSECRET_PROVIDER` and the legacy `SECRETSPEC_*` overrides, so a shared checkout cannot point it at another store. It checks for MonoSecret 0.5.0 or newer and the reader token before any provider call.

```text
OP_SERVICE_ACCOUNT_TOKEN=… \
  setup/scripts/with_cloud_release_secrets.sh <command> [args…]
```

The wrapper passes the command and its arguments through unchanged, keeps the caller's other environment variables (`RELEASE_SHA`, the image digests and so on), and adds exactly the seven `LK_*` names above. It prints no value and propagates the command's exit status. A missing item or field names the variable; a provider refusal stops with an authentication error. Neither prints a value it did read. A missing token or MonoSecret older than 0.5.0 stops the wrapper before the command starts.

`OP_SERVICE_ACCOUNT_TOKEN` is declared with the built-in `env` provider and no `ref` only so `run --include` unsets it in the child. It is a scrub marker, never an injected value. The wrapper selects the seven names explicitly, so an inherited `LK_*` value cannot survive resolution.

MonoSecret enables its local access audit log on first use in a fresh home directory and prints one value-free note with the log path. After that, a successful run is silent. Do not enable `set -x` in the calling step: it prints the caller's own variables.

Confirm the shape without displaying a value. Every release name must report `"resolved"`.

```text
monosecret --file deploy/cloud/monosecret.toml \
  --reason "confirm the Cloud release vault shape" \
  check --profile cloud-release --json
```

## 5. Run the fixture

The fixture runs the committed wrapper against the real MonoSecret CLI and a stub `op` that serves two dummy items. It needs no 1Password account, service-account token, network call or cluster. It checks the vault layout, the exact item and field identity, all seven values including the multiline kubeconfig, the scrubbed token, a refused provider, a missing item and field, the version gate, and exit-code propagation.

```text
setup/scripts/with_cloud_release_secrets_test.sh
```

It requires MonoSecret 0.5.0 exactly and `jq` on `PATH`; the job that runs it must provide both. A different MonoSecret version fails the pin instead of silently changing the provider request sequence.

## 6. Accept the first release

After the workflows and reviewed cluster permissions land, verify the first release in GitHub Actions. Check all of the following before calling production ready:

1. The expected tag is public, points to the intended commit on `main`, and the release workflow reports the Cloud and website runs for that version.
2. The protected Cloud job resolves the seven expected fields through MonoSecret and can reach the Kubernetes API. The migration completes. Each enabled workload becomes ready on its expected image digest.
3. The public Cloud origin's `/readyz` succeeds, and a test account can complete a real sign-in using the configured sender. A readiness endpoint alone does not exercise SMTP delivery.
4. The Pages job passes its site smoke checks and deploys the exact release build. Open [leptoskit.dev](https://leptoskit.dev) and check the released docs. Keep the existing Pages domain and DNS settings.

If a release fails, use the failed job's name to identify the boundary: vault access and field names, Kubernetes network and TLS, RBAC, migration and readiness, or Pages. Correct that boundary before retrying. A failed or rate-limited 1Password read should be diagnosed once before any retry. When a static credential expires, rotate its vault field; when the reader token is rotated, update the GitHub environment secret.

## What never receives the token

`OP_SERVICE_ACCOUNT_TOKEN` is only ever a reader credential for the resolution step. It never goes into the child environment of the release command, a Kubernetes Secret, a kubeconfig, an image, a workflow artifact, `$GITHUB_ENV`, `$GITHUB_OUTPUT`, a command-line argument, a log line, a test fixture, a second vault or the repository.

## Scope

This is the credential and vault layer: the manifest, the wrapper, the two items and the fixture. The rollout that consumes the values, the container images and the Pages deployment are separate changes. The wrapper exports the SMTP pair and the object-storage pair; putting them where the Deployment reads them is the rollout's responsibility.
