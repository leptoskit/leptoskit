#!/usr/bin/env bash
# Offline regression suite for setup/scripts/bootstrap_cloud_release_access.sh.
#
#   bash setup/scripts/tests/test_bootstrap_cloud_release_access.sh
#
# Uses a stub kubectl, stub op, and stub gh with real openssl CSR/cert signing
# (ephemeral test CA generated at runtime). No live cluster, 1Password account,
# or GitHub API is contacted.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
script="$root/setup/scripts/bootstrap_cloud_release_access.sh"
fixture="$root/setup/scripts/fixtures/cloud_release_cluster.json"

for tool in jq openssl base64 mktemp grep; do
	command -v "$tool" >/dev/null 2>&1 || {
		printf 'error: %s is required\n' "$tool" >&2
		exit 1
	}
done

umask 077
work="$(mktemp -d "${TMPDIR:-/tmp}/bootstrap-cloud-release-test.XXXXXX")"
trap 'rm -rf -- "$work"' EXIT INT TERM

mkdir -p "$work/bin" "$work/ca"

# Ephemeral test CA for signing CSRs issued by the bootstrap script.
openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
	-subj "/CN=test-cluster-ca" \
	-keyout "$work/ca/ca.key" -out "$work/ca/ca.crt" >/dev/null 2>&1
ca_b64="$(base64 <"$work/ca/ca.crt" | tr -d '\n')"

cat >"$work/bin/kubectl" <<'FAKE_KUBECTL'
#!/usr/bin/env bash
set -euo pipefail

for forbidden in \
	LK_RUNTIME_AUTH_KEYS LK_RUNTIME_VAULT_KEYS \
	LK_RUNTIME_S3_ACCESS_KEY_ID LK_RUNTIME_S3_SECRET_ACCESS_KEY \
	LK_RUNTIME_SMTP_URL LK_RUNTIME_MAIL_FROM; do
	if [ -n "${!forbidden+x}" ]; then
		printf 'FAKE_KUBECTL ERROR: leaked %s to kubectl\n' "$forbidden" >&2
		exit 99
	fi
done

printf '%s\n' "$*" >>"$FAKE_KUBECTL_LOG"

ctx=""
kc=""
ns=""
while [ "$#" -gt 0 ]; do
	case "$1" in
	--context) ctx="$2"; shift 2 ;;
	--kubeconfig) kc="$2"; shift 2 ;;
	-n) ns="$2"; shift 2 ;;
	*) break ;;
	esac
done

cmd="${1:-}"
shift || true

case "$cmd" in
config)
	sub="${1:-}"
	shift || true
	case "$sub" in
	current-context) printf 'prod-admin\n' ;;
	view) printf '%s' "$FAKE_CA_B64" ;;
	set-cluster | set-credentials | set-context | use-context)
		# Record a minimal kubeconfig file so chmod/install/auth checks work.
		[ -n "$kc" ] && printf 'apiVersion: v1\nkind: Config\n# %s %s\n' "$sub" "$*" >>"$kc"
		;;
	*) exit 1 ;;
	esac
	;;
get)
	kind="$1"; shift
	name="" ignore_not_found=no jsonpath=""
	while [ "$#" -gt 0 ]; do
		case "$1" in
		--ignore-not-found) ignore_not_found=yes; shift ;;
		-o)
			if [[ "$2" == jsonpath=* ]]; then
				jsonpath="${2#jsonpath=}"
			fi
			shift 2
			;;
		-ojsonpath=*) jsonpath="${1#-ojsonpath=}"; shift ;;
		*) name="$1"; shift ;;
		esac
	done
	case "$kind" in
	csr)
		if [ "$jsonpath" = '{.spec.request}' ]; then
			if [ "${FAKE_TAMPER_CSR:-0}" = "1" ]; then
				printf 'TAMPERED\n'
			else
				cat "$FAKE_CASE/csr.request"
			fi
		elif [ "$jsonpath" = '{.status.certificate}' ]; then
			cat "$FAKE_CASE/csr.cert.b64"
		else
			exit 1
		fi
		;;
	deployment | statefulset | job | secret)
		bucket="${kind}s"
		key="$ns/$name"
		if jq -e --arg b "$bucket" --arg k "$key" '(.[$b] // {})[$k] != null' "$FAKE_STATE" >/dev/null; then
			jq --arg b "$bucket" --arg k "$key" '.[$b][$k]' "$FAKE_STATE"
		elif [ "$ignore_not_found" = "yes" ]; then
			exit 0
		else
			printf 'Error from server (NotFound): %s "%s" not found\n' "$kind" "$name" >&2
			exit 1
		fi
		;;
	*) exit 1 ;;
	esac
	;;
apply)
	dry=no file=""
	while [ "$#" -gt 0 ]; do
		case "$1" in
		--dry-run=server) dry=yes; shift ;;
		-f) file="$2"; shift 2 ;;
		*) shift ;;
		esac
	done
	if [ "$dry" = "no" ]; then
		printf 'apply %s\n' "$file" >>"$FAKE_MUTATION_LOG"
		cat "$file" >>"$FAKE_APPLIED_RBAC"
		printf '\n---\n' >>"$FAKE_APPLIED_RBAC"
	fi
	;;
create)
	file=""
	while [ "$#" -gt 0 ]; do
		case "$1" in
		-f) file="$2"; shift 2 ;;
		*) shift ;;
		esac
	done
	req="$(awk '/^  request: / { print $2 }' "$file")"
	printf '%s' "$req" >"$FAKE_CASE/csr.request"
	printf 'create csr\n' >>"$FAKE_MUTATION_LOG"
	;;
certificate)
	[ "${1:-}" = "approve" ] || exit 1
	openssl base64 -d -A <"$FAKE_CASE/csr.request" >"$FAKE_CASE/csr.pem"
	openssl x509 -req -in "$FAKE_CASE/csr.pem" \
		-CA "$FAKE_CA_DIR/ca.crt" -CAkey "$FAKE_CA_DIR/ca.key" -CAcreateserial \
		-out "$FAKE_CASE/client.crt" -days 90 >/dev/null 2>&1
	openssl base64 -A -in "$FAKE_CASE/client.crt" >"$FAKE_CASE/csr.cert.b64"
	printf 'approve csr\n' >>"$FAKE_MUTATION_LOG"
	;;
wait)
	exit 0
	;;
auth)
	sub="${1:-}"; shift || true
	case "$sub" in
	whoami)
		[ -n "$kc" ] && [ -s "$kc" ] || exit 1
		printf 'USERNAME: leptoskit-release\n'
		;;
	can-i)
		verb="$1" target="$2"; shift 2
		qns=""
		while [ "$#" -gt 0 ]; do
			case "$1" in
			-n) qns="$2"; shift 2 ;;
			*) shift ;;
			esac
		done
		if [ "${FAKE_OVERBROAD_RBAC:-0}" = "1" ] && [ "$target" = "secret/control-app" ]; then
			printf 'yes\n'
			exit 0
		fi
		case "$verb:$target:$qns" in
		patch:deployment/control:leptoskit-cloud-control | \
		create:jobs.batch:leptoskit-cloud-control | \
		get:secret/custom-control-keys:leptoskit-cloud-control | \
		patch:secret/custom-control-keys:leptoskit-cloud-control | \
		get:secret/custom-hot-s3:leptoskit-cloud-control | \
		patch:secret/custom-hot-s3:leptoskit-cloud-control | \
		get:secret/control-secrets:leptoskit-cloud-control | \
		patch:secret/control-secrets:leptoskit-cloud-control | \
		get:secret/object-storage:leptoskit-cloud-control | \
		patch:secret/object-storage:leptoskit-cloud-control | \
		patch:deployment/cluster-worker:kube-system | \
		patch:statefulset/cluster-worker:kube-system | \
		patch:deployment/build-worker:kube-system | \
		patch:statefulset/build-worker:kube-system | \
		patch:deployment/hub:leptoskit-notifications | \
		patch:statefulset/hub:leptoskit-notifications)
			printf 'yes\n'
			exit 0
			;;
		*)
			printf 'no\n'
			exit 1
			;;
		esac
		;;
	*) exit 1 ;;
	esac
	;;
*)
	printf 'FAKE_KUBECTL unsupported: %s\n' "$cmd" >&2
	exit 1
	;;
esac
FAKE_KUBECTL
chmod +x "$work/bin/kubectl"

cat >"$work/bin/op" <<'FAKE_OP'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"$FAKE_OP_LOG"
case "${1:-} ${2:-}" in
"vault list")
	printf '[{"id":"v1","name":"LeptosKit"}]\n'
	;;
"item list")
	printf '[]\n'
	;;
"item create" | "item edit")
	tpl=""
	while [ "$#" -gt 0 ]; do
		case "$1" in
		--template) tpl="$2"; shift 2 ;;
		*) shift ;;
		esac
	done
	[ -n "$tpl" ] && [ -f "$tpl" ] || exit 1
	title="$(jq -r '.title' "$tpl")"
	cp "$tpl" "$FAKE_CASE/op-item-${title}.json"
	;;
*)
	exit 1
	;;
esac
FAKE_OP
chmod +x "$work/bin/op"

cat >"$work/bin/gh" <<'FAKE_GH'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"$FAKE_GH_LOG"
exit 0
FAKE_GH
chmod +x "$work/bin/gh"

passed=0
failures=0
pass_case() {
	passed=$((passed + 1))
	printf 'PASS [%d] %s\n' "$passed" "$1"
}
fail_case() {
	failures=$((failures + 1))
	printf 'FAIL: %s\n' "$1" >&2
}

setup_case() {
	case_dir="$work/cases/$1"
	rm -rf "$case_dir"
	mkdir -p "$case_dir"
	cp "$fixture" "$case_dir/state.json"
	: >"$case_dir/kubectl.log"
	: >"$case_dir/op.log"
	: >"$case_dir/gh.log"
	: >"$case_dir/mutations.log"
	: >"$case_dir/applied-rbac.yaml"
}

CANARY_S3_ID="CANARY-BOOTSTRAP-S3-ID"
CANARY_S3_SECRET="CANARY-BOOTSTRAP-S3-SECRET"
CANARY_SMTP="smtps://user:CANARY-BOOTSTRAP-SMTP@smtp.example.com:465"
CANARY_MAIL="LeptosKit Cloud <cloud@example.com>"

# --- Test 1: Full end-to-end bootstrap with StatefulSets, custom Secrets, 1Password & GitHub ---
setup_case "full-bootstrap"
jq '
	.statefulsets = {
		"kube-system/cluster-worker": (.deployments["kube-system/cluster-worker"] | .kind = "StatefulSet"),
		"leptoskit-notifications/hub": (.deployments["leptoskit-notifications/hub"] | .kind = "StatefulSet")
	}
	| del(.deployments["kube-system/cluster-worker"], .deployments["leptoskit-notifications/hub"])
	| .deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].env |= map(
		if .valueFrom.secretKeyRef.name == "control-secrets" then .valueFrom.secretKeyRef.name = "custom-control-keys"
		elif .valueFrom.secretKeyRef.name == "object-storage" then .valueFrom.secretKeyRef.name = "custom-hot-s3"
		else . end)
	| .secrets["leptoskit-cloud-control/custom-control-keys"] = {
		metadata: {name: "custom-control-keys"},
		data: {
			"auth-keys": ("k1:EXISTING-AUTH-CANARY" | @base64),
			"vault-keys": ("k1:EXISTING-VAULT-CANARY" | @base64)
		}
	}
' "$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"

if CLOUD_RELEASE_KUBECTL="$work/bin/kubectl" \
	CLOUD_RELEASE_OP="$work/bin/op" \
	CLOUD_RELEASE_GH="$work/bin/gh" \
	FAKE_CASE="$case_dir" FAKE_STATE="$case_dir/state.json" \
	FAKE_CA_DIR="$work/ca" FAKE_CA_B64="$ca_b64" \
	FAKE_KUBECTL_LOG="$case_dir/kubectl.log" \
	FAKE_OP_LOG="$case_dir/op.log" FAKE_GH_LOG="$case_dir/gh.log" \
	FAKE_MUTATION_LOG="$case_dir/mutations.log" \
	FAKE_APPLIED_RBAC="$case_dir/applied-rbac.yaml" \
	LK_RUNTIME_S3_ACCESS_KEY_ID="$CANARY_S3_ID" \
	LK_RUNTIME_S3_SECRET_ACCESS_KEY="$CANARY_S3_SECRET" \
	LK_RUNTIME_SMTP_URL="$CANARY_SMTP" \
	LK_RUNTIME_MAIL_FROM="$CANARY_MAIL" \
	"$script" \
		--api-server https://203.0.113.10:6443 \
		--kubeconfig-out "$case_dir/out.kubeconfig" \
		--push-1password \
		--import-cluster-keyrings \
		--deploy-runner cloud-prod-runner \
		>"$case_dir/stdout.log" 2>"$case_dir/stderr.log"; then
	leaked=no
	for canary in "$CANARY_S3_ID" "$CANARY_S3_SECRET" "$CANARY_SMTP" "$CANARY_MAIL" "EXISTING-AUTH-CANARY" "EXISTING-VAULT-CANARY"; do
		if grep -Fq -- "$canary" "$case_dir/stdout.log" "$case_dir/stderr.log" "$case_dir/kubectl.log" "$case_dir/op.log" "$case_dir/gh.log"; then
			leaked=yes
		fi
	done
	if [ "$leaked" = no ] &&
		grep -Fq 'resourceNames: ["custom-control-keys", "custom-hot-s3"]' "$case_dir/applied-rbac.yaml" &&
		grep -Fq 'variable set LEPTOSKIT_DEPLOY_RUNNER --repo leptoskit/leptoskit --body cloud-prod-runner' "$case_dir/gh.log" &&
		[ -f "$case_dir/out.kubeconfig" ] &&
		jq -e '.title == "Deployment" and .fields[0].label == "kubeconfig" and (.fields[0].value | length > 0)' "$case_dir/op-item-Deployment.json" >/dev/null &&
		jq -e '.title == "Runtime"
			and (.fields[] | select(.label == "auth-keys") | .value == "k1:EXISTING-AUTH-CANARY")
			and (.fields[] | select(.label == "vault-keys") | .value == "k1:EXISTING-VAULT-CANARY")' "$case_dir/op-item-Runtime.json" >/dev/null; then
		pass_case "Full bootstrap: custom Secrets, StatefulSets, CSR issuance, RBAC verification, 1Password upsert, and runner variable with zero secret leakage"
	else
		fail_case "Full bootstrap assertions failed (leaked=$leaked): $(cat "$case_dir/stdout.log") $(cat "$case_dir/stderr.log")"
	fi
else
	fail_case "Full bootstrap exited non-zero: $(cat "$case_dir/stderr.log")"
fi

# --- Test 2: Refuses loopback API server offline ---
setup_case "loopback-refused"
if CLOUD_RELEASE_KUBECTL="$work/bin/kubectl" \
	FAKE_CASE="$case_dir" FAKE_STATE="$case_dir/state.json" \
	FAKE_KUBECTL_LOG="$case_dir/kubectl.log" \
	"$script" --api-server https://127.0.0.1:6443 --kubeconfig-out "$case_dir/out.kc" \
	>"$case_dir/stdout.log" 2>"$case_dir/stderr.log"; then
	fail_case "Loopback API server was not refused"
elif [ ! -s "$case_dir/kubectl.log" ] && grep -Fq "must not use a loopback address" "$case_dir/stderr.log"; then
	pass_case "Refuses loopback --api-server offline before contacting cluster"
else
	fail_case "Unexpected loopback refusal behavior: $(cat "$case_dir/stderr.log")"
fi

# --- Test 3: Refuses tampered pending CSR before approval ---
setup_case "tampered-csr"
if CLOUD_RELEASE_KUBECTL="$work/bin/kubectl" \
	FAKE_CASE="$case_dir" FAKE_STATE="$case_dir/state.json" \
	FAKE_CA_DIR="$work/ca" FAKE_CA_B64="$ca_b64" \
	FAKE_TAMPER_CSR=1 \
	FAKE_KUBECTL_LOG="$case_dir/kubectl.log" \
	FAKE_MUTATION_LOG="$case_dir/mutations.log" \
	FAKE_APPLIED_RBAC="$case_dir/applied-rbac.yaml" \
	"$script" --api-server https://203.0.113.10:6443 --kubeconfig-out "$case_dir/out.kc" \
	>"$case_dir/stdout.log" 2>"$case_dir/stderr.log"; then
	fail_case "Tampered CSR was approved"
elif ! grep -Fq "approve csr" "$case_dir/mutations.log" && grep -Fq "refusing to approve" "$case_dir/stderr.log"; then
	pass_case "Refuses to approve a CSR whose cluster payload does not match"
else
	fail_case "Tampered CSR check failed: $(cat "$case_dir/stderr.log")"
fi

# --- Test 4: Aborts if negative RBAC check fails (control-app accessible) ---
setup_case "overbroad-rbac"
if CLOUD_RELEASE_KUBECTL="$work/bin/kubectl" \
	FAKE_CASE="$case_dir" FAKE_STATE="$case_dir/state.json" \
	FAKE_CA_DIR="$work/ca" FAKE_CA_B64="$ca_b64" \
	FAKE_OVERBROAD_RBAC=1 \
	FAKE_KUBECTL_LOG="$case_dir/kubectl.log" \
	FAKE_MUTATION_LOG="$case_dir/mutations.log" \
	FAKE_APPLIED_RBAC="$case_dir/applied-rbac.yaml" \
	"$script" --api-server https://203.0.113.10:6443 --kubeconfig-out "$case_dir/out.kc" \
	>"$case_dir/stdout.log" 2>"$case_dir/stderr.log"; then
	fail_case "Overbroad RBAC was not rejected"
elif [ ! -f "$case_dir/out.kc" ] && grep -Fq "secret/control-app" "$case_dir/stderr.log"; then
	pass_case "Aborts before writing kubeconfig if release identity can read control-app"
else
	fail_case "Overbroad RBAC check failed: $(cat "$case_dir/stderr.log")"
fi

# --- Test 5: --dry-run performs zero cluster, 1Password, or GitHub mutations ---
setup_case "dry-run"
if CLOUD_RELEASE_KUBECTL="$work/bin/kubectl" \
	CLOUD_RELEASE_OP="$work/bin/op" \
	CLOUD_RELEASE_GH="$work/bin/gh" \
	FAKE_CASE="$case_dir" FAKE_STATE="$case_dir/state.json" \
	FAKE_CA_DIR="$work/ca" FAKE_CA_B64="$ca_b64" \
	FAKE_KUBECTL_LOG="$case_dir/kubectl.log" \
	FAKE_OP_LOG="$case_dir/op.log" FAKE_GH_LOG="$case_dir/gh.log" \
	FAKE_MUTATION_LOG="$case_dir/mutations.log" \
	FAKE_APPLIED_RBAC="$case_dir/applied-rbac.yaml" \
	"$script" --dry-run --push-1password --deploy-runner test-runner \
	>"$case_dir/stdout.log" 2>"$case_dir/stderr.log"; then
	if [ ! -s "$case_dir/mutations.log" ] && [ ! -s "$case_dir/op.log" ] && [ ! -s "$case_dir/gh.log" ]; then
		pass_case "--dry-run verifies RBAC server admission with zero persistent mutations"
	else
		fail_case "--dry-run made unexpected writes"
	fi
else
	fail_case "--dry-run failed: $(cat "$case_dir/stderr.log")"
fi

# --- Test 6: --generate-fresh-keyrings creates independent k1:<base64url> keys ---
setup_case "fresh-keyrings"
if CLOUD_RELEASE_KUBECTL="$work/bin/kubectl" \
	CLOUD_RELEASE_OP="$work/bin/op" \
	FAKE_CASE="$case_dir" FAKE_STATE="$case_dir/state.json" \
	FAKE_CA_DIR="$work/ca" FAKE_CA_B64="$ca_b64" \
	FAKE_KUBECTL_LOG="$case_dir/kubectl.log" \
	FAKE_OP_LOG="$case_dir/op.log" \
	FAKE_MUTATION_LOG="$case_dir/mutations.log" \
	FAKE_APPLIED_RBAC="$case_dir/applied-rbac.yaml" \
	LK_RUNTIME_S3_ACCESS_KEY_ID="$CANARY_S3_ID" \
	LK_RUNTIME_S3_SECRET_ACCESS_KEY="$CANARY_S3_SECRET" \
	LK_RUNTIME_SMTP_URL="$CANARY_SMTP" \
	LK_RUNTIME_MAIL_FROM="$CANARY_MAIL" \
	"$script" --skip-csr --push-1password --generate-fresh-keyrings \
	>"$case_dir/stdout.log" 2>"$case_dir/stderr.log"; then
	if jq -e '
		(.fields[] | select(.label == "auth-keys") | .value) as $a
		| (.fields[] | select(.label == "vault-keys") | .value) as $v
		| ($a | test("^k1:[A-Za-z0-9_-]{43}$"))
		and ($v | test("^k1:[A-Za-z0-9_-]{43}$"))
		and ($a != $v)
	' "$case_dir/op-item-Runtime.json" >/dev/null; then
		pass_case "--generate-fresh-keyrings generates distinct k1:<32-byte-base64url> auth and vault keys"
	else
		fail_case "Fresh keyring format check failed"
	fi
else
	fail_case "--generate-fresh-keyrings failed: $(cat "$case_dir/stderr.log")"
fi

if [ "$failures" -ne 0 ]; then
	printf '\nFAILED: %d failure(s), %d passed\n' "$failures" "$passed" >&2
	exit 1
fi
printf '\nOK: %d bootstrap test(s) passed\n' "$passed"
