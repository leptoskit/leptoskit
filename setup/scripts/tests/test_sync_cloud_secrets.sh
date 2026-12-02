#!/usr/bin/env bash
# Offline security & regression test suite for setup/scripts/sync_cloud_secrets.sh
# and .github/workflows/sync-cloud-secrets.yml.
#
#   bash setup/scripts/tests/test_sync_cloud_secrets.sh
#
# Uses a narrow fake kubectl + stub curl with zero network, cluster, or
# 1Password access.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
sync_script="$root/setup/scripts/sync_cloud_secrets.sh"
sync_workflow="$root/.github/workflows/sync-cloud-secrets.yml"
deploy_workflow="$root/.github/workflows/deploy-cloud-release.yml"
fixture="$root/setup/scripts/fixtures/cloud_release_cluster.json"
rbac_main="$root/setup/scripts/cloud_release_rbac.yaml"

for tool in jq openssl base64 mktemp grep; do
	command -v "$tool" >/dev/null 2>&1 || {
		printf 'error: %s is required\n' "$tool" >&2
		exit 1
	}
done

umask 077
work="$(mktemp -d "${TMPDIR:-/tmp}/sync-cloud-secrets-test.XXXXXX")"
trap 'rm -rf -- "$work"' EXIT INT TERM

mkdir -p "$work/bin" "$work/certs"

openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
	-subj "/CN=test-ca" \
	-keyout "$work/certs/ca.key" -out "$work/certs/ca.crt" >/dev/null 2>&1
openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
	-subj "/CN=leptoskit-release" \
	-keyout "$work/certs/client.key" -out "$work/certs/client.crt" >/dev/null 2>&1

ca_b64="$(base64 <"$work/certs/ca.crt" | tr -d '\n')"
client_crt_b64="$(base64 <"$work/certs/client.crt" | tr -d '\n')"
client_key_b64="$(base64 <"$work/certs/client.key" | tr -d '\n')"

valid_mtls_kubeconfig="$(jq -nc --arg ca "$ca_b64" --arg crt "$client_crt_b64" --arg key "$client_key_b64" '
	{apiVersion:"v1",kind:"Config","current-context":"prod",
	 clusters:[{name:"prod",cluster:{server:"https://203.0.113.10:6443","certificate-authority-data":$ca}}],
	 users:[{name:"leptoskit-release",user:{"client-certificate-data":$crt,"client-key-data":$key}}],
	 contexts:[{name:"prod",context:{cluster:"prod",user:"leptoskit-release"}}]}')"

cat >"$work/bin/kubectl" <<'FAKE_KUBECTL'
#!/usr/bin/env bash
set -euo pipefail

mode_of() { stat -c '%a' "$1" 2>/dev/null || stat -f '%Lp' "$1"; }

for forbidden in \
	LK_DEPLOY_KUBECONFIG LK_RUNTIME_AUTH_KEYS LK_RUNTIME_VAULT_KEYS \
	LK_RUNTIME_S3_ACCESS_KEY_ID LK_RUNTIME_S3_SECRET_ACCESS_KEY \
	LK_RUNTIME_SMTP_URL LK_RUNTIME_MAIL_FROM OP_SERVICE_ACCOUNT_TOKEN; do
	if [ -n "${!forbidden+x}" ]; then
		printf 'FAKE_KUBECTL ERROR: leaked env var %s to kubectl child\n' "$forbidden" >&2
		exit 99
	fi
done

printf '%s\n' "$*" >>"$FAKE_CALL_LOG"

if [ -n "${KUBECONFIG:-}" ] && [ -f "$KUBECONFIG" ]; then
	[ "$(mode_of "$KUBECONFIG")" = "600" ] || { printf 'kubeconfig mode not 600\n' >&2; exit 98; }
	[ "$(mode_of "$(dirname "$KUBECONFIG")")" = "700" ] || { printf 'workdir mode not 700\n' >&2; exit 98; }
fi

if [ "${1:-}" = "config" ] && [ "${2:-}" = "view" ]; then
	jq '.' "$KUBECONFIG"
	exit 0
fi

printf '%s\n' "$*" >>"$FAKE_API_LOG"

rbac_allows() {
	local ns="$1" verb="$2" resource="$3" name="${4:-}"
	jq -er --arg ns "$ns" --arg v "$verb" --arg r "$resource" --arg n "$name" '
		def norm:
			if . == "deployment" or . == "deployments" then "deployments"
			elif . == "replicaset" or . == "replicasets" then "replicasets"
			elif . == "pod" or . == "pods" then "pods"
			elif . == "secret" or . == "secrets" then "secrets"
			else . end;
		($r | norm) as $res
		| any((.[$ns] // [])[];
			(.resources | index($res)) != null
			and (.verbs | index($v)) != null
			and (if (.resourceNames | length) > 0 then ($n != "" and ((.resourceNames | index($n)) != null)) else true end))
	' "$FAKE_RBAC" >/dev/null
}

if [ "${1:-}" = "auth" ] && [ "${2:-}" = "can-i" ]; then
	verb="$3" target="$4" ns=""
	shift 4
	while [ "$#" -gt 0 ]; do
		case "$1" in
		-n) ns="$2"; shift 2 ;;
		*) shift ;;
		esac
	done
	res="${target%%/*}"
	rname=""
	[ "$target" != "$res" ] && rname="${target#*/}"
	if rbac_allows "$ns" "$verb" "$res" "$rname"; then
		printf 'yes\n'
		exit 0
	else
		printf 'no\n'
		exit 1
	fi
fi

ns=""
while [ "$#" -gt 0 ]; do
	case "$1" in
	-n) ns="$2"; shift 2 ;;
	*) break ;;
	esac
done
action="${1:-}"
shift || true

case "$action" in
get)
	kind="$1"; shift
	selector="" name=""
	while [ "$#" -gt 0 ]; do
		case "$1" in
		-l) selector="$2"; shift 2 ;;
		-o) shift 2 ;;
		*) name="$1"; shift ;;
		esac
	done
	case "$kind" in
	pods)
		rbac_allows "$ns" list pods "" || { printf 'Error from server (Forbidden)\n' >&2; exit 1; }
		sel_key="${selector%%=*}"
		sel_val="${selector#*=}"
		jq --arg ns "$ns" --arg k "$sel_key" --arg v "$sel_val" '
			{apiVersion:"v1",kind:"PodList",items:[
				.deployments | to_entries[]
				| select(.value.metadata.namespace == $ns and (.value.spec.selector.matchLabels[$k] // "") == $v)
				| .value as $d
				| {
					metadata:{name:($d.metadata.name + "-pod-1"),namespace:$ns,labels:$d.spec.template.metadata.labels},
					spec:$d.spec.template.spec,
					status:{
						phase:"Running",
						containerStatuses:($d.spec.template.spec.containers | map({
							name:.name,
							image:.image,
							imageID:("containerd://" + .image),
							ready:true,
							state:{running:{startedAt:"2026-12-01T00:00:00Z"}}
						}))
					}
				}
			]}
		' "$FAKE_STATE"
		;;
	deployment | secret)
		rbac_allows "$ns" get "$kind" "$name" || { printf 'Error from server (Forbidden)\n' >&2; exit 1; }
		bucket="${kind}s"
		key="$ns/$name"
		if jq -e --arg b "$bucket" --arg k "$key" '(.[$b] // {})[$k] != null' "$FAKE_STATE" >/dev/null; then
			jq --arg b "$bucket" --arg k "$key" '.[$b][$k]' "$FAKE_STATE"
		else
			printf 'Error from server (NotFound): %s "%s" not found\n' "$kind" "$name" >&2
			exit 1
		fi
		;;
	*)
		printf 'FAKE_KUBECTL unsupported get kind: %s\n' "$kind" >&2
		exit 1
		;;
	esac
	;;
patch)
	kind="$1" name="$2"; shift 2
	patch_file="" dry_run=no
	while [ "$#" -gt 0 ]; do
		case "$1" in
		--patch-file) patch_file="$2"; shift 2 ;;
		--dry-run=server) dry_run=yes; shift ;;
		*) shift ;;
		esac
	done
	[ "$(mode_of "$patch_file")" = "600" ] || { printf 'patch file mode not 600\n' >&2; exit 98; }
	rbac_allows "$ns" patch "$kind" "$name" || { printf 'Error from server (Forbidden)\n' >&2; exit 1; }
	bucket="${kind}s"
	key="$ns/$name"
	[ "$dry_run" = "yes" ] && exit 0
	printf 'patch %s %s/%s\n' "$kind" "$ns" "$name" >>"$FAKE_MUTATION_LOG"
	tmp="$FAKE_STATE.tmp"
	if [ "$kind" = "secret" ]; then
		jq --arg k "$key" --slurpfile p "$patch_file" '
			.secrets[$k].data = ((.secrets[$k].data // {}) + ($p[0].data // {}))
			| .secrets[$k].metadata.resourceVersion = (((.secrets[$k].metadata.resourceVersion // "1") | tonumber) + 1 | tostring)
		' "$FAKE_STATE" >"$tmp"
	else
		jq --arg k "$key" --slurpfile p "$patch_file" '
			def merge_env($base; $add):
				reduce ($add // [])[] as $e ($base // [];
					if any(.[]; .name == $e.name) then map(if .name == $e.name then $e else . end)
					else . + [$e] end);
			.deployments[$k] |= (
				.metadata.generation = ((.metadata.generation // 1) + 1)
				| .status.observedGeneration = .metadata.generation
				| .spec.template.metadata.annotations = ((.spec.template.metadata.annotations // {}) + ($p[0].spec.template.metadata.annotations // {}))
				| .spec.template.spec.containers |= (
					. as $cs
					| reduce ($p[0].spec.template.spec.containers // [])[] as $pc ($cs;
						map(if .name == $pc.name then
							.env = (if ($pc | has("env")) then merge_env(.env; $pc.env) else .env end)
						else . end)))
			)
		' "$FAKE_STATE" >"$tmp"
	fi
	mv "$tmp" "$FAKE_STATE"
	;;
rollout)
	sub="$1" target="$2"
	[ "$sub" = "status" ] || exit 1
	printf '%s successfully rolled out\n' "$target"
	;;
*)
	printf 'FAKE_KUBECTL unsupported action: %s\n' "$action" >&2
	exit 1
	;;
esac
FAKE_KUBECTL
chmod +x "$work/bin/kubectl"

cat >"$work/bin/fake-curl" <<'FAKE_CURL'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "${!#}" >>"$FAKE_CURL_LOG"
exit 0
FAKE_CURL
chmod +x "$work/bin/fake-curl"

parse_rbac_yaml() {
	awk '
		BEGIN { in_role=0; ns=""; in_rule=0; print "[" }
		/^---/ { in_role=0; in_rule=0; next }
		/^kind: Role$/ { in_role=1; next }
		/^kind: / { in_role=0; next }
		in_role && /^  namespace: / { ns=$2; next }
		in_role && /^  - apiGroups:/ { in_rule=1; res=""; rnames=""; verbs=""; next }
		in_role && in_rule && /^    resources: / { sub(/^    resources: /, ""); res=$0; next }
		in_role && in_rule && /^    resourceNames: / { sub(/^    resourceNames: /, ""); rnames=$0; next }
		in_role && in_rule && /^    verbs: / {
			sub(/^    verbs: /, ""); verbs=$0;
			if (rnames == "") rnames="[]";
			if (count > 0) printf ",";
			printf "{\"ns\":\"%s\",\"resources\":%s,\"resourceNames\":%s,\"verbs\":%s}\n", ns, res, rnames, verbs;
			count++;
			in_rule=0;
		}
		END { print "]" }
	' "$@" | jq 'reduce .[] as $r ({}; .[$r.ns] = ((.[$r.ns] // []) + [{resources:$r.resources,resourceNames:$r.resourceNames,verbs:$r.verbs}]))'
}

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

readonly CANARY_AUTH="k1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
readonly CANARY_VAULT="k1:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB"
readonly CANARY_S3_ID="CANARY-SYNC-S3-ACCESS-ID"
readonly CANARY_S3_SECRET="CANARY-SYNC-S3-SECRET-KEY"
readonly CANARY_SMTP="smtps://cloud:CANARY-SYNC-SMTP-PASS@smtp.example.com:465"
readonly CANARY_MAIL="LeptosKit Cloud <cloud@example.com>"
readonly CANARY_MAIL_V2="LeptosKit Cloud <noreply@leptoskit.dev>"

setup_case() {
	case_dir="$work/cases/$1"
	rm -rf "$case_dir"
	mkdir -p "$case_dir"
	jq '
		.secrets["leptoskit-cloud-control/control-secrets"].metadata.resourceVersion = "10"
		| .secrets["leptoskit-cloud-control/object-storage"].metadata.resourceVersion = "20"
	' "$fixture" >"$case_dir/state.json"
	parse_rbac_yaml "$rbac_main" >"$case_dir/rbac.json"
	: >"$case_dir/calls.log"
	: >"$case_dir/api.log"
	: >"$case_dir/mutations.log"
	: >"$case_dir/curl.log"
}

run_sync() {
	local out="$case_dir/stdout.log" err="$case_dir/stderr.log"
	set +e
	PATH="$work/bin:$PATH" \
		FAKE_STATE="$case_dir/state.json" \
		FAKE_RBAC="$case_dir/rbac.json" \
		FAKE_CALL_LOG="$case_dir/calls.log" \
		FAKE_API_LOG="$case_dir/api.log" \
		FAKE_MUTATION_LOG="$case_dir/mutations.log" \
		FAKE_CURL_LOG="$case_dir/curl.log" \
		CLOUD_RELEASE_CURL="$work/bin/fake-curl" \
		CLOUD_RELEASE_READYZ_ATTEMPTS=2 \
		CLOUD_RELEASE_READYZ_SLEEP_SECONDS=0 \
		OP_SERVICE_ACCOUNT_TOKEN="CANARY-OP-TOKEN" \
		LK_DEPLOY_KUBECONFIG="${TEST_KUBECONFIG:-$valid_mtls_kubeconfig}" \
		LK_DEPLOY_PREFLIGHT="${TEST_PREFLIGHT:-0}" \
		LK_DEPLOY_VERIFY_READYZ="${TEST_VERIFY_READYZ:-1}" \
		LK_RUNTIME_AUTH_KEYS="${TEST_AUTH:-$CANARY_AUTH}" \
		LK_RUNTIME_VAULT_KEYS="${TEST_VAULT:-$CANARY_VAULT}" \
		LK_RUNTIME_S3_ACCESS_KEY_ID="${TEST_S3_ID:-$CANARY_S3_ID}" \
		LK_RUNTIME_S3_SECRET_ACCESS_KEY="${TEST_S3_SECRET:-$CANARY_S3_SECRET}" \
		LK_RUNTIME_SMTP_URL="${TEST_SMTP:-$CANARY_SMTP}" \
		LK_RUNTIME_MAIL_FROM="${TEST_MAIL:-$CANARY_MAIL}" \
		"$sync_script" "$@" >"$out" 2>"$err"
	rc=$?
	set -e
	for canary in "$CANARY_AUTH" "$CANARY_VAULT" "$CANARY_S3_ID" "$CANARY_S3_SECRET" "$CANARY_SMTP" "$CANARY_MAIL" "$CANARY_MAIL_V2" "CANARY-OP-TOKEN"; do
		if grep -Fq -- "$canary" "$out" "$err" "$case_dir/calls.log" 2>/dev/null; then
			fail_case "canary secret leaked in $case_dir"
		fi
	done
}

# --- Test 1: Initial sync patches both Secrets, injects SMTP refs, stamps resourceVersions, rolls control, checks /readyz ---
setup_case "initial-and-incremental"
initial_image="$(jq -r '.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].image' "$case_dir/state.json")"
run_sync
expected_initial="$(printf '%s\n' \
	"patch secret leptoskit-cloud-control/control-secrets" \
	"patch secret leptoskit-cloud-control/object-storage" \
	"patch deployment leptoskit-cloud-control/control")"
if [ "$rc" -eq 0 ] &&
	[ "$(cat "$case_dir/mutations.log")" = "$expected_initial" ] &&
	jq -e --arg img "$initial_image" '
		(.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].image == $img)
		and (.deployments["leptoskit-cloud-control/control"].spec.template.metadata.annotations["leptoskit.dev/control-secret-rv"] == "11")
		and (.deployments["leptoskit-cloud-control/control"].spec.template.metadata.annotations["leptoskit.dev/hot-s3-secret-rv"] == "21")
		and (.secrets["leptoskit-cloud-control/control-secrets"].data["unrelated-oauth"] == "Yz0z")
		and (.secrets["leptoskit-cloud-control/control-app"].data.uri == "Zz03")
	' "$case_dir/state.json" >/dev/null &&
	grep -Fxq "https://console.example.com/readyz" "$case_dir/curl.log"; then
	pass_case "Initial sync patches Secrets, stamps opaque resourceVersions, leaves image untouched, and verifies /readyz"
else
	fail_case "Initial sync failed (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 2: Idempotent no-op sync when nothing changed in 1Password ---
: >"$case_dir/mutations.log"
: >"$case_dir/curl.log"
run_sync
if [ "$rc" -eq 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
	grep -Fq "already in sync (no rollout needed)" "$case_dir/stdout.log"; then
	pass_case "Unchanged 1Password values produce zero Secret patches and zero pod restarts"
else
	fail_case "Idempotent no-op failed (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 3: Updating ONLY mail-from patches ONLY control-secrets and rolls Deployment/control ---
: >"$case_dir/mutations.log"
: >"$case_dir/curl.log"
TEST_MAIL="$CANARY_MAIL_V2" run_sync
expected_mail_update="$(printf '%s\n' \
	"patch secret leptoskit-cloud-control/control-secrets" \
	"patch deployment leptoskit-cloud-control/control")"
expected_mail_b64="$(printf '%s' "$CANARY_MAIL_V2" | base64 | tr -d '\n')"
if [ "$rc" -eq 0 ] &&
	[ "$(cat "$case_dir/mutations.log")" = "$expected_mail_update" ] &&
	jq -e --arg b64 "$expected_mail_b64" --arg img "$initial_image" '
		(.secrets["leptoskit-cloud-control/control-secrets"].data["mail-from"] == $b64)
		and (.deployments["leptoskit-cloud-control/control"].spec.template.metadata.annotations["leptoskit.dev/control-secret-rv"] == "12")
		and (.deployments["leptoskit-cloud-control/control"].spec.template.metadata.annotations["leptoskit.dev/hot-s3-secret-rv"] == "21")
		and (.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].image == $img)
	' "$case_dir/state.json" >/dev/null &&
	! grep -Fq "noreply@leptoskit.dev" "$case_dir/stdout.log" "$case_dir/stderr.log" "$case_dir/calls.log"; then
	pass_case "Updating mail-from patches only control-secrets, bumps control-secret-rv, rolls control, and leaks nothing"
else
	fail_case "mail-from update failed (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 4: Dry-run performs server dry-runs with zero persisted mutations ---
setup_case "dry-run"
cp "$case_dir/state.json" "$case_dir/before.json"
TEST_PREFLIGHT=1 run_sync
if [ "$rc" -eq 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
	cmp -s "$case_dir/before.json" "$case_dir/state.json" &&
	grep -Fq -- "--dry-run=server" "$case_dir/calls.log"; then
	pass_case "LK_DEPLOY_PREFLIGHT=1 runs server dry-runs with zero persisted mutations"
else
	fail_case "Dry-run failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 5: Offline security & format guards reject bad inputs before any cluster API call ---
guards_ok=yes
for bad_case in cli-arg shared-keys short-key dup-key-id plain-smtp bad-mail-from bad-kubeconfig; do
	setup_case "guard-$bad_case"
	case "$bad_case" in
	cli-arg) run_sync "--unexpected" ;;
	shared-keys) TEST_VAULT="$CANARY_AUTH" run_sync ;;
	short-key) TEST_AUTH="k1:tooshort" run_sync ;;
	dup-key-id) TEST_AUTH="k1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA,k1:CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC" run_sync ;;
	plain-smtp) TEST_SMTP="smtp://user:pass@smtp.example.com:587" run_sync ;;
	bad-mail-from) TEST_MAIL="not-an-email" run_sync ;;
	bad-kubeconfig)
		bad_kc="$(jq -c '.clusters[0].cluster["insecure-skip-tls-verify"] = true' <<<"$valid_mtls_kubeconfig")"
		TEST_KUBECONFIG="$bad_kc" run_sync
		;;
	esac
	if [ "$rc" -eq 0 ] || [ -s "$case_dir/api.log" ]; then
		fail_case "Offline guard '$bad_case' was not refused before contacting cluster"
		guards_ok=no
	fi
done
[ "$guards_ok" = yes ] && pass_case "Offline guards reject CLI args, shared auth/vault keys, short/duplicate keys, non-TLS SMTP, bad mail-from, and bad kubeconfig"

# --- Test 6: Workflow static security invariants on sync-cloud-secrets.yml ---
wf_ok=yes
grep -Fq "group: cloud-production" "$sync_workflow" || { fail_case "sync workflow must share cloud-production concurrency group"; wf_ok=no; }
grep -Fq "cancel-in-progress: false" "$sync_workflow" || { fail_case "sync workflow must not cancel in-progress rollouts"; wf_ok=no; }
grep -Fq "environment: cloud-production" "$sync_workflow" || { fail_case "sync workflow must use cloud-production environment"; wf_ok=no; }
grep -Fq "if: github.ref == 'refs/heads/main'" "$sync_workflow" || { fail_case "sync workflow must stay main-only"; wf_ok=no; }
grep -Fq "vars.LEPTOSKIT_DEPLOY_RUNNER" "$sync_workflow" || { fail_case "sync workflow must respect LEPTOSKIT_DEPLOY_RUNNER"; wf_ok=no; }
grep -Fq "persist-credentials: false" "$sync_workflow" || { fail_case "sync workflow must disable checkout credential persistence"; wf_ok=no; }
grep -Fq "bash setup/scripts/with_cloud_release_secrets.sh bash setup/scripts/sync_cloud_secrets.sh" "$sync_workflow" || { fail_case "sync workflow must use with_cloud_release_secrets.sh"; wf_ok=no; }
[ "$(grep -c '^          OP_SERVICE_ACCOUNT_TOKEN:' "$sync_workflow")" = 1 ] || { fail_case "OP_SERVICE_ACCOUNT_TOKEN must be step-only and appear once"; wf_ok=no; }
! grep -qE '^ {0,8}OP_SERVICE_ACCOUNT_TOKEN:' "$sync_workflow" || { fail_case "OP_SERVICE_ACCOUNT_TOKEN appears below step scope"; wf_ok=no; }
secret_refs="$(grep -oE '\$\{\{ *secrets\.[A-Za-z0-9_]+ *\}\}' "$sync_workflow" | sort -u)"
[ "$secret_refs" = '${{ secrets.OP_SERVICE_ACCOUNT_TOKEN }}' ] || { fail_case "sync workflow references unexpected secrets: $secret_refs"; wf_ok=no; }
! grep -q "secrets: inherit" "$sync_workflow" || { fail_case "sync workflow must not inherit secrets"; wf_ok=no; }
# Verify concurrency group matches deploy-cloud-release.yml exactly.
deploy_group="$(awk '/^concurrency:/{c=1;next} c && /group:/{print $2; exit}' "$deploy_workflow")"
sync_group="$(awk '/^concurrency:/{c=1;next} c && /group:/{print $2; exit}' "$sync_workflow")"
[ "$deploy_group" = "$sync_group" ] || { fail_case "sync concurrency group ($sync_group) does not match deploy ($deploy_group)"; wf_ok=no; }
[ "$wf_ok" = yes ] && pass_case "sync-cloud-secrets.yml passes all security invariants (shared cloud-production lock, main-only, step-only token, zero secret inheritance)"

if [ "$failures" -ne 0 ]; then
	printf '\nFAILED: %d failure(s), %d passed\n' "$failures" "$passed" >&2
	exit 1
fi
printf '\nOK: %d runtime secret sync test(s) passed\n' "$passed"
