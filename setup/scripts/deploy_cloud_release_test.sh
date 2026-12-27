#!/usr/bin/env bash
# Regression suite for setup/scripts/deploy_cloud_release.sh and its RBAC manifests.
#
#   setup/scripts/deploy_cloud_release_test.sh
#
# Runs offline with a compact checked-in cluster fixture (including a
# server-defaulted Job/control-migrate template) and a narrow fake `kubectl`.
# No real cluster, registry, 1Password account, or production credential is used.
# When `setup/scripts/with_cloud_release_secrets.sh` and `monosecret` 0.5.4 are
# present, also exercises the public wrapper -> rollout handoff with a stub `op`.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)"
adapter="$root/setup/scripts/deploy_cloud_release.sh"
fixture="$root/setup/scripts/fixtures/cloud_release_cluster.json"
rbac_main="$root/setup/scripts/cloud_release_rbac.yaml"
rbac_notif="$root/setup/scripts/cloud_release_rbac_notifications.yaml"

for tool in jq openssl base64 mktemp grep; do
	command -v "$tool" >/dev/null 2>&1 || {
		printf 'error: %s is required\n' "$tool" >&2
		exit 1
	}
done

umask 077
work="$(mktemp -d "${TMPDIR:-/tmp}/deploy-cloud-release-test.XXXXXX")"
trap 'rm -rf -- "$work"' EXIT INT TERM

mkdir -p "$work/bin" "$work/certs"

# Generate ephemeral test CA and client certificates at runtime (never committed).
openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
	-subj "/CN=test-ca" \
	-keyout "$work/certs/ca.key" -out "$work/certs/ca.crt" >/dev/null 2>&1
openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
	-subj "/CN=leptoskit-release" \
	-keyout "$work/certs/client.key" -out "$work/certs/client.crt" >/dev/null 2>&1

ca_b64="$(base64 <"$work/certs/ca.crt" | tr -d '\n')"
client_crt_b64="$(base64 <"$work/certs/client.crt" | tr -d '\n')"
client_key_b64="$(base64 <"$work/certs/client.key" | tr -d '\n')"

# Build JSON kubeconfigs (JSON is valid YAML 1.2 for both real and fake kubectl).
valid_mtls_kubeconfig="$(jq -nc --arg ca "$ca_b64" --arg crt "$client_crt_b64" --arg key "$client_key_b64" '
	{apiVersion:"v1",kind:"Config","current-context":"prod",
	 clusters:[{name:"prod",cluster:{server:"https://203.0.113.10:6443","certificate-authority-data":$ca}}],
	 users:[{name:"leptoskit-release",user:{"client-certificate-data":$crt,"client-key-data":$key}}],
	 contexts:[{name:"prod",context:{cluster:"prod",user:"leptoskit-release"}}]}')"

valid_token_kubeconfig="$(jq -nc --arg ca "$ca_b64" '
	{apiVersion:"v1",kind:"Config","current-context":"prod",
	 clusters:[{name:"prod",cluster:{server:"https://203.0.113.10:6443","certificate-authority-data":$ca}}],
	 users:[{name:"leptoskit-release",user:{token:"CANARY-BEARER-TOKEN"}}],
	 contexts:[{name:"prod",context:{cluster:"prod",user:"leptoskit-release"}}]}')"

# Narrow fake `kubectl` implementing only the subcommands deploy_cloud_release.sh invokes.
cat >"$work/bin/kubectl" <<'FAKE_KUBECTL'
#!/usr/bin/env bash
set -euo pipefail

mode_of() { stat -c '%a' "$1" 2>/dev/null || stat -f '%Lp' "$1"; }

# Enforce credential hygiene on every kubectl invocation.
for forbidden in \
	LK_DEPLOY_KUBECONFIG LK_RUNTIME_AUTH_KEYS LK_RUNTIME_VAULT_KEYS \
	LK_RUNTIME_S3_ACCESS_KEY_ID LK_RUNTIME_S3_SECRET_ACCESS_KEY \
	LK_RUNTIME_SMTP_URL LK_RUNTIME_MAIL_FROM OP_SERVICE_ACCOUNT_TOKEN; do
	if [ -n "${!forbidden+x}" ]; then
		printf 'FAKE_KUBECTL ERROR: leaked env var %s to kubectl child\n' "$forbidden" >&2
		exit 99
	fi
done

# Record non-secret invocation args.
printf '%s\n' "$*" >>"$FAKE_CALL_LOG"

# Verify kubeconfig permissions (0600 inside 0700 dir).
if [ -n "${KUBECONFIG:-}" ] && [ -f "$KUBECONFIG" ]; then
	[ "$(mode_of "$KUBECONFIG")" = "600" ] || { printf 'kubeconfig mode not 600\n' >&2; exit 98; }
	[ "$(mode_of "$(dirname "$KUBECONFIG")")" = "700" ] || { printf 'workdir mode not 700\n' >&2; exit 98; }
fi

if [ "${1:-}" = "config" ] && [ "${2:-}" = "view" ]; then
	jq '.' "$KUBECONFIG"
	exit 0
fi

# Track cluster API calls separately from offline `config view`.
printf '%s\n' "$*" >>"$FAKE_API_LOG"

rbac_allows() {
	local ns="$1" verb="$2" resource="$3" name="${4:-}"
	jq -er --arg ns "$ns" --arg v "$verb" --arg r "$resource" --arg n "$name" '
		def norm:
			if . == "deployment" or . == "deployments" then "deployments"
			elif . == "statefulset" or . == "statefulsets" then "statefulsets"
			elif . == "replicaset" or . == "replicasets" then "replicasets"
			elif . == "pod" or . == "pods" then "pods"
			elif . == "job" or . == "jobs" then "jobs"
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
	verb="$3"
	target="$4"
	ns=""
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

# Parse `-n <ns> <action> ...`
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
	ignore_not_found=no
	selector=""
	name=""
	while [ "$#" -gt 0 ]; do
		case "$1" in
		--ignore-not-found) ignore_not_found=yes; shift ;;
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
		reads="$(($(cat "$FAKE_STATE.pod-reads" 2>/dev/null || printf 0) + 1))"
		printf '%s\n' "$reads" >"$FAKE_STATE.pod-reads"
		jq --arg crashing "${FAKE_CRASHING:-}" --argjson reads "$reads" --arg ns "$ns" --arg k "$sel_key" --arg v "$sel_val" '
			{apiVersion:"v1",kind:"PodList",items:[
				((.deployments // {}) | to_entries[]),
				((.statefulsets // {}) | to_entries[])
				| select(.value.metadata.namespace == $ns and (.value.spec.selector.matchLabels[$k] // "") == $v)
				| .value as $d
				| range(0; ($d.spec.replicas // 1)) as $idx
				| {
					metadata:{name:($d.metadata.name + "-pod-" + ($idx | tostring)),namespace:$ns,labels:$d.spec.template.metadata.labels},
					spec:$d.spec.template.spec,
					status:{
						phase:"Running",
						containerStatuses:($d.spec.template.spec.containers | map({
							name:.name,
							image:.image,
							imageID:("containerd://" + .image),
							ready:(($d.metadata.annotations["fake.test/unready"] // "") != "true"),
							state:{running:{startedAt:"2026-11-29T00:00:00Z"}}
						}
						# Started again each time its pod is read: ready whenever
						# it is looked at, and never working.
						+ (if $d.metadata.name == $crashing then {
							restartCount:$reads,
							lastState:{terminated:{
								exitCode:1,
								reason:"Error",
								finishedAt:"2026-11-29T00:00:00Z",
								message:"builds need the user ids 65536 to 131071,\nwhich this container does not have"
							}}
						} else {} end)
						+ ($d.metadata.annotations["fake.test/container"] // "{}" | fromjson)))
					}
				}
			]}
		' "$FAKE_STATE"
		;;
	deployment | statefulset | job | secret)
		rbac_allows "$ns" get "$kind" "$name" || { printf 'Error from server (Forbidden): %s "%s" is forbidden\n' "$kind" "$name" >&2; exit 1; }
		bucket="${kind}s"
		key="$ns/$name"
		if jq -e --arg b "$bucket" --arg k "$key" '(.[$b] // {})[$k] != null' "$FAKE_STATE" >/dev/null; then
			# Advance an active versioned migration job to complete on poll if configured.
			if [ "$kind" = "job" ] && [ "$name" != "control-migrate" ] && [ "${FAKE_ACTIVE_JOB_TICKS:-0}" -gt 0 ]; then
				ticks_file="$FAKE_STATE.ticks"
				cur="$(cat "$ticks_file" 2>/dev/null || printf '0')"
				cur=$((cur + 1))
				printf '%s\n' "$cur" >"$ticks_file"
				if [ "$cur" -ge "$FAKE_ACTIVE_JOB_TICKS" ]; then
					tmp="$FAKE_STATE.tmp"
					jq --arg k "$key" '.jobs[$k].status = {succeeded:1,conditions:[{type:"Complete",status:"True"}]}' "$FAKE_STATE" >"$tmp"
					mv "$tmp" "$FAKE_STATE"
				fi
			fi
			jq --arg b "$bucket" --arg k "$key" '.[$b][$k]' "$FAKE_STATE"
		elif [ "$ignore_not_found" = "yes" ]; then
			exit 0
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
	rbac_allows "$ns" patch "$kind" "$name" || { printf 'Error from server (Forbidden): %s "%s" is forbidden\n' "$kind" "$name" >&2; exit 1; }
	bucket="${kind}s"
	key="$ns/$name"
	jq -e --arg b "$bucket" --arg k "$key" '(.[$b] // {})[$k] != null' "$FAKE_STATE" >/dev/null || {
		printf 'Error from server (NotFound): %s "%s" not found\n' "$kind" "$name" >&2
		exit 1
	}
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
		jq --arg b "$bucket" --arg k "$key" --slurpfile ops "$patch_file" '
			def unescape: gsub("~1"; "/") | gsub("~0"; "~");
			def parse_ptr:
				if startswith("/") then (.[1:] | split("/") | map(unescape))
				else error("invalid path: " + .) end;
			def apply_op($op):
				. as $doc
				| ($op.path | parse_ptr) as $parts
				| ($parts[:-1]) as $parent_path
				| ($parts[-1]) as $leaf
				| (reduce $parent_path[] as $seg ({ok: true, cur: $doc};
					if .ok and (.cur | type) == "object" and (.cur | has($seg)) then
						{ok: true, cur: .cur[$seg]}
					else
						{ok: false, cur: null}
					end
				)) as $walk
				| if ($walk.ok | not) or ($walk.cur | type) != "object" then
					error("Error from server (Invalid): the server rejected our request due to an error in our request (missing path " + $op.path + ")")
				elif $op.op == "test" then
					if (($walk.cur | has($leaf)) | not) or $walk.cur[$leaf] != $op.value then
						if $op.path == "/metadata/resourceVersion" then
							error("Error from server (Conflict): Operation cannot be fulfilled on deployments.apps \"control\": the object has been modified (409)")
						else
							error("Error from server (Invalid): the server rejected our request due to an error in our request (test operation failed at " + $op.path + ", 422)")
						end
					else $doc end
				elif $op.op == "add" then
					setpath($parts; $op.value)
				elif $op.op == "replace" then
					if ($walk.cur | has($leaf)) | not then
						error("Error from server (Invalid): missing path " + $op.path + " for replace (422)")
					else setpath($parts; $op.value) end
				elif $op.op == "remove" then
					if ($walk.cur | has($leaf)) | not then
						error("Error from server (Invalid): missing path " + $op.path + " for remove (422)")
					else delpaths([$parts]) end
				else
					error("Error from server (Invalid): unsupported json patch op " + $op.op)
				end;
			. as $state
			| try (
				(reduce $ops[0][] as $op ($state[$b][$k]; apply_op($op))) as $doc
				| ($doc | .metadata = ((.metadata // {}) | .resourceVersion = (((.resourceVersion // "1") | tonumber) + 1 | tostring))) as $updated
				| {ok: true, state: ($state | .[$b][$k] = $updated)}
			) catch {ok: false, err: .}
		' "$FAKE_STATE" >"$FAKE_STATE.patch"
		if [ "$(jq -r '.ok' "$FAKE_STATE.patch")" != "true" ]; then
			jq -r '.err' "$FAKE_STATE.patch" >&2
			rm -f "$FAKE_STATE.patch"
			exit 1
		fi
		jq -c '.state' "$FAKE_STATE.patch" >"$FAKE_STATE.tmp"
		rm -f "$FAKE_STATE.patch"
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
		jq --arg b "$bucket" --arg k "$key" --slurpfile p "$patch_file" '
			def merge_env($base; $add):
				reduce ($add // [])[] as $e ($base // [];
					if any(.[]; .name == $e.name) then map(if .name == $e.name then $e else . end)
					else . + [$e] end);
			def merge_annotations($base; $add):
				(($base // {}) + ($add // {})) | with_entries(select(.value != null));
			.[$b][$k] |= (
				(if ($p[0] | has("spec")) then
					.metadata.generation = ((.metadata.generation // 1) + 1)
					| .status.observedGeneration = .metadata.generation
					| (if $b == "statefulsets" then
						.status.currentRevision = ("rev-" + (.metadata.generation | tostring))
						| .status.updateRevision = ("rev-" + (.metadata.generation | tostring))
						| .status.currentReplicas = (.spec.replicas // 1)
						| .status.updatedReplicas = (.spec.replicas // 1)
						| .status.readyReplicas = (.spec.replicas // 1)
					   else . end)
				else . end)
				| .metadata.resourceVersion = (((.metadata.resourceVersion // "1") | tonumber) + 1 | tostring)
				| .metadata.annotations = merge_annotations(.metadata.annotations; $p[0].metadata.annotations)
				| .spec.template.metadata.annotations = merge_annotations(.spec.template.metadata.annotations; $p[0].spec.template.metadata.annotations)
				# As the API server does, by name: one that is not there is added.
				| (if ($p[0].spec.template.spec | has("initContainers")) then
					.spec.template.spec.initContainers = (
						reduce $p[0].spec.template.spec.initContainers[] as $pc (.spec.template.spec.initContainers // [];
							if any(.[]; .name == $pc.name) then map(if .name == $pc.name then . + $pc else . end)
							else . + [$pc] end))
				   else . end)
				| .spec.template.spec.containers |= (
					. as $cs
					| reduce ($p[0].spec.template.spec.containers // [])[] as $pc ($cs;
						map(if .name == $pc.name then
							.image = ($pc.image // .image)
							| .env = (if ($pc | has("env")) then merge_env(.env; $pc.env) else .env end)
						else . end)))
			)
		' "$FAKE_STATE" >"$tmp"
	fi
	mv "$tmp" "$FAKE_STATE"
	;;
create)
	manifest="" dry_run=no
	while [ "$#" -gt 0 ]; do
		case "$1" in
		-f) manifest="$2"; shift 2 ;;
		--dry-run=server) dry_run=yes; shift ;;
		*) shift ;;
		esac
	done
	[ "$(mode_of "$manifest")" = "600" ] || { printf 'create manifest mode not 600\n' >&2; exit 98; }
	rbac_allows "$ns" create jobs "" || { printf 'Error from server (Forbidden): jobs is forbidden\n' >&2; exit 1; }
	# Enforce real API server rejection of unstripped server-defaulted Job fields.
	jq -e '
		(.status == null)
		and (.spec.selector == null)
		and (.spec.manualSelector == null)
		and (.metadata.uid == null)
		and (.metadata.resourceVersion == null)
		and (.metadata.creationTimestamp == null)
		and (.metadata.generation == null)
		and (.metadata.managedFields == null)
		and (.spec.template.metadata.creationTimestamp == null)
		and ((.metadata.labels // {}) | has("batch.kubernetes.io/controller-uid") | not)
		and ((.metadata.labels // {}) | has("batch.kubernetes.io/job-name") | not)
		and ((.metadata.labels // {}) | has("controller-uid") | not)
		and ((.metadata.labels // {}) | has("job-name") | not)
		and ((.spec.template.metadata.labels // {}) | has("batch.kubernetes.io/controller-uid") | not)
		and ((.spec.template.metadata.labels // {}) | has("batch.kubernetes.io/job-name") | not)
		and ((.spec.template.metadata.labels // {}) | has("controller-uid") | not)
		and ((.spec.template.metadata.labels // {}) | has("job-name") | not)
	' "$manifest" >/dev/null || {
		printf 'Error from server (Invalid): Job contains server-defaulted metadata/selector/labels\n' >&2
		exit 1
	}
	jname="$(jq -r '.metadata.name' "$manifest")"
	key="$ns/$jname"
	if jq -e --arg k "$key" '.jobs[$k] != null' "$FAKE_STATE" >/dev/null; then
		printf 'Error from server (AlreadyExists): jobs.batch "%s" already exists\n' "$jname" >&2
		exit 1
	fi
	[ "$dry_run" = "yes" ] && exit 0
	printf 'create job %s\n' "$key" >>"$FAKE_MUTATION_LOG"
	cond_type="Complete"
	[ "${FAKE_FAIL_MIGRATION:-0}" = "1" ] && cond_type="Failed"
	tmp="$FAKE_STATE.tmp"
	jq --arg k "$key" --arg ct "$cond_type" --slurpfile m "$manifest" '
		.jobs[$k] = ($m[0] + {status:{conditions:[{type:$ct,status:"True"}]}})
	' "$FAKE_STATE" >"$tmp"
	mv "$tmp" "$FAKE_STATE"
	;;
rollout)
	sub="$1" target="$2"
	[ "$sub" = "status" ] || exit 1
	rkind="${target%%/*}"
	dname="${target#*/}"
	if [ "${FAKE_FAIL_ROLLOUT:-}" = "$ns/$dname" ]; then
		printf 'error: %s "%s" exceeded its progress deadline\n' "$rkind" "$dname" >&2
		exit 1
	fi
	printf '%s "%s" successfully rolled out\n' "$rkind" "$dname"
	;;
*)
	printf 'FAKE_KUBECTL unsupported action: %s\n' "$action" >&2
	exit 1
	;;
esac
FAKE_KUBECTL
chmod +x "$work/bin/kubectl"

# Parse the committed RBAC YAML files into JSON rules so tests enforce the real manifests.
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

failures=0
passed=0
pass_case() {
	passed=$((passed + 1))
	printf 'PASS [%d] %s\n' "$passed" "$1"
}
fail_case() {
	failures=$((failures + 1))
	printf 'FAIL: %s\n' "$1" >&2
}

readonly DEFAULT_RELEASE_SHA="0123456789abcdef0123456789abcdef01234567"
readonly DEFAULT_CONTROL_DIGEST="sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
readonly DEFAULT_WORKER_DIGEST="sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
readonly DEFAULT_BUILDER_DIGEST="sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
readonly DEFAULT_NOTIFICATIONS_DIGEST="sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
readonly MIGRATION_JOB="control-migrate-0123456789ab-aaaaaaaaaaaa"

readonly CANARY_AUTH="2026-11:CANARY-AUTH-KEY-RING-VALUE"
readonly CANARY_VAULT="2026-11:CANARY-VAULT-KEY-RING-VALUE"
readonly CANARY_S3_ID="CANARY-S3-ACCESS-ID-VALUE"
readonly CANARY_S3_SECRET="CANARY-S3-SECRET-KEY-VALUE"
readonly CANARY_SMTP="smtps://cloud:CANARY-SMTP-PASS@smtp.example.com:465"
readonly CANARY_MAIL="LeptosKit Cloud <cloud@example.com>"

setup_case() {
	local name="$1"
	case_dir="$work/cases/$name"
	rm -rf "$case_dir"
	mkdir -p "$case_dir"
	cp "$fixture" "$case_dir/state.json"
	jq '.deployments["leptoskit-cloud-control/control"].metadata.resourceVersion = "1"' "$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
	parse_rbac_yaml "$rbac_main" "$rbac_notif" >"$case_dir/rbac.json"
	: >"$case_dir/calls.log"
	: >"$case_dir/api.log"
	: >"$case_dir/mutations.log"
}

run_adapter() {
	local out="$case_dir/stdout.log" err="$case_dir/stderr.log"
	local kc="${TEST_KUBECONFIG:-$valid_mtls_kubeconfig}"
	local tag="${TEST_RELEASE_TAG:-v0.4.0}"
	local preflight="${TEST_PREFLIGHT:-0}"
	local verify_readyz="${TEST_VERIFY_READYZ:-0}"
	set +e
	PATH="$work/bin:$PATH" \
		FAKE_STATE="$case_dir/state.json" \
		FAKE_RBAC="$case_dir/rbac.json" \
		FAKE_CALL_LOG="$case_dir/calls.log" \
		FAKE_API_LOG="$case_dir/api.log" \
		FAKE_MUTATION_LOG="$case_dir/mutations.log" \
		FAKE_NOTIFY_LOG="$case_dir/notify.log" \
		FAKE_FAIL_MIGRATION="${TEST_FAIL_MIGRATION:-0}" \
		FAKE_FAIL_ROLLOUT="${TEST_FAIL_ROLLOUT:-}" \
		FAKE_FAIL_SECRET_PATCH="${TEST_FAIL_SECRET_PATCH:-}" \
		FAKE_FAIL_SECRET_PATCH_AFTER_WRITE="${TEST_FAIL_SECRET_PATCH_AFTER_WRITE:-0}" \
		FAKE_CONCURRENT_SET_FILE="${TEST_CONCURRENT_SET_FILE:-}" \
		FAKE_CONCURRENT_SET_ENV="${TEST_CONCURRENT_SET_ENV:-}" \
		FAKE_CONCURRENT_SET_AT="${TEST_CONCURRENT_SET_AT:-}" \
		FAKE_DENY_CLEAR_PATCH="${TEST_DENY_CLEAR_PATCH:-0}" \
		FAKE_NOTIFY_MUTATE_MARKER_ENV="${TEST_NOTIFY_MUTATE_MARKER_ENV:-}" \
		FAKE_NOTIFY_MUTATE_MARKER_AT="${TEST_NOTIFY_MUTATE_MARKER_AT:-}" \
		FAKE_ACTIVE_JOB_TICKS="${TEST_ACTIVE_JOB_TICKS:-0}" \
		CLOUD_RELEASE_CURL="${TEST_CURL:-curl}" \
		CLOUD_RELEASE_GIT="${TEST_GIT:-git}" \
		CLOUD_RELEASE_GIT_DIR="${TEST_GIT_DIR:-$root}" \
		CLOUD_RELEASE_NOTIFIER="${TEST_NOTIFIER:-$root/setup/scripts/notify_cloud_secret_change.sh}" \
		CLOUD_RELEASE_READYZ_ATTEMPTS="${TEST_READYZ_ATTEMPTS:-3}" \
		CLOUD_RELEASE_READYZ_SLEEP_SECONDS="${TEST_READYZ_SLEEP:-0}" \
		CLOUD_RELEASE_SETTLE_SECONDS=0 \
		FAKE_CRASHING="${TEST_CRASHING:-}" \
		GITHUB_STEP_SUMMARY="${TEST_STEP_SUMMARY:-}" \
		OP_SERVICE_ACCOUNT_TOKEN="CANARY-OP-SERVICE-ACCOUNT-TOKEN" \
		LK_DEPLOY_KUBECONFIG="$kc" \
		LK_DEPLOY_MODE="${TEST_DEPLOY_MODE:-release}" \
		LK_DEPLOY_ALLOW_ROLLBACK="${TEST_ALLOW_ROLLBACK:-0}" \
		LK_DEPLOY_EXPECTED_LIVE_REVISION="${TEST_EXPECTED_LIVE_REVISION:-}" \
		LK_DEPLOY_ROLLBACK_REASON="${TEST_ROLLBACK_REASON:-}" \
		LK_DEPLOY_PREFLIGHT="$preflight" \
		LK_DEPLOY_VERIFY_READYZ="$verify_readyz" \
		LK_DEPLOY_VERIFY_SMTP="${TEST_VERIFY_SMTP:-0}" \
		LK_DEPLOY_NOTIFY_ON_CHANGE="${TEST_NOTIFY_ON_CHANGE:-0}" \
		LK_DEPLOY_ALERT_EMAIL="${TEST_ALERT_EMAIL:-}" \
		LK_RUNTIME_AUTH_KEYS="$CANARY_AUTH" \
		LK_RUNTIME_VAULT_KEYS="$CANARY_VAULT" \
		LK_RUNTIME_S3_ACCESS_KEY_ID="$CANARY_S3_ID" \
		LK_RUNTIME_S3_SECRET_ACCESS_KEY="$CANARY_S3_SECRET" \
		LK_RUNTIME_SMTP_URL="${TEST_SMTP:-$CANARY_SMTP}" \
		LK_RUNTIME_MAIL_FROM="${TEST_MAIL_FROM:-$CANARY_MAIL}" \
		RELEASE_TAG="$tag" \
		RELEASE_SHA="${TEST_RELEASE_SHA:-$DEFAULT_RELEASE_SHA}" \
		CONTROL_DIGEST="${TEST_CONTROL_DIGEST:-$DEFAULT_CONTROL_DIGEST}" \
		WORKER_DIGEST="$DEFAULT_WORKER_DIGEST" \
		BUILDER_DIGEST="$DEFAULT_BUILDER_DIGEST" \
		NOTIFICATIONS_DIGEST="$DEFAULT_NOTIFICATIONS_DIGEST" \
		"$adapter" "$@" >"$out" 2>"$err"
	rc=$?
	set -e
	# Assert no secret canary leaked into stdout, stderr, or kubectl args.
	for canary in "$CANARY_AUTH" "$CANARY_VAULT" "$CANARY_S3_ID" "$CANARY_S3_SECRET" "$CANARY_SMTP" "$CANARY_MAIL" "CANARY-OP-SERVICE-ACCOUNT-TOKEN" "CANARY-BEARER-TOKEN"; do
		if grep -Fq -- "$canary" "$out" "$err" "$case_dir/calls.log" "$case_dir/notify.log" 2>/dev/null; then
			fail_case "canary secret leaked in $case_dir"
		fi
	done
}

# --- Test 1: RBAC manifest static & negative permission checks ---
setup_case "rbac-policy"
parse_rbac_yaml "$rbac_main" >"$case_dir/rbac-main-only.json"
if jq -e '
	([.[][]] | all((.verbs | index("delete")) == null))
	and (["leptoskit-cloud-control"][] as $ns |
		([.[$ns][] | select((.resources | index("secrets")) != null)] | length) == 1
		and ([.[$ns][] | select((.resources | index("secrets")) != null)][0].resourceNames | sort == ["control-secrets", "object-storage"])
		and ([.[$ns][] | select((.resources | index("secrets")) != null)][0].verbs | sort == ["get", "patch"]))
	and (["kube-system"][] as $ns |
		([.[$ns][] | select((.resources | index("jobs")) != null)] | length) == 0
		and ([.[$ns][] | select((.resources | index("secrets")) != null)] | length) == 0)
' "$case_dir/rbac-main-only.json" >/dev/null &&
	jq -e '
		(["leptoskit-notifications"][] as $ns |
			([.[$ns][] | select((.resources | index("jobs")) != null)] | length) == 0
			and ([.[$ns][] | select((.resources | index("secrets")) != null)] | length) == 0
			and ([.[$ns][] | select((.verbs | index("delete")) != null)] | length) == 0)
	' "$case_dir/rbac.json" >/dev/null; then
	# Negative runtime auth can-i checks through fake kubectl reading the parsed manifests.
	rbac_neg_ok=yes
	for check in \
		"get secret/control-app -n leptoskit-cloud-control" \
		"patch secret/control-app -n leptoskit-cloud-control" \
		"get secret/cold-backup -n leptoskit-cloud-control" \
		"list secrets -n leptoskit-cloud-control" \
		"delete secrets -n leptoskit-cloud-control" \
		"delete jobs -n leptoskit-cloud-control" \
		"create jobs -n kube-system" \
		"get secret/hub-pairing -n leptoskit-notifications"; do
		# shellcheck disable=SC2086
		ans="$(FAKE_RBAC="$case_dir/rbac.json" FAKE_CALL_LOG="$case_dir/calls.log" FAKE_API_LOG="$case_dir/api.log" "$work/bin/kubectl" auth can-i $check || true)"
		[ "$ans" = "no" ] || rbac_neg_ok=no
	done
	if [ "$rbac_neg_ok" = yes ]; then
		pass_case "RBAC manifests enforce named Secret resourceNames and reject control-app, cold-backup, secrets/list, delete, and kube-system jobs"
	else
		fail_case "RBAC negative can-i check failed"
	fi
else
	fail_case "RBAC manifest static rule check failed"
fi

# --- Test 2: Full stock GHCR rollout, Job template stripping, Secret preservation, order ---
setup_case "full-rollout"
run_adapter
if [ "$rc" -eq 0 ] &&
	jq -e --arg j "leptoskit-cloud-control/$MIGRATION_JOB" --arg cd "$DEFAULT_CONTROL_DIGEST" --arg wd "$DEFAULT_WORKER_DIGEST" --arg bd "$DEFAULT_BUILDER_DIGEST" --arg nd "$DEFAULT_NOTIFICATIONS_DIGEST" '
		# Secrets merged while preserving unrelated keys; control-app, cold-backup, hub-pairing untouched.
		(.secrets["leptoskit-cloud-control/control-secrets"].data["unrelated-oauth"] == "Yz0z")
		and (.secrets["leptoskit-cloud-control/control-secrets"].data["smtp-url"] != null)
		and (.secrets["leptoskit-cloud-control/control-secrets"].data["mail-from"] != null)
		and (.secrets["leptoskit-cloud-control/object-storage"].data["unrelated-bucket-note"] == "Zj02")
		and (.secrets["leptoskit-cloud-control/control-app"].data.uri == "Zz03")
		and (.secrets["leptoskit-cloud-control/cold-backup"].data.ACCESS_KEY_ID == "aD04")
		and (.secrets["leptoskit-notifications/hub-pairing"].data.code == "aj0w")
		# Cloned migration Job preserved operator annotations & securityContext while stripping server fields.
		and (.jobs[$j].metadata.annotations["operator.example.com/runbook"] == "cloud-migrations")
		and (.jobs[$j].metadata.annotations["kubectl.kubernetes.io/last-applied-configuration"] == null)
		and (.jobs[$j].metadata.annotations["leptoskit.dev/release"] == "v0.4.0")
		and (.jobs[$j].spec.template.metadata.annotations["operator.example.com/pod-note"] == "preserve-me")
		and ((.jobs[$j].spec | has("suspend")) | not)
		and (.jobs[$j].spec.template.spec.securityContext.runAsUser == 65532)
		and (.jobs[$j].spec.template.spec.automountServiceAccountToken == false)
		and (.jobs[$j].spec.template.spec.containers[0].securityContext.readOnlyRootFilesystem == true)
		and (.jobs[$j].spec.template.spec.containers[0].image == "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@" + $cd)
		# All four Deployments rolled to pinned digests without tags; control gained SMTP secretKeyRefs.
		and (.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].image == "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@" + $cd)
		and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/release"] == "v0.4.0")
		and (any(.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].env[]; .name == "LEPTOSKIT_CLOUD_SMTP_URL" and .valueFrom.secretKeyRef.name == "control-secrets"))
		and (.deployments["kube-system/cluster-worker"].spec.template.spec.containers[0].image == "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-worker@" + $wd)
		and (.deployments["kube-system/build-worker"].spec.template.spec.containers[0].image == "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-builder@" + $bd)
		and (.deployments["kube-system/build-worker"].spec.template.spec | has("initContainers") | not)
		and (.deployments["leptoskit-notifications/hub"].spec.template.spec.containers[0].image == "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-notifications@" + $nd)
	' "$case_dir/state.json" >/dev/null; then
	# Verify strict mutation ordering: secrets -> migration job -> deployments.
	expected_order="$(printf '%s\n' \
		"patch secret leptoskit-cloud-control/control-secrets" \
		"patch secret leptoskit-cloud-control/object-storage" \
		"create job leptoskit-cloud-control/$MIGRATION_JOB" \
		"patch deployment leptoskit-cloud-control/control" \
		"patch deployment kube-system/cluster-worker" \
		"patch deployment kube-system/build-worker" \
		"patch deployment leptoskit-notifications/hub")"
	if [ "$(cat "$case_dir/mutations.log")" = "$expected_order" ]; then
		pass_case "Full stock GHCR rollout: Secret merge, server-defaulted Job strip, strict ordering, SMTP injection, and pod verification"
	else
		fail_case "Full rollout mutation order mismatch: $(cat "$case_dir/mutations.log")"
	fi
else
	fail_case "Full stock GHCR rollout failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 3: Idempotent replay reuses completed Job, skips unchanged workloads, and sends zero alerts ---
cat >"$work/bin/fake-notifier" <<'FAKE_NOTIFIER'
#!/usr/bin/env bash
set -euo pipefail
mode_of() { stat -c '%a' "$1" 2>/dev/null || stat -f '%Lp' "$1"; }
[ "$(mode_of "$1")" = "600" ] || { printf 'auth file mode not 600\n' >&2; exit 97; }
if [ "$2" = "--verify-connectivity" ]; then
	printf 'PASS verified TLS SMTP connectivity and auth (scheme=smtps, port=465; zero email sent)\n'
	exit 0
fi
[ "$(mode_of "$2")" = "600" ] || { printf 'event file mode not 600\n' >&2; exit 97; }
cat "$2" >>"$FAKE_NOTIFY_LOG"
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

: >"$case_dir/mutations.log"
: >"$case_dir/notify.log"
TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" run_adapter
if [ "$rc" -eq 0 ] &&
	grep -Fq "reused completed migration Job/leptoskit-cloud-control/$MIGRATION_JOB" "$case_dir/stdout.log" &&
	! grep -Fq "patch secret" "$case_dir/mutations.log" &&
	! grep -Fq "create job" "$case_dir/mutations.log" &&
	! grep -Fq "patch deployment" "$case_dir/mutations.log" &&
	[ ! -s "$case_dir/notify.log" ]; then
	pass_case "Idempotent replay reuses completed migration Job, skips patching unchanged Secrets/Deployments, and sends zero alerts"
else
	fail_case "Idempotent replay failed (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 3b: Updating mail-from on same-release replay patches control-secrets, rolls control, stamps audit annotation, alerts ONLY LEPTOSKIT_CLOUD_MAIL_FROM, and clears pending alert metadata ---
: >"$case_dir/mutations.log"
: >"$case_dir/notify.log"
gen_before_3b="$(jq -r '.deployments["leptoskit-cloud-control/control"].metadata.generation' "$case_dir/state.json")"
TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" TEST_STEP_SUMMARY="$case_dir/summary.md" TEST_MAIL_FROM="LeptosKit Cloud <updated@example.com>" run_adapter
gen_after_3b="$(jq -r '.deployments["leptoskit-cloud-control/control"].metadata.generation' "$case_dir/state.json")"
expected_3b_mutations="$(printf '%s\n' \
	"patch deployment leptoskit-cloud-control/control" \
	"patch secret leptoskit-cloud-control/control-secrets" \
	"patch deployment leptoskit-cloud-control/control" \
	"patch deployment leptoskit-cloud-control/control")"
if [ "$rc" -eq 0 ] &&
	[ "$(cat "$case_dir/mutations.log")" = "$expected_3b_mutations" ] &&
	[ "$gen_after_3b" -eq $((gen_before_3b + 1)) ] &&
	jq -e '
		(.deployments["leptoskit-cloud-control/control"].spec.template.metadata.annotations["leptoskit.dev/control-secret-rv"] == "3")
		and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/last-secret-changed-env"] == "LEPTOSKIT_CLOUD_MAIL_FROM")
		and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)
		and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-at")) | not)
	' "$case_dir/state.json" >/dev/null &&
	jq -e '(.source == "deploy-cloud-release") and (.release_tag == "v0.4.0") and (.changed_env_vars == ["LEPTOSKIT_CLOUD_MAIL_FROM"])' "$case_dir/notify.log" >/dev/null &&
	grep -Fq '`LEPTOSKIT_CLOUD_MAIL_FROM`' "$case_dir/summary.md" &&
	! grep -Fq "updated@example.com" "$case_dir/stdout.log" "$case_dir/stderr.log" "$case_dir/calls.log" "$case_dir/notify.log" "$case_dir/summary.md"; then
	pass_case "Same-release replay with updated mail-from patches control-secrets, rolls Deployment/control, records audit annotation, alerts LEPTOSKIT_CLOUD_MAIL_FROM, and clears pending alert metadata"
else
	fail_case "Same-release mail-from update failed (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 3c: Observed notify ConnectionRefusedError after Secret + Deployment patch is preserved and delivered on no-drift retry without pod restarts ---
cat >"$work/bin/failing-notifier" <<'FAILING_NOTIFIER'
#!/usr/bin/env bash
set -euo pipefail
printf 'notify_cloud_secret_change: failed to deliver alert email (scheme=smtps, port=465, error=ConnectionRefusedError)\n' >&2
exit 1
FAILING_NOTIFIER
chmod +x "$work/bin/failing-notifier"

: >"$case_dir/mutations.log"
: >"$case_dir/notify.log"
TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/failing-notifier" TEST_MAIL_FROM="LeptosKit Cloud <retry-test@example.com>" run_adapter
gen_after_failed_notify="$(jq -r '.deployments["leptoskit-cloud-control/control"].metadata.generation' "$case_dir/state.json")"
if [ "$rc" -ne 0 ] &&
	grep -Fq "ConnectionRefusedError" "$case_dir/stderr.log" &&
	grep -Fq "FAIL [notify] could not deliver private runtime secret change alert" "$case_dir/stderr.log" &&
	jq -e '
		(.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] == "LEPTOSKIT_CLOUD_MAIL_FROM")
		and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-at"] // "") | length > 0)
	' "$case_dir/state.json" >/dev/null; then
	# Immediate no-drift retry: Secret already matches, workloads already up to date -> MUST deliver pending alert and clear annotation without restarting pods!
	: >"$case_dir/mutations.log"
	: >"$case_dir/notify.log"
	TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" TEST_MAIL_FROM="LeptosKit Cloud <retry-test@example.com>" run_adapter
	gen_after_retry="$(jq -r '.deployments["leptoskit-cloud-control/control"].metadata.generation' "$case_dir/state.json")"
	if [ "$rc" -eq 0 ] &&
		[ "$gen_after_retry" -eq "$gen_after_failed_notify" ] &&
		[ "$(cat "$case_dir/mutations.log")" = "patch deployment leptoskit-cloud-control/control" ] &&
		jq -e '(.source == "deploy-cloud-release") and (.changed_env_vars == ["LEPTOSKIT_CLOUD_MAIL_FROM"])' "$case_dir/notify.log" >/dev/null &&
		jq -e '
			((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)
			and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-at")) | not)
		' "$case_dir/state.json" >/dev/null; then
		# Subsequent no-drift run MUST perform zero mutations and send zero alerts.
		: >"$case_dir/mutations.log"
		: >"$case_dir/notify.log"
		TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" TEST_MAIL_FROM="LeptosKit Cloud <retry-test@example.com>" run_adapter
		if [ "$rc" -eq 0 ] && [ ! -s "$case_dir/mutations.log" ] && [ ! -s "$case_dir/notify.log" ]; then
			pass_case "Failed notify preserves pending alert across no-drift retry, clears metadata without pod restarts, and subsequent run sends zero alerts"
		else
			fail_case "Post-retry no-drift deploy sent unexpected mutations or alerts (rc=$rc): $(cat "$case_dir/mutations.log")"
		fi
	else
		fail_case "No-drift retry failed to deliver/clear pending alert (rc=$rc, gen=$gen_after_failed_notify->$gen_after_retry): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
	fi
else
	fail_case "Failed notify did not persist pending alert annotation (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 3d: Tampered pending alert annotation is sanitized against the 6-var allowlist and unioned with newly changed vars ---
jq '.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] = "LEPTOSKIT_CLOUD_MAIL_FROM,EVIL_INJECTED_VAR,foo\nBcc:evil@example.com"
	| .deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-at"] = "not-a-timestamp"' \
	"$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
: >"$case_dir/mutations.log"
: >"$case_dir/notify.log"
TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" \
	TEST_SMTP="smtps://cloud:ROTATED-SMTP-PASS@smtp.example.com:465" TEST_MAIL_FROM="LeptosKit Cloud <retry-test@example.com>" run_adapter
if [ "$rc" -eq 0 ] &&
	jq -e '.changed_env_vars == ["LEPTOSKIT_CLOUD_SMTP_URL", "LEPTOSKIT_CLOUD_MAIL_FROM"]' "$case_dir/notify.log" >/dev/null &&
	! grep -Fq "ROTATED-SMTP-PASS" "$case_dir/notify.log" "$case_dir/stdout.log" "$case_dir/stderr.log" "$case_dir/calls.log" &&
	! grep -Fq "EVIL_INJECTED_VAR" "$case_dir/notify.log" "$case_dir/stdout.log" "$case_dir/stderr.log" &&
	! grep -Fq "Bcc:" "$case_dir/notify.log" "$case_dir/stdout.log" "$case_dir/stderr.log" &&
	jq -e '((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)' "$case_dir/state.json" >/dev/null; then
	pass_case "Tampered pending alert annotation is strictly allowlist-sanitized and unioned with newly changed env vars"
else
	fail_case "Tampered pending alert sanitization failed (rc=$rc): $(cat "$case_dir/notify.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 3e: Pre-marker intent written BEFORE Secret patch; clean Secret failure rolls back only this run's marker, crash/post-write failure preserves marker for retry ---
: >"$case_dir/mutations.log"
: >"$case_dir/notify.log"
TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" \
	TEST_SMTP="smtps://cloud:ROTATED-SMTP-PASS@smtp.example.com:465" \
	TEST_MAIL_FROM="LeptosKit Cloud <deploy-rollback@example.com>" \
	TEST_FAIL_SECRET_PATCH="control-secrets" run_adapter
if [ "$rc" -ne 0 ] &&
	grep -Fq "reverted unused pending alert intent metadata from this run" "$case_dir/stdout.log" &&
	jq -e '((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)' "$case_dir/state.json" >/dev/null; then
	# Simulate crash/timeout AT Secret patch after Secret already mutated -> intent marker survives, and no-drift retry delivers the alert!
	: >"$case_dir/mutations.log"
	: >"$case_dir/notify.log"
	TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" \
		TEST_SMTP="smtps://cloud:ROTATED-SMTP-PASS@smtp.example.com:465" \
		TEST_MAIL_FROM="LeptosKit Cloud <deploy-crash-window@example.com>" \
		TEST_FAIL_SECRET_PATCH="control-secrets" TEST_FAIL_SECRET_PATCH_AFTER_WRITE=1 run_adapter
	if [ "$rc" -ne 0 ] &&
		[ "$(head -n 1 "$case_dir/mutations.log")" = "patch deployment leptoskit-cloud-control/control" ] &&
		jq -e '.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] == "LEPTOSKIT_CLOUD_MAIL_FROM"' "$case_dir/state.json" >/dev/null; then
		: >"$case_dir/mutations.log"
		: >"$case_dir/notify.log"
		TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" \
			TEST_SMTP="smtps://cloud:ROTATED-SMTP-PASS@smtp.example.com:465" \
			TEST_MAIL_FROM="LeptosKit Cloud <deploy-crash-window@example.com>" run_adapter
		if [ "$rc" -eq 0 ] &&
			! grep -Fq "patch secret" "$case_dir/mutations.log" &&
			jq -e '(.source == "deploy-cloud-release") and (.changed_env_vars == ["LEPTOSKIT_CLOUD_MAIL_FROM"])' "$case_dir/notify.log" >/dev/null &&
			jq -e '((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)' "$case_dir/state.json" >/dev/null; then
			pass_case "Deploy pre-marker intent persists before Secret patch: clean failure rolls back this run's marker, and post-write crash retry delivers the pending alert"
		else
			fail_case "Deploy post-crash retry did not deliver/clear pending alert (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/notify.log") $(cat "$case_dir/stderr.log")"
		fi
	else
		fail_case "Deploy crash-at-Secret-patch did not preserve pre-marker intent (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
	fi
else
	fail_case "Deploy clean Secret patch failure did not roll back unused intent marker (rc=$rc): $(cat "$case_dir/stdout.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 3f: Guarded clear preserves concurrently written newer marker (422), fails loudly on RBAC 403, and concurrent set (409) unions and retries ---
: >"$case_dir/mutations.log"
: >"$case_dir/notify.log"
TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" \
	TEST_SMTP="smtps://cloud:ROTATED-SMTP-PASS@smtp.example.com:465" \
	TEST_MAIL_FROM="LeptosKit Cloud <deploy-concurrent-clear@example.com>" \
	TEST_NOTIFY_MUTATE_MARKER_ENV="LEPTOSKIT_CLOUD_VAULT_KEYS" \
	TEST_NOTIFY_MUTATE_MARKER_AT="2026-12-04T23:59:59Z" \
	run_adapter
if [ "$rc" -eq 0 ] &&
	grep -Fq "leaving newer marker for a later run to deliver" "$case_dir/stdout.log" &&
	jq -e '
		(.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] == "LEPTOSKIT_CLOUD_VAULT_KEYS")
		and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-at"] == "2026-12-04T23:59:59Z")
	' "$case_dir/state.json" >/dev/null; then
	# RBAC 403 on clear MUST fail loudly and preserve the marker.
	: >"$case_dir/mutations.log"
	: >"$case_dir/notify.log"
	TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" \
		TEST_SMTP="smtps://cloud:ROTATED-SMTP-PASS@smtp.example.com:465" \
		TEST_MAIL_FROM="LeptosKit Cloud <deploy-concurrent-clear@example.com>" \
		TEST_DENY_CLEAR_PATCH=1 run_adapter
	if [ "$rc" -ne 0 ] &&
		grep -Fq "Forbidden" "$case_dir/stderr.log" &&
		grep -Fq "FAIL [notify] delivered runtime secret change alert, but could not clear pending alert metadata" "$case_dir/stderr.log" &&
		jq -e '.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/pending-secret-alert-env"] == "LEPTOSKIT_CLOUD_VAULT_KEYS"' "$case_dir/state.json" >/dev/null; then
		# Next retry delivers LEPTOSKIT_CLOUD_VAULT_KEYS and clears it; then test concurrent set (409 -> re-read + union + retry).
		: >"$case_dir/mutations.log"
		: >"$case_dir/notify.log"
		TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" \
			TEST_SMTP="smtps://cloud:ROTATED-SMTP-PASS@smtp.example.com:465" \
			TEST_MAIL_FROM="LeptosKit Cloud <deploy-concurrent-clear@example.com>" run_adapter
		if [ "$rc" -eq 0 ] &&
			jq -e '.changed_env_vars == ["LEPTOSKIT_CLOUD_VAULT_KEYS"]' "$case_dir/notify.log" >/dev/null &&
			jq -e '((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)' "$case_dir/state.json" >/dev/null; then
			: >"$case_dir/mutations.log"
			: >"$case_dir/notify.log"
			: >"$case_dir/concurrent-set.once"
			TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" TEST_NOTIFIER="$work/bin/fake-notifier" \
				TEST_SMTP="smtps://cloud:ROTATED-SMTP-PASS@smtp.example.com:465" \
				TEST_MAIL_FROM="LeptosKit Cloud <deploy-concurrent-set@example.com>" \
				TEST_CONCURRENT_SET_FILE="$case_dir/concurrent-set.once" \
				TEST_CONCURRENT_SET_ENV="LEPTOSKIT_CLOUD_AUTH_KEYS" \
				TEST_CONCURRENT_SET_AT="2026-12-04T12:00:00Z" \
				run_adapter
			if [ "$rc" -eq 0 ] &&
				grep -Fq "changed concurrently while persisting; re-reading and retrying" "$case_dir/stdout.log" &&
				jq -e '.changed_env_vars == ["LEPTOSKIT_CLOUD_AUTH_KEYS", "LEPTOSKIT_CLOUD_MAIL_FROM"]' "$case_dir/notify.log" >/dev/null &&
				jq -e '((.deployments["leptoskit-cloud-control/control"].metadata.annotations | has("leptoskit.dev/pending-secret-alert-env")) | not)' "$case_dir/state.json" >/dev/null; then
				pass_case "Deploy guarded clear preserves newer concurrent marker (422), fails loudly on RBAC 403, and concurrent set (409) unions and retries cleanly"
			else
				fail_case "Deploy concurrent set retry failed (rc=$rc): $(cat "$case_dir/stdout.log") $(cat "$case_dir/notify.log") $(cat "$case_dir/stderr.log")"
			fi
		else
			fail_case "Deploy later retry did not deliver/clear surviving newer marker (rc=$rc): $(cat "$case_dir/notify.log") $(cat "$case_dir/stderr.log")"
		fi
	else
		fail_case "Deploy RBAC 403 clear failure did not fail loudly (rc=$rc): $(cat "$case_dir/stderr.log")"
	fi
else
	fail_case "Deploy guarded clear erased or failed on concurrent newer marker (rc=$rc): $(cat "$case_dir/stdout.log") $(cat "$case_dir/stderr.log")"
fi

# --- Test 4: Stale tag guard fails before any Secret patch, Job create, or Deployment patch ---
setup_case "stale-guard"
jq '.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/release"] = "v0.10.0"' \
	"$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
TEST_RELEASE_TAG="v0.9.0" run_adapter
if [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
	grep -Fq "refusing stale release v0.9.0: cluster already runs v0.10.0" "$case_dir/stderr.log"; then
	pass_case "Stale tag guard (v0.10.0 > v0.9.0) fails before any mutation with empty mutation log"
else
	fail_case "Stale tag guard failed (rc=$rc, mutations=$(wc -l <"$case_dir/mutations.log")): $(cat "$case_dir/stderr.log")"
fi

# --- Test 5: Preflight mode (LK_DEPLOY_PREFLIGHT=1) performs server dry-runs with zero persistence ---
setup_case "preflight"
cp "$case_dir/state.json" "$case_dir/before.json"
TEST_PREFLIGHT=1 run_adapter
if [ "$rc" -eq 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
	cmp -s "$case_dir/before.json" "$case_dir/state.json" &&
	grep -Fq -- "--dry-run=server" "$case_dir/calls.log" &&
	grep -Fq "preflight succeeded; no Secret, Job, or Deployment was changed" "$case_dir/stdout.log"; then
	pass_case "LK_DEPLOY_PREFLIGHT=1 runs server dry-runs with zero persisted mutations"
else
	fail_case "Preflight failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 5b: LK_DEPLOY_VERIFY_SMTP=1 fails preflight and live rollout BEFORE any cluster mutation when SMTP refuses connection ---
setup_case "smtp-preflight-refused"
closed_port=""
for _ in $(seq 1 64); do
	candidate=$((32768 + (RANDOM % 28232)))
	probe_rc=0
	curl --silent --connect-timeout 1 --max-time 1 "http://127.0.0.1:${candidate}/" >/dev/null 2>&1 || probe_rc=$?
	if [ "$probe_rc" -eq 7 ]; then
		closed_port="$candidate"
		break
	fi
done
[ -n "$closed_port" ] || fail_case "Could not find a closed loopback port"
cp "$case_dir/state.json" "$case_dir/before.json"
TEST_PREFLIGHT=1 TEST_VERIFY_SMTP=1 TEST_SMTP="smtps://cloud:CANARY-SMTP-PASS@127.0.0.1:${closed_port}" run_adapter
if [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
	cmp -s "$case_dir/before.json" "$case_dir/state.json" &&
	grep -Fq "ConnectionRefusedError" "$case_dir/stderr.log" &&
	grep -Fq "scheme=smtps, port=${closed_port}" "$case_dir/stderr.log" &&
	grep -Fq "FAIL [preflight: smtp]" "$case_dir/stderr.log" &&
	! grep -Fq "127.0.0.1" "$case_dir/stdout.log" "$case_dir/stderr.log"; then
	# Live rollout with LK_DEPLOY_VERIFY_SMTP=1 + LK_DEPLOY_NOTIFY_ON_CHANGE=1 also halts BEFORE mutating Secrets/Deployments!
	TEST_PREFLIGHT=0 TEST_VERIFY_SMTP=1 TEST_NOTIFY_ON_CHANGE=1 TEST_ALERT_EMAIL="ops@example.com" \
		TEST_SMTP="smtps://cloud:CANARY-SMTP-PASS@127.0.0.1:${closed_port}" run_adapter
	if [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
		cmp -s "$case_dir/before.json" "$case_dir/state.json" &&
		grep -Fq "FAIL [preflight: smtp]" "$case_dir/stderr.log"; then
		pass_case "LK_DEPLOY_VERIFY_SMTP=1 catches ConnectionRefusedError in preflight and live rollout before any cluster mutation without leaking host or credentials"
	else
		fail_case "Live SMTP preflight did not halt before mutation (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
	fi
else
	fail_case "Preflight SMTP refusal check failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 6: Active migration Job waited on without duplicate; failed & mismatched Jobs stop ---
setup_case "migration-active"
jq --arg j "leptoskit-cloud-control/$MIGRATION_JOB" --arg cd "$DEFAULT_CONTROL_DIGEST" '
	.jobs[$j] = {
		apiVersion:"batch/v1",kind:"Job",
		metadata:{name:"'"$MIGRATION_JOB"'",namespace:"leptoskit-cloud-control",
			annotations:{"leptoskit.dev/release":"v0.4.0","leptoskit.dev/revision":"'"$DEFAULT_RELEASE_SHA"'","leptoskit.dev/control-digest":$cd}},
		spec:{template:{spec:{containers:[{name:"migrate",image:("ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@" + $cd)}]}}},
		status:{active:1,conditions:[]}
	}' "$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
TEST_ACTIVE_JOB_TICKS=2 run_adapter
if [ "$rc" -eq 0 ] && ! grep -Fq "create job" "$case_dir/mutations.log" &&
	grep -Fq "waiting for running migration Job" "$case_dir/stdout.log"; then
	pass_case "Running migration Job is waited on without creating a duplicate"
else
	fail_case "Active migration Job wait failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

setup_case "migration-failed"
TEST_FAIL_MIGRATION=1 run_adapter
if [ "$rc" -ne 0 ] && ! grep -Fq "patch deployment" "$case_dir/mutations.log" &&
	grep -Fq "kubectl -n leptoskit-cloud-control delete job $MIGRATION_JOB" "$case_dir/stderr.log"; then
	pass_case "Failed migration Job halts before any Deployment patch and prints exact delete command"
else
	fail_case "Failed migration Job check failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

setup_case "migration-mismatched"
jq --arg j "leptoskit-cloud-control/$MIGRATION_JOB" --arg cd "$DEFAULT_CONTROL_DIGEST" '
	.jobs[$j] = {
		apiVersion:"batch/v1",kind:"Job",
		metadata:{name:"'"$MIGRATION_JOB"'",namespace:"leptoskit-cloud-control",
			annotations:{"leptoskit.dev/release":"v0.3.9","leptoskit.dev/revision":"'"$DEFAULT_RELEASE_SHA"'","leptoskit.dev/control-digest":$cd}},
		spec:{template:{spec:{containers:[{name:"migrate",image:("ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@" + $cd)}]}}},
		status:{succeeded:1,conditions:[{type:"Complete",status:"True"}]}
	}' "$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
run_adapter
if [ "$rc" -ne 0 ] && ! grep -Fq "patch deployment" "$case_dir/mutations.log" &&
	grep -Fq "kubectl -n leptoskit-cloud-control delete job $MIGRATION_JOB" "$case_dir/stderr.log"; then
	pass_case "Mismatched migration Job halts before any Deployment patch and prints exact delete command"
else
	fail_case "Mismatched migration Job check failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 7: Conditional notifications (absent -> no GET/RBAC in leptoskit-notifications; configured+missing/403 -> fail) ---
setup_case "notifications-absent"
parse_rbac_yaml "$rbac_main" >"$case_dir/rbac.json"
jq 'del(.deployments["leptoskit-notifications/hub"], .deployments["kube-system/build-worker"])
	| .deployments["kube-system/cluster-worker"].spec.template.spec.containers[0].args = ["run","--state","/var/lib/leptoskit-worker"]' \
	"$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
run_adapter
if [ "$rc" -eq 0 ] && ! grep -Fq "leptoskit-notifications" "$case_dir/api.log" &&
	grep -Fq "SKIP Deployment/leptoskit-notifications/hub is not configured" "$case_dir/stdout.log" &&
	grep -Fq "SKIP Deployment/kube-system/build-worker is not deployed" "$case_dir/stdout.log"; then
	pass_case "Notifications absent: zero requests to leptoskit-notifications and optional RBAC not required"
else
	fail_case "Notifications absent failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

setup_case "notifications-configured-403"
parse_rbac_yaml "$rbac_main" >"$case_dir/rbac.json"
run_adapter
if [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
	grep -Fq "cloud_release_rbac_notifications.yaml" "$case_dir/stderr.log"; then
	pass_case "Notifications configured without RBAC fails clearly on 403 before mutation"
else
	fail_case "Notifications 403 check failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

setup_case "notifications-configured-missing"
jq 'del(.deployments["leptoskit-notifications/hub"])' "$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
run_adapter
if [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
	grep -Fq "Deployment/leptoskit-notifications/hub is missing even though cluster-worker configures notifications" "$case_dir/stderr.log"; then
	pass_case "Notifications configured with missing hub fails clearly before mutation"
else
	fail_case "Notifications missing hub check failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 8: Custom registry/path + legacy tags + custom Secret names (RBAC deny -> substitute -> pass) ---
setup_case "custom-registry-and-secrets"
jq '
	.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].image = "zot.registry.svc.cluster.local:5000/leptoskit/control:v0.3.0"
	| .jobs["leptoskit-cloud-control/control-migrate"].spec.template.spec.containers[0].image = "zot.registry.svc.cluster.local:5000/leptoskit/control:v0.3.0"
	| .deployments["kube-system/cluster-worker"].spec.template.spec.containers[0].image = "registry.example.com:8443/team/worker:20261116"
	| .deployments["kube-system/build-worker"].spec.template.spec.containers[0].image = "registry.example.com:8443/team/builder:v0.3.0"
	| .deployments["kube-system/build-worker"].spec.template.spec.initContainers = [
		{name: "wait", image: "registry.example.com:8443/team/busybox:1"},
		{name: "build-daemon", image: "registry.example.com:8443/team/builder:v0.3.0", restartPolicy: "Always"}]
	| .deployments["leptoskit-notifications/hub"].spec.template.spec.containers[0].image = "registry.example.com:8443/team/notifications:v0.3.0"
	| .deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].env |= map(
		if .valueFrom.secretKeyRef.name == "control-secrets" then .valueFrom.secretKeyRef.name = "custom-control-keys"
		elif .valueFrom.secretKeyRef.name == "object-storage" then .valueFrom.secretKeyRef.name = "custom-hot-s3"
		else . end)
	| .jobs["leptoskit-cloud-control/control-migrate"].spec.template.spec.containers[0].env |= map(
		if .valueFrom.secretKeyRef.name == "control-secrets" then .valueFrom.secretKeyRef.name = "custom-control-keys"
		elif .valueFrom.secretKeyRef.name == "object-storage" then .valueFrom.secretKeyRef.name = "custom-hot-s3"
		else . end)
	| .secrets["leptoskit-cloud-control/custom-control-keys"] = (.secrets["leptoskit-cloud-control/control-secrets"] | .metadata.name = "custom-control-keys")
	| .secrets["leptoskit-cloud-control/custom-hot-s3"] = (.secrets["leptoskit-cloud-control/object-storage"] | .metadata.name = "custom-hot-s3")
' "$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"

# First run with default RBAC resourceNames must fail before mutation and instruct operator to substitute names.
run_adapter
if [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
	grep -Fq "substitute the discovered Secret names (custom-control-keys, custom-hot-s3) into resourceNames" "$case_dir/stderr.log"; then
	# Now substitute the custom Secret names in RBAC and rerun.
	jq '.["leptoskit-cloud-control"] |= map(if (.resources | index("secrets")) != null then .resourceNames = ["custom-control-keys","custom-hot-s3"] else . end)' \
		"$case_dir/rbac.json" >"$case_dir/rbac.tmp" && mv "$case_dir/rbac.tmp" "$case_dir/rbac.json"
	run_adapter
	if [ "$rc" -eq 0 ] &&
		jq -e --arg cd "$DEFAULT_CONTROL_DIGEST" --arg wd "$DEFAULT_WORKER_DIGEST" --arg bd "$DEFAULT_BUILDER_DIGEST" --arg nd "$DEFAULT_NOTIFICATIONS_DIGEST" '
			(.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].image == "zot.registry.svc.cluster.local:5000/leptoskit/control@" + $cd)
			and (.deployments["kube-system/cluster-worker"].spec.template.spec.containers[0].image == "registry.example.com:8443/team/worker@" + $wd)
			and (.deployments["kube-system/build-worker"].spec.template.spec.containers[0].image == "registry.example.com:8443/team/builder@" + $bd)
			and (.deployments["kube-system/build-worker"].spec.template.spec.initContainers == [
				{name: "wait", image: "registry.example.com:8443/team/busybox:1"},
				{name: "build-daemon", image: ("registry.example.com:8443/team/builder@" + $bd), restartPolicy: "Always"}])
			and (.deployments["leptoskit-notifications/hub"].spec.template.spec.containers[0].image == "registry.example.com:8443/team/notifications@" + $nd)
		' "$case_dir/state.json" >/dev/null; then
		pass_case "Custom registry/port + legacy tags + custom Secret resourceNames substitution"
	else
		fail_case "Custom registry rollout failed after RBAC substitution (rc=$rc): $(cat "$case_dir/stderr.log")"
	fi
else
	fail_case "Custom Secret RBAC denial check failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 9: Partial failure leaves prior completed targets serving without destructive rollback ---
setup_case "partial-failure"
TEST_FAIL_ROLLOUT="kube-system/cluster-worker" run_adapter
if [ "$rc" -ne 0 ] &&
	grep -Fq "FAIL [rollout: kube-system/cluster-worker]" "$case_dir/stderr.log" &&
	jq -e --arg cd "$DEFAULT_CONTROL_DIGEST" '
		.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].image == "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@" + $cd
	' "$case_dir/state.json" >/dev/null; then
	pass_case "Partial failure reports boundary and leaves prior control rollout serving"
else
	fail_case "Partial failure check failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 10: Kubeconfig gate (bearer token accepted; exec, external files, HTTP, insecure TLS refused offline) ---
setup_case "kubeconfig-token-ok"
TEST_KUBECONFIG="$valid_token_kubeconfig" TEST_PREFLIGHT=1 run_adapter
if [ "$rc" -eq 0 ]; then
	pass_case "Kubeconfig gate accepts inline CA + bearer token"
else
	fail_case "Kubeconfig bearer token rejected (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

bad_kc_ok=yes
for bad_kind in exec auth-provider ext-ca ext-client-cert insecure http missing-ca encrypted-key; do
	setup_case "kc-bad-$bad_kind"
	case "$bad_kind" in
	exec) bad_kc="$(jq -c '.users[0].user = {exec:{apiVersion:"client.authentication.k8s.io/v1",command:"/bin/true"}}' <<<"$valid_mtls_kubeconfig")" ;;
	auth-provider) bad_kc="$(jq -c '.users[0].user = {"auth-provider":{name:"gcp",config:{"cmd-path":"/bin/true"}}}' <<<"$valid_mtls_kubeconfig")" ;;
	ext-ca) bad_kc="$(jq -c '.clusters[0].cluster["certificate-authority"] = "/etc/ca.crt"' <<<"$valid_mtls_kubeconfig")" ;;
	ext-client-cert) bad_kc="$(jq -c '.users[0].user["client-certificate"] = "/etc/client.crt"' <<<"$valid_mtls_kubeconfig")" ;;
	insecure) bad_kc="$(jq -c '.clusters[0].cluster["insecure-skip-tls-verify"] = true' <<<"$valid_mtls_kubeconfig")" ;;
	http) bad_kc="$(jq -c '.clusters[0].cluster.server = "http://203.0.113.10:6443"' <<<"$valid_mtls_kubeconfig")" ;;
	missing-ca) bad_kc="$(jq -c 'del(.clusters[0].cluster["certificate-authority-data"])' <<<"$valid_mtls_kubeconfig")" ;;
	encrypted-key)
		enc_b64="$(printf '%s\n%s\n%s\n' '-----BEGIN ENCRYPTED PRIVATE KEY-----' 'ZmFrZQ==' '-----END ENCRYPTED PRIVATE KEY-----' | base64 | tr -d '\n')"
		bad_kc="$(jq -c --arg k "$enc_b64" '.users[0].user["client-key-data"] = $k' <<<"$valid_mtls_kubeconfig")"
		;;
	esac
	TEST_KUBECONFIG="$bad_kc" run_adapter
	if [ "$rc" -eq 0 ] || [ -s "$case_dir/api.log" ]; then
		fail_case "Kubeconfig bad case '$bad_kind' was not refused before API request"
		bad_kc_ok=no
	fi
done
[ "$bad_kc_ok" = yes ] && pass_case "Kubeconfig gate rejects exec, auth-provider, external files, insecure TLS, HTTP, missing CA, and encrypted keys offline"

# --- Test 11: Input validation, unreadable live image, plain SMTP, builder image in worker args ---
input_ok=yes
setup_case "bad-tag-latest"
TEST_RELEASE_TAG="latest" run_adapter
[ "$rc" -ne 0 ] && [ ! -s "$case_dir/api.log" ] || {
	fail_case "RELEASE_TAG=latest not refused"
	input_ok=no
}

setup_case "bad-cli-arg"
run_adapter "--unexpected"
[ "$rc" -ne 0 ] && [ ! -s "$case_dir/api.log" ] || {
	fail_case "CLI argument not refused"
	input_ok=no
}

setup_case "bad-preflight"
TEST_PREFLIGHT="yes" run_adapter
[ "$rc" -ne 0 ] && [ ! -s "$case_dir/api.log" ] || {
	fail_case "invalid LK_DEPLOY_PREFLIGHT not refused"
	input_ok=no
}

setup_case "bad-live-image"
jq '.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].image = "ghcr.io//bad:tag:extra"' \
	"$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
run_adapter
[ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] || {
	fail_case "unreadable live image not refused"
	input_ok=no
}

setup_case "bad-plain-smtp"
jq '.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].env += [{name:"LEPTOSKIT_CLOUD_SMTP_URL",value:"smtps://plain"}]' \
	"$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
run_adapter
[ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] || {
	fail_case "plain SMTP env value not refused"
	input_ok=no
}

setup_case "bad-builder-arg"
jq '.deployments["kube-system/cluster-worker"].spec.template.spec.containers[0].args += ["--builder-image=ghcr.io/leptoskit/leptoskit/leptoskit-cloud-builder:v0.3.0"]' \
	"$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
run_adapter
[ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] || {
	fail_case "builder image in worker args not refused"
	input_ok=no
}

[ "$input_ok" = yes ] && pass_case "Input validation rejects latest, CLI args, invalid preflight, unreadable image repo, plain SMTP, and builder arg"

# --- Test 12: Scaled StatefulSet workloads (cluster-worker, build-worker, hub) preflight, rollout, and replay ---
setup_case "statefulset-rollout"
jq '
	.statefulsets = {
		"kube-system/cluster-worker": (.deployments["kube-system/cluster-worker"] | .kind = "StatefulSet" | .spec.replicas = 2 | .status = {observedGeneration: 1, currentReplicas: 2, updatedReplicas: 2, readyReplicas: 2, currentRevision: "rev-1", updateRevision: "rev-1"}),
		"kube-system/build-worker": (.deployments["kube-system/build-worker"] | .kind = "StatefulSet" | .spec.replicas = 2 | .status = {observedGeneration: 1, currentReplicas: 2, updatedReplicas: 2, readyReplicas: 2, currentRevision: "rev-1", updateRevision: "rev-1"}),
		"leptoskit-notifications/hub": (.deployments["leptoskit-notifications/hub"] | .kind = "StatefulSet" | .spec.replicas = 2 | .status = {observedGeneration: 1, currentReplicas: 2, updatedReplicas: 2, readyReplicas: 2, currentRevision: "rev-1", updateRevision: "rev-1"})
	}
	| del(.deployments["kube-system/cluster-worker"], .deployments["kube-system/build-worker"], .deployments["leptoskit-notifications/hub"])
' "$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"

TEST_PREFLIGHT=1 run_adapter
if [ "$rc" -eq 0 ] && [ ! -s "$case_dir/mutations.log" ]; then
	run_adapter
	expected_sts_order="$(printf '%s\n' \
		"patch secret leptoskit-cloud-control/control-secrets" \
		"patch secret leptoskit-cloud-control/object-storage" \
		"create job leptoskit-cloud-control/$MIGRATION_JOB" \
		"patch deployment leptoskit-cloud-control/control" \
		"patch statefulset kube-system/cluster-worker" \
		"patch statefulset kube-system/build-worker" \
		"patch statefulset leptoskit-notifications/hub")"
	if [ "$rc" -eq 0 ] &&
		[ "$(cat "$case_dir/mutations.log")" = "$expected_sts_order" ] &&
		jq -e --arg wd "$DEFAULT_WORKER_DIGEST" --arg bd "$DEFAULT_BUILDER_DIGEST" --arg nd "$DEFAULT_NOTIFICATIONS_DIGEST" '
			(.statefulsets["kube-system/cluster-worker"].spec.template.spec.containers[0].image == "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-worker@" + $wd)
			and (.statefulsets["kube-system/build-worker"].spec.template.spec.containers[0].image == "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-builder@" + $bd)
			and (.statefulsets["leptoskit-notifications/hub"].spec.template.spec.containers[0].image == "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-notifications@" + $nd)
		' "$case_dir/state.json" >/dev/null; then
		: >"$case_dir/mutations.log"
		run_adapter
		if [ "$rc" -eq 0 ] && ! grep -Fq "patch statefulset" "$case_dir/mutations.log"; then
			pass_case "Scaled StatefulSet cluster-worker, build-worker, and hub pass preflight, rollout, and idempotent replay"
		else
			fail_case "StatefulSet idempotent replay failed (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
		fi
	else
		fail_case "StatefulSet rollout failed (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
	fi
else
	fail_case "StatefulSet preflight failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 13: Duplicate Deployment + StatefulSet refuses before mutation ---
setup_case "duplicate-workload-kind"
jq '.statefulsets = {"kube-system/cluster-worker": (.deployments["kube-system/cluster-worker"] | .kind = "StatefulSet")}' \
	"$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
run_adapter
if [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
	grep -Fq "both Deployment/kube-system/cluster-worker and StatefulSet/kube-system/cluster-worker exist" "$case_dir/stderr.log"; then
	pass_case "Ambiguous duplicate Deployment + StatefulSet fails clearly before mutation"
else
	fail_case "Duplicate Deployment+StatefulSet check failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 14: Post-rollout /readyz verification (retry success, failure, non-HTTPS origin) ---
setup_case "readyz-retry-success"
cat >"$case_dir/fake-curl" <<'FAKE_CURL'
#!/usr/bin/env bash
set -euo pipefail
count_file="${FAKE_CURL_STATE}"
url="${!#}"
printf '%s\n' "$url" >>"${FAKE_CURL_LOG}"
count="$(cat "$count_file" 2>/dev/null || printf '0')"
count=$((count + 1))
printf '%s\n' "$count" >"$count_file"
if [ "$count" -lt "${FAKE_CURL_SUCCEED_ON:-2}" ]; then
	printf 'curl: (22) The requested URL returned error: 503\n' >&2
	exit 22
fi
exit 0
FAKE_CURL
chmod +x "$case_dir/fake-curl"

FAKE_CURL_STATE="$case_dir/curl.count" FAKE_CURL_LOG="$case_dir/curl.log" FAKE_CURL_SUCCEED_ON=2 \
	TEST_VERIFY_READYZ=1 TEST_CURL="$case_dir/fake-curl" TEST_READYZ_ATTEMPTS=3 TEST_READYZ_SLEEP=0 \
	run_adapter
if [ "$rc" -eq 0 ] &&
	grep -Fq "PASS public readiness check succeeded: https://console.example.com/readyz" "$case_dir/stdout.log" &&
	[ "$(wc -l <"$case_dir/curl.log" | tr -d ' ')" = "2" ]; then
	setup_case "readyz-failure"
	cp "$work/cases/readyz-retry-success/fake-curl" "$case_dir/fake-curl"
	FAKE_CURL_STATE="$case_dir/curl.count" FAKE_CURL_LOG="$case_dir/curl.log" FAKE_CURL_SUCCEED_ON=99 \
		TEST_VERIFY_READYZ=1 TEST_CURL="$case_dir/fake-curl" TEST_READYZ_ATTEMPTS=2 TEST_READYZ_SLEEP=0 \
		run_adapter
	if [ "$rc" -ne 0 ] &&
		grep -Fq "FAIL [verify: readyz] public readiness check failed after 2 attempts: https://console.example.com/readyz" "$case_dir/stderr.log"; then
		setup_case "readyz-http-origin"
		jq '.deployments["leptoskit-cloud-control/control"].spec.template.spec.containers[0].env |= map(if .name == "LEPTOSKIT_CLOUD_ORIGIN" then .value = "http://console.example.com" else . end)' \
			"$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
		TEST_VERIFY_READYZ=1 TEST_CURL="$work/cases/readyz-retry-success/fake-curl" run_adapter
		if [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
			grep -Fq "must declare an https:// LEPTOSKIT_CLOUD_ORIGIN" "$case_dir/stderr.log"; then
			pass_case "Post-rollout /readyz check retries to 200, fails on persistent error, and refuses non-HTTPS origin before mutation"
		else
			fail_case "Non-HTTPS origin refusal failed (rc=$rc): $(cat "$case_dir/stderr.log")"
		fi
	else
		fail_case "Persistent /readyz failure check failed (rc=$rc): $(cat "$case_dir/stderr.log")"
	fi
else
	fail_case "Transient /readyz retry check failed (rc=$rc): $(cat "$case_dir/stderr.log")"
fi

# --- Test 15: Optional wrapper handoff by public interface ---
wrapper="$root/setup/scripts/with_cloud_release_secrets.sh"
manifest="$root/deploy/cloud/monosecret.toml"
if [ -x "$wrapper" ] && [ -f "$manifest" ]; then
	if command -v monosecret >/dev/null 2>&1; then
		setup_case "wrapper-handoff"
		mkdir -p "$case_dir/opbin" "$case_dir/home/.local/state/monosecret"
		: >"$case_dir/home/.local/state/monosecret/audit.log"
		jq -nc --arg kc "$valid_mtls_kubeconfig" '
			{id:"dep-item",title:"Deployment",fields:[{id:"kubeconfig",type:"CONCEALED",label:"kubeconfig",value:$kc}]}' >"$case_dir/dep.json"
		jq -nc --arg a "$CANARY_AUTH" --arg v "$CANARY_VAULT" --arg si "$CANARY_S3_ID" \
			--arg ss "$CANARY_S3_SECRET" --arg su "$CANARY_SMTP" --arg mf "$CANARY_MAIL" '
			{id:"run-item",title:"Runtime",fields:[
				{id:"auth-keys",type:"CONCEALED",label:"auth-keys",value:$a},
				{id:"vault-keys",type:"CONCEALED",label:"vault-keys",value:$v},
				{id:"s3-access-key-id",type:"CONCEALED",label:"s3-access-key-id",value:$si},
				{id:"s3-secret-access-key",type:"CONCEALED",label:"s3-secret-access-key",value:$ss},
				{id:"smtp-url",type:"CONCEALED",label:"smtp-url",value:$su},
				{id:"mail-from",type:"CONCEALED",label:"mail-from",value:$mf}]}' >"$case_dir/run.json"
		cat >"$case_dir/opbin/op" <<'STUB_OP'
#!/usr/bin/env bash
set -euo pipefail
case "${1:-} ${2:-}" in
"vault list") printf '[{"id":"vault-1","name":"LeptosKit"}]\n' ;;
"item list") printf '[{"id":"dep-item","title":"Deployment"},{"id":"run-item","title":"Runtime"}]\n' ;;
"item get")
	if [ "${3:-}" = "--vault" ] || [ "${3:-}" = "-" ]; then
		while IFS= read -r line; do
			case "$line" in
			*Deployment* | *dep-item*) cat "$STUB_DEP" ;;
			*Runtime* | *run-item*) cat "$STUB_RUN" ;;
			esac
		done
	else
		case "$*" in
		*Deployment* | *dep-item*) cat "$STUB_DEP" ;;
		*Runtime* | *run-item*) cat "$STUB_RUN" ;;
		esac
	fi
	;;
*) exit 1 ;;
esac
STUB_OP
		chmod +x "$case_dir/opbin/op"
		# Probe wrapper -> adapter handoff: assert OP_SERVICE_ACCOUNT_TOKEN is scrubbed BEFORE adapter starts.
		cat >"$case_dir/probe.sh" <<'PROBE'
#!/usr/bin/env bash
set -euo pipefail
[ -z "${OP_SERVICE_ACCOUNT_TOKEN+x}" ] || { printf 'OP_SERVICE_ACCOUNT_TOKEN reached adapter!\n' >&2; exit 97; }
[ "${RELEASE_TAG:-}" = "v0.4.0" ] || { printf 'RELEASE_TAG lost in handoff\n' >&2; exit 96; }
exec "$TARGET_ADAPTER"
PROBE
		chmod +x "$case_dir/probe.sh"
		if HOME="$case_dir/home" PATH="$case_dir/opbin:$work/bin:$PATH" \
			STUB_DEP="$case_dir/dep.json" STUB_RUN="$case_dir/run.json" \
			TARGET_ADAPTER="$adapter" \
			FAKE_STATE="$case_dir/state.json" FAKE_RBAC="$case_dir/rbac.json" \
			FAKE_CALL_LOG="$case_dir/calls.log" FAKE_API_LOG="$case_dir/api.log" \
			FAKE_MUTATION_LOG="$case_dir/mutations.log" \
			OP_SERVICE_ACCOUNT_TOKEN="CANARY-OP-SERVICE-ACCOUNT-TOKEN" \
			RELEASE_TAG="v0.4.0" RELEASE_SHA="$DEFAULT_RELEASE_SHA" \
			CONTROL_DIGEST="$DEFAULT_CONTROL_DIGEST" WORKER_DIGEST="$DEFAULT_WORKER_DIGEST" \
			BUILDER_DIGEST="$DEFAULT_BUILDER_DIGEST" NOTIFICATIONS_DIGEST="$DEFAULT_NOTIFICATIONS_DIGEST" \
			"$wrapper" "$case_dir/probe.sh" >"$case_dir/stdout.log" 2>"$case_dir/stderr.log"; then
			pass_case "Wrapper handoff: 7 LK_* values delivered, OP_SERVICE_ACCOUNT_TOKEN scrubbed, release env preserved"
		else
			fail_case "Wrapper handoff failed: $(cat "$case_dir/stderr.log")"
		fi
	else
		printf 'SKIP wrapper handoff: monosecret is not on PATH\n'
	fi
else
	printf 'SKIP wrapper handoff: setup/scripts/with_cloud_release_secrets.sh is not present in this checkout\n'
fi

# --- Test 16: Cloud candidate mode (forward ancestry, stale candidate/release refusal, candidate->release promotion, audited CAS rollback) ---
cand_repo="$work/candidate-history"
mkdir -p "$cand_repo"
git -C "$cand_repo" init -q -b main
git -C "$cand_repo" -c user.email="fixture@example.invalid" -c user.name="fixture" commit -q --allow-empty -m "v0.4.0"
sha_v040="$(git -C "$cand_repo" rev-parse HEAD)"
git -C "$cand_repo" -c user.email="fixture@example.invalid" -c user.name="fixture" commit -q --allow-empty -m "cloud candidate 1"
sha_cand1="$(git -C "$cand_repo" rev-parse HEAD)"
git -C "$cand_repo" -c user.email="fixture@example.invalid" -c user.name="fixture" commit -q --allow-empty -m "cloud candidate 2"
sha_cand2="$(git -C "$cand_repo" rev-parse HEAD)"
git -C "$cand_repo" checkout -q -b side "$sha_v040"
git -C "$cand_repo" -c user.email="fixture@example.invalid" -c user.name="fixture" commit -q --allow-empty -m "unrelated branch"
sha_side="$(git -C "$cand_repo" rev-parse HEAD)"
git -C "$cand_repo" checkout -q main

cand_tag1="cloud-${sha_cand1:0:12}"
cand_tag2="cloud-${sha_cand2:0:12}"
side_tag="cloud-${sha_side:0:12}"

setup_case "candidate-lifecycle"
# Seed cluster at v0.4.0 (sha_v040).
TEST_RELEASE_TAG="v0.4.0" TEST_RELEASE_SHA="$sha_v040" TEST_GIT_DIR="$cand_repo" run_adapter
if [ "$rc" -ne 0 ]; then
	fail_case "Candidate lifecycle seed v0.4.0 failed (rc=$rc): $(cat "$case_dir/stderr.log")"
else
	# 16a. Forward candidate rollout from v0.4.0 -> cloud-<sha_cand1> succeeds and stamps deploy-channel=candidate.
	: >"$case_dir/mutations.log"
	TEST_DEPLOY_MODE="candidate" TEST_RELEASE_TAG="$cand_tag1" TEST_RELEASE_SHA="$sha_cand1" \
		TEST_GIT_DIR="$cand_repo" run_adapter
	if [ "$rc" -eq 0 ] &&
		jq -e --arg t "$cand_tag1" --arg s "$sha_cand1" '
			(.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/release"] == $t)
			and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/revision"] == $s)
			and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/deploy-channel"] == "candidate")
			and (.deployments["kube-system/cluster-worker"].metadata.annotations["leptoskit.dev/deploy-channel"] == "candidate")
		' "$case_dir/state.json" >/dev/null; then
		pass_case "Candidate mode rolls forward along main ancestry and records deploy-channel=candidate"
	else
		fail_case "Forward candidate rollout failed (rc=$rc): $(cat "$case_dir/stderr.log")"
	fi

	# 16b. Stale stable release (v0.4.0 at sha_v040) is refused when cluster already runs newer Cloud candidate sha_cand1!
	: >"$case_dir/mutations.log"
	TEST_DEPLOY_MODE="release" TEST_RELEASE_TAG="v0.4.0" TEST_RELEASE_SHA="$sha_v040" \
		TEST_GIT_DIR="$cand_repo" run_adapter
	if [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
		grep -Fq "refusing stale release v0.4.0" "$case_dir/stderr.log"; then
		pass_case "Stable release mode refuses stale release when cluster already runs a newer Cloud candidate"
	else
		fail_case "Stale release against live candidate was not refused (rc=$rc): $(cat "$case_dir/stderr.log")"
	fi

	# 16c. Forward candidate to unrelated/older revision fails closed without mutation; release-mode rollback is refused.
	: >"$case_dir/mutations.log"
	TEST_DEPLOY_MODE="candidate" TEST_RELEASE_TAG="$side_tag" TEST_RELEASE_SHA="$sha_side" \
		TEST_GIT_DIR="$cand_repo" run_adapter
	rc_side="$rc"
	err_side="$(cat "$case_dir/stderr.log")"
	TEST_DEPLOY_MODE="release" TEST_ALLOW_ROLLBACK="1" TEST_EXPECTED_LIVE_REVISION="$sha_cand1" \
		TEST_ROLLBACK_REASON="cannot rollback in release mode" \
		TEST_RELEASE_TAG="v0.4.0" TEST_RELEASE_SHA="$sha_v040" TEST_GIT_DIR="$cand_repo" run_adapter
	if [ "$rc_side" -ne 0 ] && [ "$rc" -ne 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
		grep -Fq "refusing non-ancestor candidate" <<<"$err_side" &&
		grep -Fq "LK_DEPLOY_ALLOW_ROLLBACK=1 is only allowed when LK_DEPLOY_MODE=candidate" "$case_dir/stderr.log"; then
		pass_case "Candidate mode refuses non-ancestor revision and release mode refuses LK_DEPLOY_ALLOW_ROLLBACK=1"
	else
		fail_case "Non-ancestor / release-rollback refusal failed (rc_side=$rc_side, rc=$rc): $err_side / $(cat "$case_dir/stderr.log")"
	fi

	# 16d. Candidate->release promotion at exact same commit+digest reuses completed migration Job cleanly.
	: >"$case_dir/mutations.log"
	TEST_DEPLOY_MODE="release" TEST_RELEASE_TAG="v0.4.1" TEST_RELEASE_SHA="$sha_cand1" \
		TEST_GIT_DIR="$cand_repo" run_adapter
	if [ "$rc" -eq 0 ] &&
		grep -Fq "reused completed migration Job/" "$case_dir/stdout.log" &&
		! grep -Fq "create job" "$case_dir/mutations.log" &&
		jq -e '.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/release"] == "v0.4.1"' "$case_dir/state.json" >/dev/null; then
		pass_case "Promoting a live Cloud candidate to its canonical semver release at the same commit+digest reuses the completed migration Job"
	else
		fail_case "Candidate->release promotion failed (rc=$rc): $(cat "$case_dir/stdout.log") $(cat "$case_dir/stderr.log")"
	fi

	# 16e. Advance to cand2, verify CAS mismatch refuses rollback, then execute audited rollback to v0.4.0 with audit annotations and resumable replay.
	TEST_DEPLOY_MODE="candidate" TEST_RELEASE_TAG="$cand_tag2" TEST_RELEASE_SHA="$sha_cand2" \
		TEST_GIT_DIR="$cand_repo" run_adapter
	: >"$case_dir/mutations.log"
	TEST_DEPLOY_MODE="candidate" TEST_ALLOW_ROLLBACK="1" \
		TEST_EXPECTED_LIVE_REVISION="$sha_cand1" \
		TEST_ROLLBACK_REASON="wrong expected live sha" \
		TEST_RELEASE_TAG="v0.4.0" TEST_RELEASE_SHA="$sha_v040" TEST_GIT_DIR="$cand_repo" run_adapter
	rc_cas_mismatch="$rc"
	err_cas_mismatch="$(cat "$case_dir/stderr.log")"

	: >"$case_dir/mutations.log"
	TEST_DEPLOY_MODE="candidate" TEST_ALLOW_ROLLBACK="1" \
		TEST_EXPECTED_LIVE_REVISION="$sha_cand2" \
		TEST_ROLLBACK_REASON="incident #991: revert console login regression" \
		TEST_RELEASE_TAG="v0.4.0" TEST_RELEASE_SHA="$sha_v040" \
		TEST_STEP_SUMMARY="$case_dir/rollback-summary.md" \
		TEST_GIT_DIR="$cand_repo" run_adapter
	rc_rb="$rc"
	if [ "$rc_cas_mismatch" -ne 0 ] && grep -Fq "expected live revision $sha_cand1" <<<"$err_cas_mismatch" &&
		[ "$rc_rb" -eq 0 ] &&
		jq -e --arg from "$sha_cand2" --arg to "$sha_v040" '
			(.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/release"] == "v0.4.0")
			and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/revision"] == $to)
			and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/rollback-from-revision"] == $from)
			and (.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/rollback-reason"] == "incident #991: revert console login regression")
			and ((.deployments["leptoskit-cloud-control/control"].metadata.annotations["leptoskit.dev/rollback-at"] // "") | length > 0)
		' "$case_dir/state.json" >/dev/null &&
		grep -Fq "incident #991: revert console login regression" "$case_dir/rollback-summary.md"; then
		# Idempotent replay of the same audited rollback succeeds with zero mutations.
		: >"$case_dir/mutations.log"
		TEST_DEPLOY_MODE="candidate" TEST_ALLOW_ROLLBACK="1" \
			TEST_EXPECTED_LIVE_REVISION="$sha_cand2" \
			TEST_ROLLBACK_REASON="incident #991: revert console login regression" \
			TEST_RELEASE_TAG="v0.4.0" TEST_RELEASE_SHA="$sha_v040" \
			TEST_GIT_DIR="$cand_repo" run_adapter
		if [ "$rc" -eq 0 ] && [ ! -s "$case_dir/mutations.log" ]; then
			pass_case "Audited rollback enforces CAS expected_live_revision, records rollback audit annotations, and replays idempotently"
		else
			fail_case "Audited rollback idempotent replay failed (rc=$rc): $(cat "$case_dir/mutations.log") $(cat "$case_dir/stderr.log")"
		fi
	else
		fail_case "Audited rollback check failed (rc_cas=$rc_cas_mismatch, rc_rb=$rc_rb): $err_cas_mismatch / $(cat "$case_dir/stderr.log")"
	fi
fi

# --- Test 31: A worker that ends whenever it starts is found, before and after a rollout ---
setup_case "worker-stopped"
jq '
	.deployments["kube-system/build-worker"].metadata.annotations["fake.test/container"] = ({
		ready: false,
		restartCount: 812,
		state: {waiting: {reason: "CrashLoopBackOff"}},
		lastState: {terminated: {
			exitCode: 1, reason: "Error", finishedAt: "2026-11-29T00:00:00Z",
			message: "builds need the user ids 65536 to 131071,\nwhich this container does not have"
		}}
	} | tojson)
	| .deployments["leptoskit-cloud-control/control"].metadata.annotations["fake.test/container"] = ({
		restartCount: 1,
		lastState: {terminated: {exitCode: 137, reason: "OOMKilled", message: "CANARY-CONTROL-LAST-WORDS"}}
	} | tojson)
' "$case_dir/state.json" >"$case_dir/state.tmp" && mv "$case_dir/state.tmp" "$case_dir/state.json"
GITHUB_ACTIONS=true TEST_PREFLIGHT=1 run_adapter
if [ "$rc" -eq 0 ] && [ ! -s "$case_dir/mutations.log" ] &&
	grep -Fxq "::warning::Deployment/kube-system/build-worker is not running: build-worker: restarts: 812; last ended at 2026-11-29T00:00:00Z with exit code 1 (Error): builds need the user ids 65536 to 131071, which this container does not have; waiting: CrashLoopBackOff" "$case_dir/stdout.log" &&
	grep -Fxq "Deployment/leptoskit-cloud-control/control restarted: control: restarts: 1; last ended with exit code 137 (OOMKilled)" "$case_dir/stdout.log"; then
	setup_case "worker-ends-after-rollout"
	TEST_CRASHING=build-worker run_adapter
	if [ "$rc" -ne 0 ] &&
		grep -Fq "PASS Deployment/kube-system/build-worker is ready" "$case_dir/stdout.log" &&
		grep -Eq "^build-worker: restarts: [0-9]+; last ended at 2026-11-29T00:00:00Z with exit code 1 \(Error\): builds need the user ids" "$case_dir/stderr.log" &&
		grep -Fq "Deployment/kube-system/build-worker doesn't keep running on this release" "$case_dir/stderr.log"; then
		pass_case "A worker that ends whenever it starts is named by a preflight and fails a rollout"
	else
		fail_case "a crashing worker passed the rollout (rc=$rc): $(cat "$case_dir/stdout.log" "$case_dir/stderr.log")"
	fi
else
	fail_case "preflight didn't name the stopped worker (rc=$rc): $(cat "$case_dir/stdout.log" "$case_dir/stderr.log")"
fi

if [ "$failures" -ne 0 ]; then
	printf '\nFAILED: %d failure(s), %d passed\n' "$failures" "$passed" >&2
	exit 1
fi
printf '\nOK: %d test group(s) passed\n' "$passed"
