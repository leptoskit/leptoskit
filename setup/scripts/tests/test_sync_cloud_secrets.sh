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
	patch_file="" dry_run=no patch_type="strategic"
	while [ "$#" -gt 0 ]; do
		case "$1" in
		--patch-file) patch_file="$2"; shift 2 ;;
		--type=*) patch_type="${1#--type=}"; shift ;;
		--type) patch_type="$2"; shift 2 ;;
		--dry-run=server) dry_run=yes; shift ;;
		*) shift ;;
		esac
	done
	[ "$(mode_of "$patch_file")" = "600" ] || { printf 'patch file mode not 600\n' >&2; exit 98; }
	rbac_allows "$ns" patch "$kind" "$name" || { printf 'Error from server (Forbidden)\n' >&2; exit 1; }
	bucket="${kind}s"
	key="$ns/$name"
	[ "$dry_run" = "yes" ] && exit 0
	if [ "$kind" = "secret" ] && [ "${FAKE_FAIL_SECRET_PATCH:-}" = "$name" ]; then
		if [ "${FAKE_FAIL_SECRET_PATCH_AFTER_WRITE:-0}" = "1" ]; then
			printf 'patch %s %s/%s\n' "$kind" "$ns" "$name" >>"$FAKE_MUTATION_LOG"
			tmp="$FAKE_STATE.tmp"
			jq --arg k "$key" --slurpfile p "$patch_file" '
				.secrets[$k].data = ((.secrets[$k].data // {}) + ($p[0].data // {}))
				| .secrets[$k].metadata.resourceVersion = (((.secrets[$k].metadata.resourceVersion // "1") | tonumber) + 1 | tostring)
			' "$FAKE_STATE" >"$tmp"
			mv "$tmp" "$FAKE_STATE"
		fi
		printf 'Error from server (InternalError): simulated Secret patch failure for %s\n' "$name" >&2
		exit 1
	fi
	if [ "$kind" = "deployment" ] && [ "$patch_type" = "json" ]; then
		if [ "${FAKE_DENY_CLEAR_PATCH:-0}" = "1" ] && grep -Fq '"op":"remove"' "$patch_file"; then
			printf 'Error from server (Forbidden): deployments.apps "%s" is forbidden\n' "$name" >&2
			exit 1
		fi
		if [ -n "${FAKE_CONCURRENT_SET_FILE:-}" ] && [ -f "$FAKE_CONCURRENT_SET_FILE" ]; then
			rm -f -- "$FAKE_CONCURRENT_SET_FILE"
			tmp="$FAKE_STATE.tmp"
			jq --arg k "$key" --arg env "${FAKE_CONCURRENT_SET_ENV:-}" --arg at "${FAKE_CONCURRENT_SET_AT:-}" '
				.deployments[$k].metadata.annotations = ((.deployments[$k].metadata.annotations // {}) + {
					"leptoskit.dev/pending-secret-alert-env": $env,
					"leptoskit.dev/pending-secret-alert-at": $at
				})
				| .deployments[$k].metadata.resourceVersion = (((.deployments[$k].metadata.resourceVersion // "1") | tonumber) + 1 | tostring)
			' "$FAKE_STATE" >"$tmp"
			mv "$tmp" "$FAKE_STATE"
		fi
		python3 - "$FAKE_STATE" "$bucket" "$key" "$patch_file" <<'JSON_PATCH_PY'
import copy, json, sys

state_path, bucket, key, patch_path = sys.argv[1:5]
with open(state_path, "r", encoding="utf-8") as fh:
    state = json.load(fh)
with open(patch_path, "r", encoding="utf-8") as fh:
    ops = json.load(fh)

doc = copy.deepcopy(state[bucket][key])

def unescape(seg: str) -> str:
    return seg.replace("~1", "/").replace("~0", "~")

def resolve_parent(obj, path: str):
    if not path.startswith("/"):
        raise ValueError(f"invalid path: {path}")
    parts = [unescape(p) for p in path[1:].split("/")]
    cur = obj
    for seg in parts[:-1]:
        if not isinstance(cur, dict) or seg not in cur:
            return None, None
        cur = cur[seg]
    return cur, parts[-1]

for op in ops:
    kind = op["op"]
    path = op["path"]
    parent, leaf = resolve_parent(doc, path)
    if parent is None or not isinstance(parent, dict):
        print(f'Error from server (Invalid): the server rejected our request due to an error in our request (missing path {path})', file=sys.stderr)
        sys.exit(1)
    if kind == "test":
        if leaf not in parent or parent[leaf] != op["value"]:
            if path == "/metadata/resourceVersion":
                print('Error from server (Conflict): Operation cannot be fulfilled on deployments.apps "control": the object has been modified (409)', file=sys.stderr)
            else:
                print(f'Error from server (Invalid): the server rejected our request due to an error in our request (test operation failed at {path}, 422)', file=sys.stderr)
            sys.exit(1)
    elif kind == "add":
        parent[leaf] = op["value"]
    elif kind == "replace":
        if leaf not in parent:
            print(f'Error from server (Invalid): missing path {path} for replace (422)', file=sys.stderr)
            sys.exit(1)
        parent[leaf] = op["value"]
    elif kind == "remove":
        if leaf not in parent:
            print(f'Error from server (Invalid): missing path {path} for remove (422)', file=sys.stderr)
            sys.exit(1)
        del parent[leaf]
    else:
        print(f'Error from server (Invalid): unsupported json patch op {kind}', file=sys.stderr)
        sys.exit(1)

meta = doc.setdefault("metadata", {})
meta["resourceVersion"] = str(int(meta.get("resourceVersion", "1")) + 1)
state[bucket][key] = doc
with open(state_path + ".tmp", "w", encoding="utf-8") as fh:
    json.dump(state, fh)
JSON_PATCH_PY
		mv "$FAKE_STATE.tmp" "$FAKE_STATE"
		printf 'patch %s %s/%s\n' "$kind" "$ns" "$name" >>"$FAKE_MUTATION_LOG"
		exit 0
	fi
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
			def merge_annotations($base; $add):
				(($base // {}) + ($add // {})) | with_entries(select(.value != null));
			.deployments[$k] |= (
				(if ($p[0] | has("spec")) then
					.metadata.generation = ((.metadata.generation // 1) + 1)
					| .status.observedGeneration = .metadata.generation
				else . end)
				| .metadata.resourceVersion = (((.metadata.resourceVersion // "1") | tonumber) + 1 | tostring)
				| .metadata.annotations = merge_annotations(.metadata.annotations; $p[0].metadata.annotations)
				| .spec.template.metadata.annotations = merge_annotations(.spec.template.metadata.annotations; $p[0].spec.template.metadata.annotations)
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

cat >"$work/bin/fake-notifier" <<'FAKE_NOTIFIER'
#!/usr/bin/env bash
set -euo pipefail
mode_of() { stat -c '%a' "$1" 2>/dev/null || stat -f '%Lp' "$1"; }
auth_file="$1"
second_arg="$2"
[ "$(mode_of "$auth_file")" = "600" ] || { printf 'auth file mode not 600\n' >&2; exit 97; }
jq -e '(.smtp_url | type == "string" and length > 0) and (.mail_from | type == "string" and length > 0)' "$auth_file" >/dev/null
if [ "$second_arg" = "--verify-connectivity" ]; then
	printf 'PASS verified TLS SMTP connectivity and auth (scheme=smtps, port=465; zero email sent)\n'
	exit 0
fi
[ "$(mode_of "$second_arg")" = "600" ] || { printf 'event file mode not 600\n' >&2; exit 97; }
cat "$second_arg" >>"$FAKE_NOTIFY_LOG"
printf '\n' >>"$FAKE_NOTIFY_LOG"
if [ -n "${FAKE_NOTIFY_MUTATE_MARKER_ENV:-}" ]; then
	tmp="$FAKE_STATE.tmp"
	jq --arg env "$FAKE_NOTIFY_MUTATE_MARKER_ENV" --arg at "${FAKE_NOTIFY_MUTATE_MARKER_AT:-2026-12-04T23:59:59Z}" '
		.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] = $env
		| .deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-at"] = $at
		| .deployments["leptoskit-cloud-control/control"].metadata.resourceVersion = (((.deployments["leptoskit-cloud-control/control"].metadata.resourceVersion // "1") | tonumber) + 1 | tostring)
	' "$FAKE_STATE" >"$tmp"
	mv "$tmp" "$FAKE_STATE"
fi
printf 'PASS delivered runtime secret change alert via TLS SMTP\n'
FAKE_NOTIFIER
chmod +x "$work/bin/fake-notifier"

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
		.deployments["leptoskit-cloud-control/control"].metadata.resourceVersion = "1"
		| .secrets["leptoskit-cloud-control/control-secrets"].metadata.resourceVersion = "10"
		| .secrets["leptoskit-cloud-control/object-storage"].metadata.resourceVersion = "20"
	' "$fixture" >"$case_dir/state.json"
	parse_rbac_yaml "$rbac_main" >"$case_dir/rbac.json"
	: >"$case_dir/calls.log"
	: >"$case_dir/api.log"
	: >"$case_dir/mutations.log"
	: >"$case_dir/curl.log"
	: >"$case_dir/notify.log"
	: >"$case_dir/summary.md"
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
		FAKE_NOTIFY_LOG="$case_dir/notify.log" \
		FAKE_FAIL_SECRET_PATCH="${TEST_FAIL_SECRET_PATCH:-}" \
		FAKE_FAIL_SECRET_PATCH_AFTER_WRITE="${TEST_FAIL_SECRET_PATCH_AFTER_WRITE:-0}" \
		FAKE_CONCURRENT_SET_FILE="${TEST_CONCURRENT_SET_FILE:-}" \
		FAKE_CONCURRENT_SET_ENV="${TEST_CONCURRENT_SET_ENV:-}" \
		FAKE_CONCURRENT_SET_AT="${TEST_CONCURRENT_SET_AT:-}" \
		FAKE_DENY_CLEAR_PATCH="${TEST_DENY_CLEAR_PATCH:-0}" \
		FAKE_NOTIFY_MUTATE_MARKER_ENV="${TEST_NOTIFY_MUTATE_MARKER_ENV:-}" \
		FAKE_NOTIFY_MUTATE_MARKER_AT="${TEST_NOTIFY_MUTATE_MARKER_AT:-}" \
		CLOUD_RELEASE_CURL="$work/bin/fake-curl" \
		CLOUD_RELEASE_NOTIFIER="${TEST_NOTIFIER:-$work/bin/fake-notifier}" \
		CLOUD_RELEASE_READYZ_ATTEMPTS=2 \
		CLOUD_RELEASE_READYZ_SLEEP_SECONDS=0 \
		GITHUB_STEP_SUMMARY="$case_dir/summary.md" \
		OP_SERVICE_ACCOUNT_TOKEN="CANARY-OP-TOKEN" \
		LK_DEPLOY_KUBECONFIG="${TEST_KUBECONFIG:-$valid_mtls_kubeconfig}" \
		LK_DEPLOY_PREFLIGHT="${TEST_PREFLIGHT:-0}" \
		LK_DEPLOY_VERIFY_READYZ="${TEST_VERIFY_READYZ:-1}" \
		LK_DEPLOY_VERIFY_SMTP="${TEST_VERIFY_SMTP:-0}" \
		LK_DEPLOY_NOTIFY_ON_CHANGE="${TEST_NOTIFY_ON_CHANGE:-1}" \
		LK_DEPLOY_ALERT_EMAIL="${TEST_ALERT_EMAIL:-ops@example.com}" \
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
		if grep -Fq -- "$canary" "$out" "$err" "$case_dir/calls.log" "$case_dir/notify.log" "$case_dir/summary.md" 2>/dev/null; then
			fail_case "canary secret leaked in $case_dir"
		fi
	done
}

# --- Test 1: Initial sync patches both Secrets, injects SMTP refs, stamps resourceVersions & audit annotations, notifies, clears pending alert, checks /readyz ---
setup_case "initial-and-incremental"
initial_image="$(jq -r '.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].image' "$case_dir/state.json")"
gen_before_1="$(jq -r '.deployments["leptoskit-cloud-control/control"].metadata.generation' "$case_dir/state.json")"
run_sync
gen_after_1="$(jq -r '.deployments["leptoskit-cloud-control/control"].metadata.generation' "$case_dir/state.json")"
expected_initial="$(printf '%s\n' \
	"patch deployment leptoskit-cloud-control/control" \
	"patch secret leptoskit-cloud-control/control-secrets" \
	"patch secret leptoskit-cloud-control/object-storage" \
	"patch deployment leptoskit-cloud-control/control" \
	"patch deployment leptoskit-cloud-control/control")"
if [ "$rc" -eq 0 ] &&
	[ "$(cat "$case_dir/mutations.log")" = "$expected_initial" ] &&
	[ "$gen_after_1" -eq $((gen_before_1 + 1)) ] &&
	jq -e --arg img "$initial_image" '
		(.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].image == $img)
		and (.deployments["leptoskit-cloud-control/control"].spec.template.metadata.annotations["leptoskit.dev/control-secret-rv"] == "11")
		and (.deployments["leptoskit-cloud-control/control"].spec.template.metadata.annotations["leptoskit.dev/hot-s3-secret-rv"] == "21")
		and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/last-secret-changed-env"] == "LEPTOSKIT_CLOUD_AUTH_KEYS,LEPTOSKIT_CLOUD_VAULT_KEYS,LEPTOSKIT_CLOUD_SMTP_URL,LEPTOSKIT_CLOUD_MAIL_FROM,LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID,LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY")
		and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/last-secret-sync-at"] // "") | length > 0)
		and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)
		and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-at")) | not)
		and (.secrets["leptoskit-cloud-control/control-secrets"].data["unrelated-oauth"] == "Yz0z")
		and (.secrets["leptoskit-cloud-control/control-app"].data.uri == "Zz03")
	' "$case_dir/state.json" >/dev/null &&
	jq -e '
		(.recipient == "ops@example.com")
		and (.source == "sync-cloud-secrets")
		and (.changed_env_vars == [
			"LEPTOSKIT_CLOUD_AUTH_KEYS",
			"LEPTOSKIT_CLOUD_VAULT_KEYS",
			"LEPTOSKIT_CLOUD_SMTP_URL",
			"LEPTOSKIT_CLOUD_MAIL_FROM",
			"LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID",
			"LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY"
		])
	' "$case_dir/notify.log" >/dev/null &&
	grep -Fq "LEPTOSKIT_CLOUD_MAIL_FROM" "$case_dir/summary.md" &&
	grep -Fxq "https://console.example.com/readyz" "$case_dir/curl.log"; then
	pass_case "Initial sync patches Secrets, stamps opaque resourceVersions + audit annotations, sends change alert, clears pending metadata, leaves image untouched, and verifies /readyz"
else
	fail_case "Initial sync failed (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 2: Idempotent no-op sync when nothing changed in 1Password ---
: >"$case_dir/mutations.log"
: >"$case_dir/curl.log"
: >"$case_dir/notify.log"
run_sync
if [ "$rc" -eq 0 ] && [ ! -s "$case_dir/mutations.log" ] && [ ! -s "$case_dir/notify.log" ] &&
	grep -Fq "already in sync (no rollout needed)" "$case_dir/stdout.log"; then
	pass_case "Unchanged 1Password values produce zero Secret patches, zero pod restarts, and zero alert emails"
else
	fail_case "Idempotent no-op failed (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 3: Updating ONLY mail-from patches ONLY control-secrets, rolls control, alerts ONLY LEPTOSKIT_CLOUD_MAIL_FROM, and clears pending alert metadata ---
: >"$case_dir/mutations.log"
: >"$case_dir/curl.log"
: >"$case_dir/notify.log"
: >"$case_dir/summary.md"
gen_before_3="$(jq -r '.deployments["leptoskit-cloud-control/control"].metadata.generation' "$case_dir/state.json")"
TEST_MAIL="$CANARY_MAIL_V2" run_sync
gen_after_3="$(jq -r '.deployments["leptoskit-cloud-control/control"].metadata.generation' "$case_dir/state.json")"
expected_mail_update="$(printf '%s\n' \
	"patch deployment leptoskit-cloud-control/control" \
	"patch secret leptoskit-cloud-control/control-secrets" \
	"patch deployment leptoskit-cloud-control/control" \
	"patch deployment leptoskit-cloud-control/control")"
expected_mail_b64="$(printf '%s' "$CANARY_MAIL_V2" | base64 | tr -d '\n')"
if [ "$rc" -eq 0 ] &&
	[ "$(cat "$case_dir/mutations.log")" = "$expected_mail_update" ] &&
	[ "$gen_after_3" -eq $((gen_before_3 + 1)) ] &&
	jq -e --arg b64 "$expected_mail_b64" --arg img "$initial_image" '
		(.secrets["leptoskit-cloud-control/control-secrets"].data["mail-from"] == $b64)
		and (.deployments["leptoskit-cloud-control/control"].spec.template.metadata.annotations["leptoskit.dev/control-secret-rv"] == "12")
		and (.deployments["leptoskit-cloud-control/control"].spec.template.metadata.annotations["leptoskit.dev/hot-s3-secret-rv"] == "21")
		and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/last-secret-changed-env"] == "LEPTOSKIT_CLOUD_MAIL_FROM")
		and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)
		and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-at")) | not)
		and (.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].image == $img)
	' "$case_dir/state.json" >/dev/null &&
	jq -e '.changed_env_vars == ["LEPTOSKIT_CLOUD_MAIL_FROM"]' "$case_dir/notify.log" >/dev/null &&
	grep -Fq '`LEPTOSKIT_CLOUD_MAIL_FROM`' "$case_dir/summary.md" &&
	! grep -Fq "noreply@leptoskit.dev" "$case_dir/stdout.log" "$case_dir/stderr.log" "$case_dir/calls.log" "$case_dir/notify.log" "$case_dir/summary.md"; then
	pass_case "Updating mail-from patches only control-secrets, bumps control-secret-rv, alerts only LEPTOSKIT_CLOUD_MAIL_FROM, clears pending metadata, and leaks nothing"
else
	fail_case "mail-from update failed (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 3b: Failed notify (ConnectionRefusedError) after Secret + Deployment patch is delivered on no-drift retry (needs_rollout=no) without pod restarts ---
cat >"$work/bin/failing-notifier" <<'FAILING_NOTIFIER'
#!/usr/bin/env bash
set -euo pipefail
printf 'notify_cloud_secret_change: failed to deliver alert email (scheme=smtps, port=465, error=ConnectionRefusedError)\n' >&2
exit 1
FAILING_NOTIFIER
chmod +x "$work/bin/failing-notifier"

: >"$case_dir/mutations.log"
: >"$case_dir/curl.log"
: >"$case_dir/notify.log"
: >"$case_dir/summary.md"
TEST_MAIL="LeptosKit Cloud <retry-sync@example.com>" TEST_NOTIFIER="$work/bin/failing-notifier" run_sync
gen_after_fail_3b="$(jq -r '.deployments["leptoskit-cloud-control/control"].metadata.generation' "$case_dir/state.json")"
if [ "$rc" -ne 0 ] &&
	grep -Fq "ConnectionRefusedError" "$case_dir/stderr.log" &&
	grep -Fq "FAIL [notify] could not deliver private runtime secret change alert" "$case_dir/stderr.log" &&
	jq -e '
		(.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] == "LEPTOSKIT_CLOUD_MAIL_FROM")
		and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-at"] // "") | length > 0)
	' "$case_dir/state.json" >/dev/null; then
	# Immediate no-drift retry (needs_rollout=no): MUST deliver pending alert and clear pending metadata with zero pod restarts!
	: >"$case_dir/mutations.log"
	: >"$case_dir/curl.log"
	: >"$case_dir/notify.log"
	: >"$case_dir/summary.md"
	TEST_MAIL="LeptosKit Cloud <retry-sync@example.com>" run_sync
	gen_after_retry_3b="$(jq -r '.deployments["leptoskit-cloud-control/control"].metadata.generation' "$case_dir/state.json")"
	if [ "$rc" -eq 0 ] &&
		[ "$gen_after_retry_3b" -eq "$gen_after_fail_3b" ] &&
		[ "$(cat "$case_dir/mutations.log")" = "patch deployment leptoskit-cloud-control/control" ] &&
		[ ! -s "$case_dir/curl.log" ] &&
		jq -e '(.source == "sync-cloud-secrets") and (.changed_env_vars == ["LEPTOSKIT_CLOUD_MAIL_FROM"])' "$case_dir/notify.log" >/dev/null &&
		jq -e '
			((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)
			and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-at")) | not)
		' "$case_dir/state.json" >/dev/null; then
		# Subsequent no-drift run MUST perform zero mutations and send zero alerts.
		: >"$case_dir/mutations.log"
		: >"$case_dir/notify.log"
		TEST_MAIL="LeptosKit Cloud <retry-sync@example.com>" run_sync
		if [ "$rc" -eq 0 ] && [ ! -s "$case_dir/mutations.log" ] && [ ! -s "$case_dir/notify.log" ]; then
			pass_case "Failed sync notify preserves pending alert across no-drift retry (needs_rollout=no), clears metadata without pod restarts, and subsequent run sends zero alerts"
		else
			fail_case "Post-retry no-drift sync produced unexpected mutations or alerts (rc=$rc): $(cat "$case_dir/mutations.log")"
		fi
	else
		fail_case "No-drift sync retry failed to deliver/clear pending alert (rc=$rc, gen=$gen_after_fail_3b->$gen_after_retry_3b): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
	fi
else
	fail_case "Failed sync notify did not persist pending alert annotation (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 3c: Tampered pending alert annotation is sanitized against the 6-var allowlist on no-drift sync ---
jq '.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] = "LEPTOSKIT_CLOUD_VAULT_KEYS,NOT_ALLOWED_VAR,bad\nBcc:evil@example.com"' \
	"$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
: >"$case_dir/mutations.log"
: >"$case_dir/notify.log"
TEST_MAIL="LeptosKit Cloud <retry-sync@example.com>" run_sync
if [ "$rc" -eq 0 ] &&
	jq -e '.changed_env_vars == ["LEPTOSKIT_CLOUD_VAULT_KEYS"]' "$case_dir/notify.log" >/dev/null &&
	! grep -Fq "NOT_ALLOWED_VAR" "$case_dir/notify.log" "$case_dir/stdout.log" "$case_dir/stderr.log" &&
	! grep -Fq "Bcc:" "$case_dir/notify.log" "$case_dir/stdout.log" "$case_dir/stderr.log" &&
	jq -e '((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)' "$case_dir/state.json" >/dev/null; then
	pass_case "Tampered pending alert annotation is strictly allowlist-sanitized on no-drift sync"
else
	fail_case "Tampered pending alert sanitization on sync failed (rc=$rc): $(cat "$case_dir/notify.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 3d: Pre-marker intent written BEFORE Secret patch; clean Secret failure rolls back only this run's marker, crash/post-write failure preserves marker for retry ---
# Subcase 1: Clean failure before Secret mutation (with no prior marker) -> intent marker written before Secret patch is cleanly rolled back.
: >"$case_dir/mutations.log"
: >"$case_dir/notify.log"
TEST_MAIL="LeptosKit Cloud <rollback-sync@example.com>" TEST_FAIL_SECRET_PATCH="control-secrets" run_sync
if [ "$rc" -ne 0 ] &&
	grep -Fq "reverted unused pending alert intent metadata from this run" "$case_dir/stdout.log" &&
	jq -e '((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not) and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-at")) | not)' "$case_dir/state.json" >/dev/null; then
	# Subcase 2: Clean failure when a PRIOR pending marker already existed -> restores ONLY the prior marker instead of wiping it.
	jq '.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] = "LEPTOSKIT_CLOUD_AUTH_KEYS"
		| .deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-at"] = "2026-12-03T10:00:00Z"' \
		"$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
	: >"$case_dir/mutations.log"
	: >"$case_dir/notify.log"
	TEST_MAIL="LeptosKit Cloud <rollback-sync@example.com>" TEST_FAIL_SECRET_PATCH="control-secrets" run_sync
	if [ "$rc" -ne 0 ] &&
		jq -e '
			(.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] == "LEPTOSKIT_CLOUD_AUTH_KEYS")
			and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-at"] == "2026-12-03T10:00:00Z")
		' "$case_dir/state.json" >/dev/null; then
		# Clear the synthetic prior marker before subcase 3.
		jq 'del(.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"], .deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-at"])' \
			"$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
		# Subcase 3: Crash/failure AT Secret patch after Secret already mutated -> intent marker survives, and no-drift retry delivers the pending alert!
		: >"$case_dir/mutations.log"
		: >"$case_dir/notify.log"
		TEST_MAIL="LeptosKit Cloud <crash-window@example.com>" TEST_FAIL_SECRET_PATCH="control-secrets" TEST_FAIL_SECRET_PATCH_AFTER_WRITE=1 run_sync
		if [ "$rc" -ne 0 ] &&
			[ "$(head -n 1 "$case_dir/mutations.log")" = "patch deployment leptoskit-cloud-control/control" ] &&
			jq -e '.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] == "LEPTOSKIT_CLOUD_MAIL_FROM"' "$case_dir/state.json" >/dev/null; then
			# Retry with identical 1Password values (Secret already has the new mail-from, so zero Secret drift remains):
			: >"$case_dir/mutations.log"
			: >"$case_dir/notify.log"
			TEST_MAIL="LeptosKit Cloud <crash-window@example.com>" run_sync
			if [ "$rc" -eq 0 ] &&
				! grep -Fq "patch secret" "$case_dir/mutations.log" &&
				jq -e '(.source == "sync-cloud-secrets") and (.changed_env_vars == ["LEPTOSKIT_CLOUD_MAIL_FROM"])' "$case_dir/notify.log" >/dev/null &&
				jq -e '((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)' "$case_dir/state.json" >/dev/null; then
				pass_case "Pre-marker intent persists before Secret mutation: clean failure rolls back only this run's marker (restoring prior marker), and post-write crash retry delivers the pending alert"
			else
				fail_case "Post-crash retry did not deliver/clear pending alert (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/notify.log") $(cat "$case_dir/stderr.log")"
			fi
		else
			fail_case "Crash-at-Secret-patch did not preserve pre-marker intent (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
		fi
	else
		fail_case "Clean Secret patch failure did not restore pre-existing prior marker (rc=$rc): $(jq -c '.deployments["leptoskit-cloud-control/control"].metadata.annotations' "$case_dir/state.json")"
	fi
else
	fail_case "Clean Secret patch failure did not roll back unused intent marker (rc=$rc): $(cat "$case_dir/stdout.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 3e: Guarded clear preserves concurrently written newer marker (409/422) and fails loudly on RBAC 403 ---
: >"$case_dir/mutations.log"
: >"$case_dir/notify.log"
TEST_MAIL="LeptosKit Cloud <concurrent-clear@example.com>" \
	TEST_NOTIFY_MUTATE_MARKER_ENV="LEPTOSKIT_CLOUD_VAULT_KEYS" \
	TEST_NOTIFY_MUTATE_MARKER_AT="2026-12-04T23:59:59Z" \
	run_sync
if [ "$rc" -eq 0 ] &&
	grep -Fq "leaving newer marker for a later run to deliver" "$case_dir/stdout.log" &&
	jq -e '
		(.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] == "LEPTOSKIT_CLOUD_VAULT_KEYS")
		and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-at"] == "2026-12-04T23:59:59Z")
	' "$case_dir/state.json" >/dev/null; then
	# RBAC 403 on clear MUST fail loudly and keep the marker intact.
	: >"$case_dir/mutations.log"
	: >"$case_dir/notify.log"
	TEST_MAIL="LeptosKit Cloud <concurrent-clear@example.com>" TEST_DENY_CLEAR_PATCH=1 run_sync
	if [ "$rc" -ne 0 ] &&
		grep -Fq "Forbidden" "$case_dir/stderr.log" &&
		grep -Fq "FAIL [notify] delivered runtime secret change alert, but could not clear pending alert metadata" "$case_dir/stderr.log" &&
		jq -e '.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] == "LEPTOSKIT_CLOUD_VAULT_KEYS"' "$case_dir/state.json" >/dev/null; then
		# Normal retry now delivers LEPTOSKIT_CLOUD_VAULT_KEYS and clears it cleanly!
		: >"$case_dir/mutations.log"
		: >"$case_dir/notify.log"
		TEST_MAIL="LeptosKit Cloud <concurrent-clear@example.com>" run_sync
		if [ "$rc" -eq 0 ] &&
			jq -e '.changed_env_vars == ["LEPTOSKIT_CLOUD_VAULT_KEYS"]' "$case_dir/notify.log" >/dev/null &&
			jq -e '((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)' "$case_dir/state.json" >/dev/null; then
			pass_case "Guarded clear preserves concurrently updated newer marker (422), fails loudly on RBAC 403, and later retry delivers and clears the newer marker"
		else
			fail_case "Later retry did not deliver/clear surviving newer marker (rc=$rc): $(cat "$case_dir/notify.log") $(cat "$case_dir/stderr.log")"
		fi
	else
		fail_case "RBAC 403 clear failure did not fail loudly (rc=$rc): $(cat "$case_dir/stderr.log")"
	fi
else
	fail_case "Guarded clear erased or failed on concurrent newer marker (rc=$rc): $(cat "$case_dir/stdout.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 3f: Concurrent set conflict (409) re-reads, unions concurrent marker with this run's change, and retries without dropping either ---
: >"$case_dir/mutations.log"
: >"$case_dir/notify.log"
: >"$case_dir/concurrent-set.once"
TEST_MAIL="LeptosKit Cloud <concurrent-set@example.com>" \
	TEST_CONCURRENT_SET_FILE="$case_dir/concurrent-set.once" \
	TEST_CONCURRENT_SET_ENV="LEPTOSKIT_CLOUD_AUTH_KEYS" \
	TEST_CONCURRENT_SET_AT="2026-12-04T12:00:00Z" \
	run_sync
if [ "$rc" -eq 0 ] &&
	grep -Fq "changed concurrently while persisting; re-reading and retrying" "$case_dir/stdout.log" &&
	jq -e '.changed_env_vars == ["LEPTOSKIT_CLOUD_AUTH_KEYS", "LEPTOSKIT_CLOUD_MAIL_FROM"]' "$case_dir/notify.log" >/dev/null &&
	jq -e '((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)' "$case_dir/state.json" >/dev/null; then
	pass_case "Concurrent set conflict (409) re-reads, unions concurrent marker with this run's changed vars, delivers unioned alert, and clears cleanly"
else
	fail_case "Concurrent set retry failed (rc=$rc): $(cat "$case_dir/stdout.log") $(cat "$case_dir/notify.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 4: Dry-run performs server dry-runs with zero persisted mutations and zero alert emails ---
setup_case "dry-run"
cp "$case_dir/state.json" "$case_dir/before.json"
TEST_PREFLIGHT=1 run_sync
if [ "$rc" -eq 0 ] && [ ! -s "$case_dir/mutations.log" ] && [ ! -s "$case_dir/notify.log" ] &&
	cmp -s "$case_dir/before.json" "$case_dir/state.json" &&
	grep -Fq -- "--dry-run=server" "$case_dir/calls.log"; then
	pass_case "LK_DEPLOY_PREFLIGHT=1 runs server dry-runs with zero persisted mutations and zero alert emails"
else
	fail_case "Dry-run failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 5: Offline security & format guards reject bad inputs before any cluster API call ---
guards_ok=yes
for bad_case in cli-arg shared-keys short-key dup-key-id plain-smtp bad-mail-from bad-alert-email bad-kubeconfig; do
	setup_case "guard-$bad_case"
	case "$bad_case" in
	cli-arg) run_sync "--unexpected" ;;
	shared-keys) TEST_VAULT="$CANARY_AUTH" run_sync ;;
	short-key) TEST_AUTH="k1:tooshort" run_sync ;;
	dup-key-id) TEST_AUTH="k1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA,k1:CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC" run_sync ;;
	plain-smtp) TEST_SMTP="smtp://user:pass@smtp.example.com:587" run_sync ;;
	bad-mail-from) TEST_MAIL="not-an-email" run_sync ;;
	bad-alert-email) TEST_ALERT_EMAIL="not-an-email" run_sync ;;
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
[ "$guards_ok" = yes ] && pass_case "Offline guards reject CLI args, shared auth/vault keys, short/duplicate keys, non-TLS SMTP, bad mail-from, bad alert email, and bad kubeconfig"

# --- Test 5b: Direct offline tests for setup/scripts/notify_cloud_secret_change.py ---
notifier_script="$root/setup/scripts/notify_cloud_secret_change.py"
notify_case="$work/cases/notifier-unit"
mkdir -p "$notify_case"
jq -nc --arg u "$CANARY_SMTP" --arg f "$CANARY_MAIL" '{smtp_url:$u,mail_from:$f}' >"$notify_case/auth.json"
chmod 600 "$notify_case/auth.json"
jq -nc '{recipient:"ops@example.com",source:"sync-cloud-secrets",control_origin:"https://console.example.com",trigger:"schedule",actor:"bot",run_url:"https://github.com/leptoskit/leptoskit/actions/runs/1",timestamp:"2026-12-02T00:00:00Z",control_secret_rv:"12",hot_s3_secret_rv:"21",changed_env_vars:["LEPTOSKIT_CLOUD_MAIL_FROM"]}' >"$notify_case/event.json"
chmod 600 "$notify_case/event.json"

notifier_ok=yes
if rendered="$("$notifier_script" "$notify_case/auth.json" "$notify_case/event.json" --render-only 2>"$notify_case/render.err")"; then
	grep -Fq "LEPTOSKIT_CLOUD_MAIL_FROM" <<<"$rendered" || notifier_ok=no
	! grep -Fq "$CANARY_SMTP" <<<"$rendered" || notifier_ok=no
	! grep -Fq "CANARY-SYNC-SMTP-PASS" <<<"$rendered" || notifier_ok=no
else
	notifier_ok=no
fi
# STARTTLS with tls=required is also accepted.
jq -nc --arg f "$CANARY_MAIL" '{smtp_url:"smtp://user:pass@smtp.example.com:587?tls=required",mail_from:$f}' >"$notify_case/auth-starttls.json"
chmod 600 "$notify_case/auth-starttls.json"
"$notifier_script" "$notify_case/auth-starttls.json" "$notify_case/event.json" --render-only >/dev/null 2>&1 || notifier_ok=no
# Must reject non-0600 auth file.
cp "$notify_case/auth.json" "$notify_case/auth-wide.json"
chmod 644 "$notify_case/auth-wide.json"
! "$notifier_script" "$notify_case/auth-wide.json" "$notify_case/event.json" --render-only >/dev/null 2>&1 || notifier_ok=no
# Must reject plaintext smtp:// without tls=required.
jq -nc --arg f "$CANARY_MAIL" '{smtp_url:"smtp://user:pass@smtp.example.com:587",mail_from:$f}' >"$notify_case/auth-plain.json"
chmod 600 "$notify_case/auth-plain.json"
! "$notifier_script" "$notify_case/auth-plain.json" "$notify_case/event.json" --render-only >/dev/null 2>&1 || notifier_ok=no
# Must reject unknown env var names outside the fixed allowlist.
jq -nc '{recipient:"ops@example.com",source:"sync-cloud-secrets",changed_env_vars:["LEPTOSKIT_CLOUD_NOT_ALLOWED"]}' >"$notify_case/event-bad-var.json"
! "$notifier_script" "$notify_case/auth.json" "$notify_case/event-bad-var.json" --render-only >/dev/null 2>&1 || notifier_ok=no
# Must reject multiline / header-injection recipient.
jq -nc '{recipient:"ops@example.com\nBcc:evil@example.com",source:"sync-cloud-secrets",changed_env_vars:["LEPTOSKIT_CLOUD_MAIL_FROM"]}' >"$notify_case/event-bad-rcpt.json"
! "$notifier_script" "$notify_case/auth.json" "$notify_case/event-bad-rcpt.json" --render-only >/dev/null 2>&1 || notifier_ok=no
if [ "$notifier_ok" = yes ]; then
	pass_case "notify_cloud_secret_change.py renders strict-TLS alerts without leaking credentials and rejects bad modes, plaintext SMTP, unknown vars, and header injection"
else
	fail_case "notify_cloud_secret_change.py unit check failed: $(cat "$notify_case/render.err" 2>/dev/null || true)"
fi

# --- Test 5c: Real local Python TLS (SMTP_SSL & STARTTLS) mock SMTP server tests for --verify-connectivity + sync preflight ---
smtp_case="$work/cases/notifier-live-tls-mock"
mkdir -p "$smtp_case"
cat >"$smtp_case/ca.cnf" <<'EOF'
[req]
distinguished_name = dn
x509_extensions = v3_ca
prompt = no
[dn]
CN = smtp-test-ca
[v3_ca]
basicConstraints = critical,CA:TRUE
keyUsage = critical,keyCertSign,cRLSign
subjectKeyIdentifier = hash
EOF
cat >"$smtp_case/ext.cnf" <<'EOF'
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature,keyEncipherment
extendedKeyUsage=serverAuth
subjectKeyIdentifier=hash
authorityKeyIdentifier=keyid,issuer
subjectAltName=DNS:localhost,IP:127.0.0.1
EOF
openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
	-config "$smtp_case/ca.cnf" \
	-keyout "$smtp_case/smtp-ca.key" -out "$smtp_case/smtp-ca.crt" >/dev/null 2>&1
openssl req -newkey rsa:2048 -nodes \
	-subj "/CN=localhost" \
	-keyout "$smtp_case/smtp-srv.key" -out "$smtp_case/smtp-srv.csr" >/dev/null 2>&1
openssl x509 -req -in "$smtp_case/smtp-srv.csr" \
	-CA "$smtp_case/smtp-ca.crt" -CAkey "$smtp_case/smtp-ca.key" -CAcreateserial \
	-extfile "$smtp_case/ext.cnf" -days 1 \
	-out "$smtp_case/smtp-srv.crt" >/dev/null 2>&1

cat >"$smtp_case/mock_smtp.py" <<'MOCK_SMTP'
import base64
import json
import socket
import ssl
import subprocess
import sys
import threading

notifier_script, ca_crt, srv_crt, srv_key, case_dir = sys.argv[1:6]
EXPECT_USER = "mockuser"
EXPECT_PASS = "MOCK-SECRET-SMTP-PASS-999"


def run_server(mode: str, commands_out: list[str]):
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(certfile=srv_crt, keyfile=srv_key)
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.listen(5)

    stop_event = threading.Event()

    def handle_conn(raw_conn):
        conn = raw_conn
        try:
            conn.settimeout(5.0)
            if mode == "smtps":
                conn = ctx.wrap_socket(conn, server_side=True)
                tls_active = True
            else:
                tls_active = False
            conn.sendall(b"220 localhost ESMTP\r\n")
            buf = b""
            while True:
                while b"\r\n" not in buf:
                    chunk = conn.recv(4096)
                    if not chunk:
                        return
                    buf += chunk
                line_bytes, buf = buf.split(b"\r\n", 1)
                line = line_bytes.decode("utf-8", errors="replace")
                parts = line.split()
                if not parts:
                    continue
                verb = parts[0].upper()
                commands_out.append(verb)
                if verb == "EHLO":
                    if tls_active:
                        conn.sendall(b"250-localhost\r\n250 AUTH PLAIN\r\n")
                    else:
                        conn.sendall(b"250-localhost\r\n250 STARTTLS\r\n")
                elif verb == "STARTTLS" and not tls_active:
                    conn.sendall(b"220 Ready to start TLS\r\n")
                    conn = ctx.wrap_socket(conn, server_side=True)
                    tls_active = True
                    buf = b""
                elif verb == "AUTH":
                    mech = parts[1].upper() if len(parts) > 1 else ""
                    if mech == "PLAIN":
                        b64_payload = parts[2] if len(parts) > 2 else ""
                        if not b64_payload:
                            conn.sendall(b"334 \r\n")
                            while b"\r\n" not in buf:
                                buf += conn.recv(4096)
                            b64_line, buf = buf.split(b"\r\n", 1)
                            b64_payload = b64_line.decode("utf-8").strip()
                        decoded = base64.b64decode(b64_payload).decode("utf-8")
                        creds = decoded.split("\x00")
                        if len(creds) == 3 and creds[1] == EXPECT_USER and creds[2] == EXPECT_PASS:
                            conn.sendall(b"235 2.7.0 Authentication successful\r\n")
                        else:
                            conn.sendall(b"535 5.7.8 Authentication credentials invalid\r\n")
                    else:
                        conn.sendall(b"504 Unrecognized authentication type\r\n")
                elif verb == "NOOP":
                    conn.sendall(b"250 OK\r\n")
                elif verb == "QUIT":
                    conn.sendall(b"221 Bye\r\n")
                    return
                else:
                    conn.sendall(b"500 Unexpected command\r\n")
        except Exception:
            pass
        finally:
            try:
                conn.close()
            except Exception:
                pass

    def serve():
        sock.settimeout(0.2)
        while not stop_event.is_set():
            try:
                c, _ = sock.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            t = threading.Thread(target=handle_conn, args=(c,), daemon=True)
            t.start()

    thread = threading.Thread(target=serve, daemon=True)
    thread.start()
    return sock, port, stop_event, thread


def write_auth(name: str, url: str) -> str:
    import os
    path = f"{case_dir}/{name}.json"
    with open(path, "w", encoding="utf-8") as fh:
        json.dump({"smtp_url": url, "mail_from": "LeptosKit Cloud <cloud@example.com>"}, fh)
    os.chmod(path, 0o600)
    return path


def run_probe(auth_path: str, trust_ca: bool = True):
    import os
    env = os.environ.copy()
    env.pop("NIX_SSL_CERT_FILE", None)
    env.pop("SSL_CERT_DIR", None)
    if trust_ca:
        env["SSL_CERT_FILE"] = ca_crt
    else:
        env.pop("SSL_CERT_FILE", None)
    return subprocess.run(
        [notifier_script, auth_path, "--verify-connectivity"],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )


def assert_no_leaks(text: str):
    for secret in (EXPECT_USER, EXPECT_PASS, "127.0.0.1", "localhost"):
        assert secret not in text, f"leaked {secret!r} in output: {text!r}"


# 1. SMTP_SSL (smtps://) success: TLS + EHLO + AUTH + NOOP + QUIT, zero MAIL/RCPT/DATA
smtps_cmds: list[str] = []
s1, p1, stop1, t1 = run_server("smtps", smtps_cmds)
try:
    auth1 = write_auth("auth-smtps", f"smtps://{EXPECT_USER}:{EXPECT_PASS}@127.0.0.1:{p1}")
    res1 = run_probe(auth1)
    assert res1.returncode == 0, f"smtps probe failed: {res1.stderr}"
    assert f"scheme=smtps, port={p1}" in res1.stdout, res1.stdout
    assert "zero email sent" in res1.stdout, res1.stdout
    assert_no_leaks(res1.stdout + res1.stderr)
    for required in ("EHLO", "AUTH", "NOOP", "QUIT"):
        assert required in smtps_cmds, f"missing {required} in {smtps_cmds}"
    for forbidden in ("MAIL", "RCPT", "DATA"):
        assert forbidden not in smtps_cmds, f"unexpected {forbidden} in {smtps_cmds}"

    # 2. Bad password against SMTP_SSL: fails with code=535 and leaks neither creds nor host
    auth_bad = write_auth("auth-bad", f"smtps://{EXPECT_USER}:WRONG-PASS-CANARY@127.0.0.1:{p1}")
    res_bad = run_probe(auth_bad)
    assert res_bad.returncode != 0, "expected bad auth to fail"
    assert f"scheme=smtps, port={p1}, code=535" in res_bad.stderr, res_bad.stderr
    assert "WRONG-PASS-CANARY" not in (res_bad.stdout + res_bad.stderr)
    assert_no_leaks(res_bad.stdout + res_bad.stderr)

    # 2b. No-auth SMTP_SSL (no credentials in URL): EHLO + NOOP + QUIT, zero AUTH/MAIL/RCPT/DATA
    noauth_start = len(smtps_cmds)
    auth_noauth = write_auth("auth-noauth", f"smtps://127.0.0.1:{p1}")
    res_noauth = run_probe(auth_noauth)
    assert res_noauth.returncode == 0, f"no-auth smtps probe failed: {res_noauth.stderr}"
    noauth_cmds = smtps_cmds[noauth_start:]
    for required in ("EHLO", "NOOP", "QUIT"):
        assert required in noauth_cmds, f"missing {required} in {noauth_cmds}"
    for forbidden in ("AUTH", "MAIL", "RCPT", "DATA"):
        assert forbidden not in noauth_cmds, f"unexpected {forbidden} in {noauth_cmds}"
    assert_no_leaks(res_noauth.stdout + res_noauth.stderr)

    # 2c. Strict TLS rejects untrusted certificate without leaking host or credentials
    res_untrusted = run_probe(auth1, trust_ca=False)
    assert res_untrusted.returncode != 0, "expected untrusted TLS cert to fail"
    assert "SSLCertVerificationError" in res_untrusted.stderr, res_untrusted.stderr
    assert_no_leaks(res_untrusted.stdout + res_untrusted.stderr)
finally:
    stop1.set()
    s1.close()
    t1.join(timeout=2)

# 3. STARTTLS (smtp://...?tls=required) success: EHLO + STARTTLS + EHLO + AUTH + NOOP + QUIT, zero MAIL/RCPT/DATA
starttls_cmds: list[str] = []
s2, p2, stop2, t2 = run_server("starttls", starttls_cmds)
try:
    auth2 = write_auth(
        "auth-starttls",
        f"smtp://{EXPECT_USER}:{EXPECT_PASS}@localhost:{p2}?tls=required",
    )
    res2 = run_probe(auth2)
    assert res2.returncode == 0, f"starttls probe failed: {res2.stderr}"
    assert f"scheme=smtp+starttls, port={p2}" in res2.stdout, res2.stdout
    assert "zero email sent" in res2.stdout, res2.stdout
    assert_no_leaks(res2.stdout + res2.stderr)
    for required in ("EHLO", "STARTTLS", "AUTH", "NOOP", "QUIT"):
        assert required in starttls_cmds, f"missing {required} in {starttls_cmds}"
    for forbidden in ("MAIL", "RCPT", "DATA"):
        assert forbidden not in starttls_cmds, f"unexpected {forbidden} in {starttls_cmds}"
finally:
    stop2.set()
    s2.close()
    t2.join(timeout=2)

# 4. ConnectionRefusedError on closed port: reports scheme, port, ConnectionRefusedError without leaking host or creds
closed = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
closed.bind(("127.0.0.1", 0))
closed_port = closed.getsockname()[1]
closed.close()
auth_closed = write_auth(
    "auth-closed", f"smtps://{EXPECT_USER}:{EXPECT_PASS}@127.0.0.1:{closed_port}"
)
res_closed = run_probe(auth_closed)
assert res_closed.returncode != 0, "expected closed port to fail"
assert (
    f"scheme=smtps, port={closed_port}, error=ConnectionRefusedError" in res_closed.stderr
), res_closed.stderr
assert_no_leaks(res_closed.stdout + res_closed.stderr)

# 5. Malformed URL fails cleanly without traceback or leaking credentials/host
auth_malformed = write_auth(
    "auth-malformed", f"smtps://{EXPECT_USER}:{EXPECT_PASS}@[bad-ipv6:465"
)
res_malformed = run_probe(auth_malformed)
assert res_malformed.returncode != 0, "expected malformed URL to fail"
assert "Traceback" not in (res_malformed.stdout + res_malformed.stderr)
assert_no_leaks(res_malformed.stdout + res_malformed.stderr)
print(f"OK {closed_port}")
MOCK_SMTP

if mock_out="$(python3 "$smtp_case/mock_smtp.py" "$notifier_script" "$smtp_case/smtp-ca.crt" "$smtp_case/smtp-srv.crt" "$smtp_case/smtp-srv.key" "$smtp_case" 2>"$smtp_case/mock.err")"; then
	closed_port="${mock_out#OK }"
	# Also verify end-to-end sync_cloud_secrets.sh with LK_DEPLOY_VERIFY_SMTP=1:
	# 1. Preflight + closed port fails at [preflight: smtp] with zero mutations.
	setup_case "sync-smtp-preflight-fail"
	cp "$case_dir/state.json" "$case_dir/before.json"
	TEST_PREFLIGHT=1 TEST_VERIFY_SMTP=1 TEST_NOTIFIER="$notifier_script" \
		TEST_SMTP="smtps://cloud:CANARY-SYNC-SMTP-PASS@127.0.0.1:${closed_port}" run_sync
	if [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
		cmp -s "$case_dir/before.json" "$case_dir/state.json" &&
		grep -Fq "FAIL [preflight: smtp]" "$case_dir/stderr.log" &&
		grep -Fq "ConnectionRefusedError" "$case_dir/stderr.log" &&
		! grep -Fq "127.0.0.1" "$case_dir/stdout.log" "$case_dir/stderr.log"; then
		# 2. Live sync with LK_DEPLOY_VERIFY_SMTP=1 + closed port ALSO halts BEFORE mutating Secrets/Deployment!
		TEST_PREFLIGHT=0 TEST_VERIFY_SMTP=1 TEST_NOTIFIER="$notifier_script" \
			TEST_SMTP="smtps://cloud:CANARY-SYNC-SMTP-PASS@127.0.0.1:${closed_port}" run_sync
		if [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
			cmp -s "$case_dir/before.json" "$case_dir/state.json" &&
			grep -Fq "FAIL [preflight: smtp]" "$case_dir/stderr.log"; then
			# 3. Preflight with LK_DEPLOY_VERIFY_SMTP=1 + working fake-notifier succeeds with zero mutations and zero alerts!
			TEST_PREFLIGHT=1 TEST_VERIFY_SMTP=1 run_sync
			if [ "$rc" -eq 0 ] && [ ! -s "$case_dir/mutations.log" ] && [ ! -s "$case_dir/notify.log" ] &&
				grep -Fq "PASS verified TLS SMTP connectivity and auth" "$case_dir/stdout.log"; then
				pass_case "Real local TLS (SMTP_SSL & STARTTLS) mock server verifies --verify-connectivity (EHLO/AUTH/NOOP/QUIT, zero mail, safe diagnostics on bad auth/ConnectionRefusedError) and sync preflight gating"
			else
				fail_case "Sync preflight with working SMTP verifier failed (rc=$rc): $(cat "$case_dir/stderr.log")"
			fi
		else
			fail_case "Live sync with LK_DEPLOY_VERIFY_SMTP=1 did not halt before mutation (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
		fi
	else
		fail_case "Sync preflight SMTP refusal check failed (rc=$rc): $(cat "$case_dir/stderr.log")"
	fi
else
	fail_case "Real local TLS mock SMTP server test failed: $(cat "$smtp_case/mock.err" 2>/dev/null || true)"
fi

# --- Test 6: Workflow static security invariants on sync-cloud-secrets.yml ---
wf_ok=yes
grep -Fq "group: cloud-production" "$sync_workflow" || {
	fail_case "sync workflow must share cloud-production concurrency group"
	wf_ok=no
}
grep -Fq "cancel-in-progress: false" "$sync_workflow" || {
	fail_case "sync workflow must not cancel in-progress rollouts"
	wf_ok=no
}
grep -Fq "environment: cloud-production" "$sync_workflow" || {
	fail_case "sync workflow must use cloud-production environment"
	wf_ok=no
}
grep -Fq "if: github.ref == 'refs/heads/main'" "$sync_workflow" || {
	fail_case "sync workflow must stay main-only"
	wf_ok=no
}
grep -Fq "vars.LEPTOSKIT_DEPLOY_RUNNER" "$sync_workflow" || {
	fail_case "sync workflow must respect LEPTOSKIT_DEPLOY_RUNNER"
	wf_ok=no
}
grep -Fq "LK_DEPLOY_NOTIFY_ON_CHANGE:" "$sync_workflow" || {
	fail_case "sync workflow must configure LK_DEPLOY_NOTIFY_ON_CHANGE"
	wf_ok=no
}
grep -Fq 'LK_DEPLOY_VERIFY_SMTP: "1"' "$sync_workflow" || {
	fail_case "sync workflow must enable LK_DEPLOY_VERIFY_SMTP"
	wf_ok=no
}
grep -Fq "vars.LEPTOSKIT_CLOUD_ALERT_EMAIL" "$sync_workflow" || {
	fail_case "sync workflow must wire vars.LEPTOSKIT_CLOUD_ALERT_EMAIL"
	wf_ok=no
}
grep -Fq "LK_DEPLOY_NOTIFY_ON_CHANGE:" "$deploy_workflow" || {
	fail_case "deploy workflow must configure LK_DEPLOY_NOTIFY_ON_CHANGE"
	wf_ok=no
}
grep -Fq 'LK_DEPLOY_VERIFY_SMTP: "1"' "$deploy_workflow" || {
	fail_case "deploy workflow must enable LK_DEPLOY_VERIFY_SMTP"
	wf_ok=no
}
grep -Fq "vars.LEPTOSKIT_CLOUD_ALERT_EMAIL" "$deploy_workflow" || {
	fail_case "deploy workflow must wire vars.LEPTOSKIT_CLOUD_ALERT_EMAIL"
	wf_ok=no
}
grep -Fq "persist-credentials: false" "$sync_workflow" || {
	fail_case "sync workflow must disable checkout credential persistence"
	wf_ok=no
}
grep -Fq "bash setup/scripts/with_cloud_release_secrets.sh bash setup/scripts/sync_cloud_secrets.sh" "$sync_workflow" || {
	fail_case "sync workflow must use with_cloud_release_secrets.sh"
	wf_ok=no
}
[ "$(grep -c '^          OP_SERVICE_ACCOUNT_TOKEN:' "$sync_workflow")" = 1 ] || {
	fail_case "OP_SERVICE_ACCOUNT_TOKEN must be step-only and appear once"
	wf_ok=no
}
! grep -qE '^ {0,8}OP_SERVICE_ACCOUNT_TOKEN:' "$sync_workflow" || {
	fail_case "OP_SERVICE_ACCOUNT_TOKEN appears below step scope"
	wf_ok=no
}
secret_refs="$(grep -oE '\$\{\{ *secrets\.[A-Za-z0-9_]+ *\}\}' "$sync_workflow" | sort -u)"
[ "$secret_refs" = '${{ secrets.OP_SERVICE_ACCOUNT_TOKEN }}' ] || {
	fail_case "sync workflow references unexpected secrets: $secret_refs"
	wf_ok=no
}
! grep -q "secrets: inherit" "$sync_workflow" || {
	fail_case "sync workflow must not inherit secrets"
	wf_ok=no
}
# Verify concurrency group matches deploy-cloud-release.yml exactly.
deploy_group="$(awk '/^concurrency:/{c=1;next} c && /group:/{print $2; exit}' "$deploy_workflow")"
sync_group="$(awk '/^concurrency:/{c=1;next} c && /group:/{print $2; exit}' "$sync_workflow")"
[ "$deploy_group" = "$sync_group" ] || {
	fail_case "sync concurrency group ($sync_group) does not match deploy ($deploy_group)"
	wf_ok=no
}
[ "$wf_ok" = yes ] && pass_case "sync-cloud-secrets.yml passes all security invariants (shared cloud-production lock, main-only, step-only token, change alerts, zero secret inheritance)"

if [ "$failures" -ne 0 ]; then
	printf '\nFAILED: %d failure(s), %d passed\n' "$failures" "$passed" >&2
	exit 1
fi
printf '\nOK: %d runtime secret sync test(s) passed\n' "$passed"
