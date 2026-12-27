#!/usr/bin/env bash
# Rolls an existing LeptosKit Cloud installation onto one released image set.
#
# Inputs come exclusively from environment variables (never CLI arguments):
#   LK_DEPLOY_KUBECONFIG              raw kubeconfig YAML (inline CA + cert/key or token)
#   LK_RUNTIME_AUTH_KEYS              complete auth signing key ring, newest first
#   LK_RUNTIME_VAULT_KEYS             complete vault master key ring, newest first
#   LK_RUNTIME_S3_ACCESS_KEY_ID       hot object-storage access key ID
#   LK_RUNTIME_S3_SECRET_ACCESS_KEY   hot object-storage secret access key
#   LK_RUNTIME_SMTP_URL               production sign-in mail transport URL
#   LK_RUNTIME_MAIL_FROM              verified sign-in mail sender
#   RELEASE_TAG                       canonical vMAJOR.MINOR.PATCH tag (or cloud-<sha12> in candidate mode; never latest)
#   RELEASE_SHA                       40-character lowercase hex git commit SHA
#   CONTROL_DIGEST                    sha256:<64 lowercase hex>
#   WORKER_DIGEST                     sha256:<64 lowercase hex>
#   BUILDER_DIGEST                    sha256:<64 lowercase hex>
#   NOTIFICATIONS_DIGEST              sha256:<64 lowercase hex>
#   LK_DEPLOY_MODE                    optional release|candidate (default: release)
#   LK_DEPLOY_ALLOW_ROLLBACK          optional 0|1 (1 = audited CAS-guarded rollback; candidate mode only)
#   LK_DEPLOY_EXPECTED_LIVE_REVISION  required 40-hex live control revision when LK_DEPLOY_ALLOW_ROLLBACK=1
#   LK_DEPLOY_ROLLBACK_REASON         required single-line reason (<=200 chars) when LK_DEPLOY_ALLOW_ROLLBACK=1
#   LK_DEPLOY_PREFLIGHT               optional 0|1 (1 = server-side dry-run only)
#   LK_DEPLOY_VERIFY_READYZ           optional 0|1 (1 = probe https://<origin>/readyz after rollout)
#   LK_DEPLOY_VERIFY_SMTP             optional 0|1 (1 = verify TLS SMTP connectivity & auth with zero email sent during preflight, and before Secret mutation when an alert is due)
#   LK_DEPLOY_NOTIFY_ON_CHANGE        optional 0|1 (1 = send private TLS email alert when env vars change)
#   LK_DEPLOY_ALERT_EMAIL             optional recipient email (falls back to LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL)
#
# Usage:
#   setup/scripts/with_cloud_release_secrets.sh setup/scripts/deploy_cloud_release.sh
#
# Operator contract and RBAC: docs/agents/cloud-release-rollouts.md
set -euo pipefail
umask 077

readonly CONTROL_NAMESPACE="leptoskit-cloud-control"
readonly WORKER_NAMESPACE="kube-system"
readonly MIGRATION_TEMPLATE="control-migrate"
readonly MIGRATION_TIMEOUT_SECONDS=600
readonly MIGRATION_POLL_SECONDS=2
readonly ROLLOUT_TIMEOUT="300s"
readonly CURL_CMD="${CLOUD_RELEASE_CURL:-curl}"
readonly GIT_CMD="${CLOUD_RELEASE_GIT:-git}"
readonly READYZ_ATTEMPTS="${CLOUD_RELEASE_READYZ_ATTEMPTS:-12}"
readonly READYZ_SLEEP_SECONDS="${CLOUD_RELEASE_READYZ_SLEEP_SECONDS:-5}"
readonly SETTLE_SECONDS="${CLOUD_RELEASE_SETTLE_SECONDS:-20}"

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
readonly script_dir
readonly GIT_DIR="${CLOUD_RELEASE_GIT_DIR:-$script_dir/../..}"
readonly NOTIFIER_CMD="${CLOUD_RELEASE_NOTIFIER:-$script_dir/notify_cloud_secret_change.sh}"

stage="startup"
work=""

cleanup() {
	local status=$?
	[ -n "$work" ] && [ -d "$work" ] && rm -rf -- "$work"
	exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

fail() {
	printf 'FAIL [%s] %s\n' "$stage" "$*" >&2
	exit 1
}
pass() { printf 'PASS %s\n' "$*"; }
note() { printf '%s\n' "$*"; }
summary() {
	if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
		printf '%s\n' "$*" >>"$GITHUB_STEP_SUMMARY"
	fi
}

[ "$#" -eq 0 ] || fail "inputs must be supplied via environment variables, never CLI arguments"

for cmd in kubectl jq base64 tr mktemp chmod rm grep sleep date; do
	command -v "$cmd" >/dev/null 2>&1 || fail "required command not found: $cmd"
done

for name in \
	LK_DEPLOY_KUBECONFIG LK_RUNTIME_AUTH_KEYS LK_RUNTIME_VAULT_KEYS \
	LK_RUNTIME_S3_ACCESS_KEY_ID LK_RUNTIME_S3_SECRET_ACCESS_KEY \
	LK_RUNTIME_SMTP_URL LK_RUNTIME_MAIL_FROM RELEASE_TAG RELEASE_SHA \
	CONTROL_DIGEST WORKER_DIGEST BUILDER_DIGEST NOTIFICATIONS_DIGEST; do
	[ -n "${!name:-}" ] || fail "$name is required in the environment"
done

deploy_mode="${LK_DEPLOY_MODE:-release}"
case "$deploy_mode" in
release | candidate) ;;
*) fail "LK_DEPLOY_MODE must be release or candidate" ;;
esac

allow_rollback="${LK_DEPLOY_ALLOW_ROLLBACK:-0}"
case "$allow_rollback" in
0 | 1) ;;
*) fail "LK_DEPLOY_ALLOW_ROLLBACK must be 0 or 1" ;;
esac
if [ "$allow_rollback" = 1 ] && [ "$deploy_mode" != "candidate" ]; then
	fail "LK_DEPLOY_ALLOW_ROLLBACK=1 is only allowed when LK_DEPLOY_MODE=candidate"
fi

expected_live_revision="${LK_DEPLOY_EXPECTED_LIVE_REVISION:-}"
rollback_reason="${LK_DEPLOY_ROLLBACK_REASON:-}"

[[ "$RELEASE_SHA" =~ ^[0-9a-f]{40}$ ]] ||
	fail "RELEASE_SHA must be a full lowercase 40-hex git commit SHA"

if [ "$allow_rollback" = 1 ]; then
	[[ "$expected_live_revision" =~ ^[0-9a-f]{40}$ ]] ||
		fail "LK_DEPLOY_EXPECTED_LIVE_REVISION must be a full lowercase 40-hex git commit SHA when rolling back"
	[ "$expected_live_revision" != "$RELEASE_SHA" ] ||
		fail "LK_DEPLOY_EXPECTED_LIVE_REVISION must differ from RELEASE_SHA when rolling back"
	[ -n "$rollback_reason" ] ||
		fail "LK_DEPLOY_ROLLBACK_REASON is required when rolling back"
	[[ "$rollback_reason" != *$'\n'* && "$rollback_reason" != *$'\r'* && ! "$rollback_reason" =~ [[:cntrl:]] ]] ||
		fail "LK_DEPLOY_ROLLBACK_REASON must be a single line without control characters"
	[ "${#rollback_reason}" -le 200 ] ||
		fail "LK_DEPLOY_ROLLBACK_REASON must be 200 characters or fewer"
	[[ "$rollback_reason" =~ [^[:space:]] ]] ||
		fail "LK_DEPLOY_ROLLBACK_REASON must not be blank"
else
	[ -z "$expected_live_revision" ] ||
		fail "LK_DEPLOY_EXPECTED_LIVE_REVISION requires LK_DEPLOY_ALLOW_ROLLBACK=1"
	[ -z "$rollback_reason" ] ||
		fail "LK_DEPLOY_ROLLBACK_REASON requires LK_DEPLOY_ALLOW_ROLLBACK=1"
fi

case "$RELEASE_TAG" in
latest | LATEST) fail "RELEASE_TAG must name an immutable release tag, not latest" ;;
esac
if [ "$deploy_mode" = "release" ]; then
	[[ "$RELEASE_TAG" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] ||
		fail "RELEASE_TAG must be a canonical vMAJOR.MINOR.PATCH release tag"
else
	if [[ "$RELEASE_TAG" =~ ^cloud-[0-9a-f]{12}$ ]]; then
		[ "$RELEASE_TAG" = "cloud-${RELEASE_SHA:0:12}" ] ||
			fail "candidate RELEASE_TAG '$RELEASE_TAG' must match cloud-${RELEASE_SHA:0:12}"
	elif [ "$allow_rollback" = 1 ] && [[ "$RELEASE_TAG" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
		:
	else
		fail "RELEASE_TAG in candidate mode must be cloud-${RELEASE_SHA:0:12} (or canonical vMAJOR.MINOR.PATCH during audited rollback)"
	fi
fi
for digest_name in CONTROL_DIGEST WORKER_DIGEST BUILDER_DIGEST NOTIFICATIONS_DIGEST; do
	[[ "${!digest_name}" =~ ^sha256:[0-9a-f]{64}$ ]] ||
		fail "$digest_name must be a lowercase sha256:<64 hex> digest"
done

preflight="${LK_DEPLOY_PREFLIGHT:-0}"
case "$preflight" in
0 | 1) ;;
*) fail "LK_DEPLOY_PREFLIGHT must be 0 or 1" ;;
esac

verify_readyz="${LK_DEPLOY_VERIFY_READYZ:-0}"
case "$verify_readyz" in
0 | 1) ;;
*) fail "LK_DEPLOY_VERIFY_READYZ must be 0 or 1" ;;
esac
if [ "$verify_readyz" = 1 ] && [ "$preflight" = 0 ]; then
	command -v "$CURL_CMD" >/dev/null 2>&1 || fail "required command not found for /readyz check: $CURL_CMD"
	[[ "$READYZ_ATTEMPTS" =~ ^[1-9][0-9]*$ ]] || fail "CLOUD_RELEASE_READYZ_ATTEMPTS must be positive"
	[[ "$READYZ_SLEEP_SECONDS" =~ ^[0-9]+$ ]] || fail "CLOUD_RELEASE_READYZ_SLEEP_SECONDS must not be negative"
fi
[[ "$SETTLE_SECONDS" =~ ^[0-9]+$ ]] || fail "CLOUD_RELEASE_SETTLE_SECONDS must not be negative"

verify_smtp="${LK_DEPLOY_VERIFY_SMTP:-0}"
case "$verify_smtp" in
0 | 1) ;;
*) fail "LK_DEPLOY_VERIFY_SMTP must be 0 or 1" ;;
esac

notify_on_change="${LK_DEPLOY_NOTIFY_ON_CHANGE:-0}"
case "$notify_on_change" in
0 | 1) ;;
*) fail "LK_DEPLOY_NOTIFY_ON_CHANGE must be 0 or 1" ;;
esac
alert_email="${LK_DEPLOY_ALERT_EMAIL:-}"
if [ -n "$alert_email" ]; then
	alert_email_re='^[^[:space:]<>@]+@[^[:space:]<>@]+\.[^[:space:]<>@]+$'
	[[ "$alert_email" =~ $alert_email_re ]] || fail "LK_DEPLOY_ALERT_EMAIL must be a bare email address"
fi
if [ "$verify_smtp" = 1 ] || { [ "$notify_on_change" = 1 ] && [ "$preflight" = 0 ]; }; then
	[ -x "$NOTIFIER_CMD" ] || fail "secret change notifier is not executable: $NOTIFIER_CMD"
fi

# Capture secret values into shell variables, then scrub the environment so no
# kubectl child inherits credentials or OP_SERVICE_ACCOUNT_TOKEN.
auth_keys="$LK_RUNTIME_AUTH_KEYS"
vault_keys="$LK_RUNTIME_VAULT_KEYS"
s3_access_key="$LK_RUNTIME_S3_ACCESS_KEY_ID"
s3_secret_key="$LK_RUNTIME_S3_SECRET_ACCESS_KEY"
smtp_url="$LK_RUNTIME_SMTP_URL"
mail_from="$LK_RUNTIME_MAIL_FROM"
unset LK_RUNTIME_AUTH_KEYS LK_RUNTIME_VAULT_KEYS \
	LK_RUNTIME_S3_ACCESS_KEY_ID LK_RUNTIME_S3_SECRET_ACCESS_KEY \
	LK_RUNTIME_SMTP_URL LK_RUNTIME_MAIL_FROM OP_SERVICE_ACCOUNT_TOKEN

for secret_var in auth_keys vault_keys s3_access_key s3_secret_key smtp_url mail_from; do
	val="${!secret_var}"
	[[ "$val" != *$'\n'* && "$val" != *$'\r'* ]] || fail "$secret_var must be a single line"
done

work="$(mktemp -d "${TMPDIR:-/tmp}/leptoskit-cloud-release.XXXXXXXX")" || fail "could not create temp dir"
chmod 700 "$work"

stage="kubeconfig"
kubeconfig="$work/kubeconfig"
printf '%s\n' "$LK_DEPLOY_KUBECONFIG" >"$kubeconfig" || fail "could not write kubeconfig"
chmod 600 "$kubeconfig"
unset LK_DEPLOY_KUBECONFIG
[ -s "$kubeconfig" ] || fail "LK_DEPLOY_KUBECONFIG is empty"
export KUBECONFIG="$kubeconfig"

decode_kubeconfig_b64() {
	local normalized="$1" section="$2" field="$3" dest="$4" label="$5"
	jq -r --arg s "$section" --arg f "$field" '
		.["current-context"] as $cur
		| (.contexts[] | select(.name == $cur) | .context[$s]) as $name
		| (.[$s + "s"][] | select(.name == $name) | .[$s][$f])
	' "$normalized" | tr -d ' \t\r\n' | base64 -d >"$dest" 2>/dev/null ||
		fail "$label is not valid base64"
	chmod 600 "$dest"
}

validate_kubeconfig() {
	local normalized="$work/kubeconfig.json" auth_mode
	kubectl config view --raw -o json >"$normalized" 2>"$work/kubeconfig-read.err" ||
		fail "kubectl could not parse LK_DEPLOY_KUBECONFIG; no cluster was contacted"
	chmod 600 "$normalized"

	if ! auth_mode="$(
		jq -er '
			def non_empty: (type == "string") and (gsub("[[:space:]]"; "") | length > 0);
			def named_map($arr; $field; $label):
				if ($arr | type) != "array" or ($arr | length) == 0 then error($label + " must be a non-empty array") else . end
				| reduce $arr[] as $i ({};
					if ($i | type) != "object" or (($i.name | non_empty) | not) or (($i[$field] | type) != "object") then error($label + " contains an invalid entry")
					elif has($i.name) then error($label + " contains duplicate name: " + $i.name)
					else . + {($i.name): $i[$field]} end);
			if .kind != "Config" then error("kubeconfig kind must be Config") else . end
			| named_map(.clusters; "cluster"; "clusters") as $clusters
			| named_map(.users; "user"; "users") as $users
			| named_map(.contexts; "context"; "contexts") as $contexts
			| (reduce ($clusters | to_entries[]) as $c (null;
				if ($c.value["certificate-authority"] // "") != "" then error("cluster " + $c.key + " uses external certificate-authority file")
				elif $c.value["insecure-skip-tls-verify"] == true then error("cluster " + $c.key + " sets insecure-skip-tls-verify: true")
				elif (($c.value.server | non_empty) | not) or (($c.value.server | test("^[Hh][Tt][Tt][Pp][Ss]://[^/@[:space:]]+(/|$)")) | not) then
					error("cluster " + $c.key + " server must use https without embedded credentials")
				else null end)) as $_c
			| (reduce ($users | to_entries[]) as $u (null;
				if ($u.value | has("exec")) and $u.value.exec != null then error("user " + $u.key + " uses an exec credential plugin")
				elif ($u.value | has("auth-provider")) and $u.value["auth-provider"] != null then error("user " + $u.key + " uses auth-provider")
				elif ($u.value["client-certificate"] // "") != "" then error("user " + $u.key + " uses external client-certificate file")
				elif ($u.value["client-key"] // "") != "" then error("user " + $u.key + " uses external client-key file")
				elif ($u.value["tokenFile"] // "") != "" then error("user " + $u.key + " uses external tokenFile")
				else null end)) as $_u
			| (.["current-context"] | if non_empty then . else error("current-context is required") end) as $cur
			| ($contexts[$cur] // error("current-context does not name a context")) as $ctx
			| if (($ctx.cluster | non_empty) | not) or (($ctx.user | non_empty) | not) then error("current context must name cluster and user") else . end
			| ($clusters[$ctx.cluster] // error("current context names a missing cluster")) as $cl
			| ($users[$ctx.user] // error("current context names a missing user")) as $us
			| if ($cl["certificate-authority-data"] | non_empty) | not then error("current cluster must provide inline certificate-authority-data") else . end
			| ($us["client-certificate-data"] | non_empty) as $hc
			| ($us["client-key-data"] | non_empty) as $hk
			| ($us.token | non_empty) as $ht
			| if $hc != $hk then error("current user must provide both client-certificate-data and client-key-data")
			  elif $hc then "mtls"
			  elif $ht then "token"
			  else error("current user must provide inline client certificate+key or inline token") end
		' "$normalized" 2>"$work/kubeconfig-check.err"
	)"; then
		cat "$work/kubeconfig-check.err" >&2
		fail "kubeconfig failed offline validation; no cluster was contacted"
	fi

	decode_kubeconfig_b64 "$normalized" cluster certificate-authority-data "$work/ca.pem" "current cluster certificate-authority-data"
	grep -q -- '-----BEGIN CERTIFICATE-----' "$work/ca.pem" ||
		fail "current cluster certificate-authority-data is not a PEM certificate bundle"
	if command -v openssl >/dev/null 2>&1; then
		openssl x509 -noout -in "$work/ca.pem" >/dev/null 2>&1 ||
			fail "current cluster certificate-authority-data is not a usable X.509 CA bundle"
	fi

	if [ "$auth_mode" = "mtls" ]; then
		decode_kubeconfig_b64 "$normalized" user client-certificate-data "$work/client.crt" "current user client-certificate-data"
		decode_kubeconfig_b64 "$normalized" user client-key-data "$work/client.key" "current user client-key-data"
		grep -q -- '-----BEGIN CERTIFICATE-----' "$work/client.crt" ||
			fail "current user client-certificate-data is not a PEM certificate"
		if command -v openssl >/dev/null 2>&1; then
			openssl x509 -noout -in "$work/client.crt" >/dev/null 2>&1 ||
				fail "current user client-certificate-data is not a usable X.509 certificate"
		fi
		grep -q -- 'PRIVATE KEY' "$work/client.key" ||
			fail "current user client-key-data is not a PEM private key"
		grep -q -- 'ENCRYPTED' "$work/client.key" &&
			fail "current user client-key-data must not be encrypted"
	fi
	rm -f -- "$work/ca.pem" "$work/client.crt" "$work/client.key" "$normalized"
}

validate_kubeconfig
pass "kubeconfig validated offline (HTTPS, inline CA and credentials; no exec or external files)"

# Shared jq helpers for OCI repository parsing, Secret refs, SMTP validation, and semver comparison.
# shellcheck disable=SC2016
readonly JQ_LIB='
def strip_repo:
	if (type != "string") or (length == 0) or test("[[:space:]]") then error("live image is empty or contains whitespace") else . end
	| if contains("@") then
		(split("@") | if length != 2 then error("malformed digest separator in live image") else . end) as $p
		| if ($p[1] | test("^sha256:[0-9a-f]{64}$") | not) then error("malformed digest in live image") else $p[0] end
	  else . end
	| split("/") as $s
	| if ($s | length) == 0 or any($s[]; length == 0) then error("empty path segment in live image") else . end
	| ($s[-1]) as $last
	| (if ($last | contains(":")) then
		($last | split(":") | if length != 2 then error("malformed tag in live image") else . end) as $tp
		| if ($tp[0] | length == 0) or ($tp[1] | test("^[A-Za-z0-9_][A-Za-z0-9._-]{0,127}$") | not) then error("malformed tag in live image")
		  else ($s[0:-1] + [$tp[0]]) end
	   else $s end) as $rs
	| ($rs | join("/")) as $repo
	| if ($rs | length) == 1 then
		if ($rs[0] | test("^[a-z0-9]+([._-]+[a-z0-9]+)*$") | not) then error("invalid image repository: " + $repo) else $repo end
	  else
		if (($rs[0] | contains(".")) or ($rs[0] | contains(":")) or ($rs[0] == "localhost")) then
			if ($rs[0] | test("^[A-Za-z0-9]([A-Za-z0-9.-]*[A-Za-z0-9])?(:[0-9]{1,5})?$") | not) or ($rs[0] | contains("..")) then
				error("invalid registry host in live image: " + $repo)
			else . end
		elif ($rs[0] | test("^[a-z0-9]+([._-]+[a-z0-9]+)*$") | not) then error("invalid repository namespace in live image: " + $repo)
		else . end
		| if any($rs[1:][]; test("^[a-z0-9]+([._-]+[a-z0-9]+)*$") | not) then error("invalid repository path in live image: " + $repo)
		  else $repo end
	  end;
def valid_secret_name($w):
	if (type != "string") or (length == 0) or (length > 253) or (test("^[a-z0-9]([-a-z0-9.]*[a-z0-9])?$") | not) then error($w + " names an invalid Secret") else . end;
def valid_key_name($w):
	if (type != "string") or (length == 0) or (length > 253) or (test("^[-._a-zA-Z0-9]+$") | not) then error($w + " names an invalid Secret key") else . end;
def env_map:
	if type != "array" then error("container has no env list") else . end
	| reduce .[] as $e ({};
		if ($e | type) != "object" or (($e.name | type) != "string") or ($e.name == "") then error("an env entry has no name")
		elif has($e.name) then error("duplicate env entry: " + $e.name)
		else . + {($e.name): $e} end);
def require_secret_ref($env; $var):
	($env[$var] // error("missing env " + $var)) as $it
	| if ($it | has("value")) then error($var + " uses a plain value; must use valueFrom.secretKeyRef")
	  elif (($it.valueFrom | type) != "object") or (($it.valueFrom | keys) != ["secretKeyRef"]) then error($var + " must use only valueFrom.secretKeyRef")
	  elif $it.valueFrom.secretKeyRef.optional == true then error($var + " must not mark its Secret optional")
	  else {name: ($it.valueFrom.secretKeyRef.name | valid_secret_name($var)), key: ($it.valueFrom.secretKeyRef.key | valid_key_name($var))} end;
def missing_smtp_refs($env; $secret; $require_present):
	reduce [["LEPTOSKIT_CLOUD_SMTP_URL", "smtp-url"], ["LEPTOSKIT_CLOUD_MAIL_FROM", "mail-from"]][] as $p ([];
		($env[$p[0]]) as $it
		| if $it == null then
			if $require_present then error("missing " + $p[0])
			else . + [{name: $p[0], valueFrom: {secretKeyRef: {name: $secret, key: $p[1]}}}] end
		  elif ($it | has("value")) then error($p[0] + " uses a plain value; production requires Secret " + $secret + "/" + $p[1])
		  elif (($it.valueFrom | type) != "object") or (($it.valueFrom | keys) != ["secretKeyRef"]) then error($p[0] + " must use only valueFrom.secretKeyRef")
		  elif $it.valueFrom.secretKeyRef.optional == true then error($p[0] + " must not mark its Secret optional")
		  elif ($it.valueFrom.secretKeyRef.name != $secret) or ($it.valueFrom.secretKeyRef.key != $p[1]) then error($p[0] + " must reference " + $secret + "/" + $p[1])
		  else . end);
def semver_tuple($raw):
	if ($raw | test("^v?(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)$") | not) then error("unreadable release annotation: " + $raw)
	else ($raw | ltrimstr("v") | split(".") | map(tonumber)) end;
def release_annotations_match($tag; $sha; $digest):
	((.metadata.annotations["leptoskit.dev/release"] // "") == $tag)
	and ((.metadata.annotations["leptoskit.dev/revision"] // "") == $sha)
	and ((.metadata.annotations["leptoskit.dev/image-digest"] // "") == $digest)
	and ((.spec.template.metadata.annotations["leptoskit.dev/release"] // "") == $tag)
	and ((.spec.template.metadata.annotations["leptoskit.dev/revision"] // "") == $sha)
	and ((.spec.template.metadata.annotations["leptoskit.dev/image-digest"] // "") == $digest);
def allowed_env_vars: [
	"LEPTOSKIT_CLOUD_AUTH_KEYS",
	"LEPTOSKIT_CLOUD_VAULT_KEYS",
	"LEPTOSKIT_CLOUD_SMTP_URL",
	"LEPTOSKIT_CLOUD_MAIL_FROM",
	"LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID",
	"LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY"
];
def sanitize_env_csv($raw):
	if ($raw | type) != "string" or $raw == "" then []
	else
		($raw | split(",") | map(gsub("^[[:space:]]+|[[:space:]]+$"; ""))) as $parts
		| [allowed_env_vars[] as $v | select(($parts | index($v)) != null) | $v]
	end;
def valid_utc_timestamp($raw):
	if ($raw | type) == "string" and ($raw | test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$")) then $raw else "" end;
'

short_sha="${RELEASE_SHA:0:12}"
short_control_digest="${CONTROL_DIGEST#sha256:}"
short_control_digest="${short_control_digest:0:12}"
migration_job="control-migrate-${short_sha}-${short_control_digest}"
migration_delete_hint="inspect and delete before retrying: kubectl -n $CONTROL_NAMESPACE get job $migration_job && kubectl -n $CONTROL_NAMESPACE delete job $migration_job"

stage="preflight"
note "release $RELEASE_TAG ($RELEASE_SHA)"

read_resource() {
	local namespace="$1" kind="$2" name="$3" dest="$4" optional="$5"
	local args=(-n "$namespace" get "$kind" "$name" -o json)
	[ "$optional" = "yes" ] && args+=(--ignore-not-found)
	if ! kubectl "${args[@]}" >"$dest" 2>"$work/read.err"; then
		if [ "$optional" = "yes" ] && grep -q '(NotFound)' "$work/read.err"; then
			: >"$dest"
			return 0
		fi
		grep -q '(Forbidden)' "$work/read.err" && fail "not authorized to read $kind/$namespace/$name (403 Forbidden)"
		grep -q '(NotFound)' "$work/read.err" && fail "$kind/$namespace/$name was not found"
		fail "cannot read $kind/$namespace/$name (API error)"
	fi
}

# 1. Control Deployment: stale tag/ancestry guard, Secret discovery, repository discovery, patch plan.
stage="preflight: control"
sync_timestamp="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
read_resource "$CONTROL_NAMESPACE" deployment control "$work/control.json" no

verify_git_ancestor() {
	local ancestor="$1" descendant="$2" reason="$3"
	[ "$ancestor" != "$descendant" ] || return 0
	command -v "$GIT_CMD" >/dev/null 2>&1 || fail "$reason (git is required to prove revision ancestry)"
	"$GIT_CMD" -C "$GIT_DIR" merge-base --is-ancestor "$ancestor" "$descendant" 2>/dev/null ||
		fail "$reason"
}

if ! control_plan="$(
	jq -er \
		--arg tag "$RELEASE_TAG" \
		--arg sha "$RELEASE_SHA" \
		--arg digest "$CONTROL_DIGEST" \
		--arg mode "$deploy_mode" \
		--arg allow_rollback "$allow_rollback" \
		--arg expected_live_rev "$expected_live_revision" \
		--arg rollback_reason "$rollback_reason" \
		--arg rollback_at "$sync_timestamp" \
		"$JQ_LIB"'
		if (.metadata.name // "") != "control" then error("expected Deployment/control")
		elif .spec.paused == true then error("Deployment/control is paused")
		elif ((.spec.replicas // 1) | type) != "number" or (.spec.replicas // 1) < 1 then error("Deployment/control has no running replicas")
		else . end
		| ([.metadata.annotations["leptoskit.dev/release"], .spec.template.metadata.annotations["leptoskit.dev/release"]]
			| map(select(. != null and . != ""))) as $live_releases
		| ([.metadata.annotations["leptoskit.dev/revision"], .spec.template.metadata.annotations["leptoskit.dev/revision"]]
			| map(select(. != null and . != ""))) as $live_revisions
		| ($live_revisions | unique) as $unique_revs
		| (if ($unique_revs | length) > 1 then error("Deployment/control has conflicting leptoskit.dev/revision annotations")
		   elif ($unique_revs | length) == 1 then
			if ($unique_revs[0] | test("^[0-9a-f]{40}$")) then $unique_revs[0]
			else error("unreadable revision annotation: " + $unique_revs[0]) end
		   else "" end) as $live_rev
		| (.metadata.annotations["leptoskit.dev/rollback-from-revision"] // "") as $live_rollback_from
		| (reduce $live_releases[] as $live (false;
			if ($live | test("^v?(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)$")) then
				if $mode == "release" and (semver_tuple($live) > semver_tuple($tag)) then
					error("refusing stale release " + $tag + ": cluster already runs " + $live)
				else . end
			elif ($live | test("^cloud-[0-9a-f]{12}$")) then
				if $live_rev == "" or (("cloud-" + ($live_rev[0:12])) != $live) then
					error("live candidate annotation " + $live + " does not match leptoskit.dev/revision")
				else true end
			else
				error("unreadable release annotation: " + $live)
			end)) as $live_is_candidate
		| ((.spec.template.spec.containers // []) | map(select(.name == "control"))) as $m
		| if ($m | length) != 1 then error("Deployment/control must have exactly one container named control") else . end
		| $m[0] as $c
		| if ($c.args // []) != ["serve"] then error("container control must run exactly [\"serve\"]") else . end
		| ($c.image | strip_repo) as $repo
		| ($repo + "@" + $digest) as $new_image
		| ($c.env | env_map) as $env
		| require_secret_ref($env; "LEPTOSKIT_CLOUD_AUTH_KEYS") as $auth
		| require_secret_ref($env; "LEPTOSKIT_CLOUD_VAULT_KEYS") as $vault
		| require_secret_ref($env; "LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID") as $s3a
		| require_secret_ref($env; "LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY") as $s3s
		| if $auth.name != $vault.name then error("auth and vault keys must be in the same Secret")
		  elif $s3a.name != $s3s.name then error("S3 access and secret keys must be in the same Secret")
		  elif $auth.name == "control-app" or $s3a.name == "control-app" then error("refusing to target CNPG Secret control-app")
		  elif $auth.key == $vault.key then error("auth and vault keys must be distinct fields")
		  elif $s3a.key == $s3s.key then error("S3 access and secret keys must be distinct fields")
		  else . end
		| ([$auth.key, $vault.key, "smtp-url", "mail-from"]) as $cf
		| if ($cf | unique | length) != 4 then error("auth, vault, and SMTP fields must be distinct")
		  elif $s3a.name == $auth.name and (($cf | index($s3a.key)) != null or ($cf | index($s3s.key)) != null) then
			error("hot-storage fields collide with control Secret fields")
		  else . end
		| missing_smtp_refs($env; $auth.name; false) as $missing_smtp
		| ({
			"leptoskit.dev/release": $tag,
			"leptoskit.dev/revision": $sha,
			"leptoskit.dev/image-digest": $digest,
			"leptoskit.dev/deploy-channel": $mode
		  } + (if $allow_rollback == "1" then {
			"leptoskit.dev/rollback-from-revision": $expected_live_rev,
			"leptoskit.dev/rollback-reason": $rollback_reason,
			"leptoskit.dev/rollback-at": $rollback_at
		  } else {} end)) as $meta_ann
		| {
			"leptoskit.dev/release": $tag,
			"leptoskit.dev/revision": $sha,
			"leptoskit.dev/image-digest": $digest,
			"leptoskit.dev/deploy-channel": $mode
		  } as $pod_ann
		| {
			control_secret: $auth.name, hot_s3_secret: $s3a.name,
			auth_field: $auth.key, vault_field: $vault.key,
			s3_access_field: $s3a.key, s3_secret_field: $s3s.key,
			control_origin: ($env["LEPTOSKIT_CLOUD_ORIGIN"].value // ""),
			bootstrap_operator_email: ($env["LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL"].value // ""),
			control_repo: $repo, control_old_image: $c.image, control_image: $new_image,
			live_release: ($live_releases[0] // ""),
			live_revision: $live_rev,
			live_is_candidate: $live_is_candidate,
			live_rollback_from: $live_rollback_from,
			live_control_secret_rv: (.spec.template.metadata.annotations["leptoskit.dev/control-secret-rv"] // ""),
			live_hot_s3_secret_rv: (.spec.template.metadata.annotations["leptoskit.dev/hot-s3-secret-rv"] // ""),
			pending_alert_env_vars: sanitize_env_csv(.metadata.annotations["leptoskit.dev/pending-secret-alert-env"] // ""),
			pending_alert_at: valid_utc_timestamp(.metadata.annotations["leptoskit.dev/pending-secret-alert-at"] // ""),
			live_pending_state: {
				env_present: ((.metadata.annotations // {}) | has("leptoskit.dev/pending-secret-alert-env")),
				env_raw: ((.metadata.annotations // {})["leptoskit.dev/pending-secret-alert-env"] // null),
				at_present: ((.metadata.annotations // {}) | has("leptoskit.dev/pending-secret-alert-at")),
				at_raw: ((.metadata.annotations // {})["leptoskit.dev/pending-secret-alert-at"] // null)
			},
			up_to_date: (
				($c.image == $new_image)
				and (($missing_smtp | length) == 0)
				and release_annotations_match($tag; $sha; $digest)
				and (if $mode == "candidate" then (.metadata.annotations["leptoskit.dev/deploy-channel"] // "") == "candidate" else true end)
				and (if $allow_rollback == "1" then ($live_rollback_from == $expected_live_rev) else true end)
			),
			patch: {
				metadata: {annotations: $meta_ann},
				spec: {template: {
					metadata: {annotations: $pod_ann},
					spec: {containers: [({name: "control", image: $new_image} + (if ($missing_smtp | length) > 0 then {env: $missing_smtp} else {} end))]}
				}}
			}
		}
	' "$work/control.json" 2>"$work/control-plan.err"
)"; then
	cat "$work/control-plan.err" >&2
	fail "Deployment/$CONTROL_NAMESPACE/control failed validation"
fi

live_release="$(jq -r '.live_release' <<<"$control_plan")"
live_revision="$(jq -r '.live_revision' <<<"$control_plan")"
live_is_candidate="$(jq -r 'if .live_is_candidate then "yes" else "no" end' <<<"$control_plan")"
live_rollback_from="$(jq -r '.live_rollback_from' <<<"$control_plan")"

if [ "$deploy_mode" = "release" ] && [ "$live_is_candidate" = "yes" ]; then
	verify_git_ancestor "$live_revision" "$RELEASE_SHA" \
		"refusing stale release $RELEASE_TAG ($RELEASE_SHA): cluster already runs Cloud candidate $live_release ($live_revision)"
elif [ "$deploy_mode" = "candidate" ] && [ "$allow_rollback" = "0" ]; then
	[ -n "$live_revision" ] ||
		fail "Deployment/$CONTROL_NAMESPACE/control has no leptoskit.dev/revision annotation; cannot prove forward ancestry for candidate rollout"
	verify_git_ancestor "$live_revision" "$RELEASE_SHA" \
		"refusing non-ancestor candidate $RELEASE_TAG ($RELEASE_SHA): cluster currently runs ${live_release:-$live_revision} ($live_revision); use an audited rollback if downgrading intentionally"
elif [ "$deploy_mode" = "candidate" ] && [ "$allow_rollback" = "1" ]; then
	[ -n "$live_revision" ] ||
		fail "refusing rollback: Deployment/$CONTROL_NAMESPACE/control has no leptoskit.dev/revision annotation matching expected live revision $expected_live_revision"
	if [ "$live_revision" != "$expected_live_revision" ]; then
		if [ "$live_revision" = "$RELEASE_SHA" ] && [ "$live_rollback_from" = "$expected_live_revision" ]; then
			note "resuming audited rollback from $expected_live_revision to $RELEASE_TAG ($RELEASE_SHA)"
		else
			fail "refusing rollback: expected live revision $expected_live_revision, but cluster currently runs $live_revision"
		fi
	fi
fi

control_secret="$(jq -r '.control_secret' <<<"$control_plan")"
hot_s3_secret="$(jq -r '.hot_s3_secret' <<<"$control_plan")"
auth_field="$(jq -r '.auth_field' <<<"$control_plan")"
vault_field="$(jq -r '.vault_field' <<<"$control_plan")"
s3_access_field="$(jq -r '.s3_access_field' <<<"$control_plan")"
s3_secret_field="$(jq -r '.s3_secret_field' <<<"$control_plan")"
control_origin="$(jq -r '.control_origin' <<<"$control_plan")"
bootstrap_operator_email="$(jq -r '.bootstrap_operator_email' <<<"$control_plan")"
control_repo="$(jq -r '.control_repo' <<<"$control_plan")"
control_old_image="$(jq -r '.control_old_image' <<<"$control_plan")"
control_image="$(jq -r '.control_image' <<<"$control_plan")"
live_control_secret_rv="$(jq -r '.live_control_secret_rv' <<<"$control_plan")"
live_hot_s3_secret_rv="$(jq -r '.live_hot_s3_secret_rv' <<<"$control_plan")"
pending_alert_env_json="$(jq -c '.pending_alert_env_vars' <<<"$control_plan")"
pending_alert_env_csv="$(jq -r '.pending_alert_env_vars | join(",")' <<<"$control_plan")"
pending_alert_at="$(jq -r '.pending_alert_at' <<<"$control_plan")"
jq -c '.live_pending_state' <<<"$control_plan" >"$work/pending-expected.json"
chmod 600 "$work/pending-expected.json"
marker_written_by_this_run=no
control_up_to_date="$(jq -r 'if .up_to_date then "yes" else "no" end' <<<"$control_plan")"
alert_recipient="$alert_email"
if [ -z "$alert_recipient" ] && [ -n "$bootstrap_operator_email" ]; then
	alert_recipient="$bootstrap_operator_email"
fi
jq -c '.patch' <<<"$control_plan" >"$work/control-patch.json"
chmod 600 "$work/control-patch.json"
note "control image: $control_old_image -> $control_image"
if [ -n "$pending_alert_env_csv" ]; then
	note "detected pending runtime secret alert on Deployment/$CONTROL_NAMESPACE/control: $pending_alert_env_csv"
fi
if [ "$verify_readyz" = 1 ] && [ "$preflight" = 0 ]; then
	[[ "$control_origin" =~ ^https://[^/@[:space:]]+(/.*)?$ ]] ||
		fail "Deployment/$CONTROL_NAMESPACE/control must declare an https:// LEPTOSKIT_CLOUD_ORIGIN for /readyz verification"
fi

# 2. Migration Job template: validate, strip server-defaulted metadata/selector/labels, preserve securityContext & operator annotations.
stage="preflight: migration template"
read_resource "$CONTROL_NAMESPACE" job "$MIGRATION_TEMPLATE" "$work/migration-template.json" no

if ! jq -e \
	--arg job_name "$migration_job" --arg namespace "$CONTROL_NAMESPACE" \
	--arg repo "$control_repo" --arg image "$control_image" \
	--arg tag "$RELEASE_TAG" --arg sha "$RELEASE_SHA" --arg digest "$CONTROL_DIGEST" \
	--arg release_key "${short_sha}-${short_control_digest}" \
	--arg control_secret "$control_secret" --arg auth_field "$auth_field" --arg vault_field "$vault_field" \
	--arg s3_secret "$hot_s3_secret" --arg s3_access_field "$s3_access_field" --arg s3_secret_field "$s3_secret_field" \
	"$JQ_LIB"'
	if (.metadata.name // "") != "control-migrate" then error("expected Job/control-migrate") else . end
	| ((.spec.template.spec.containers // []) | map(select(.name == "migrate"))) as $matches
	| if ($matches | length) != 1 then error("Job/control-migrate must have exactly one container named migrate") else . end
	| $matches[0] as $m
	| if ($m.args // []) != ["migrate"] then error("container migrate must run exactly [\"migrate\"]")
	  elif ($m.image | strip_repo) != $repo then error("Job/control-migrate repository does not match Deployment/control")
	  elif (.spec.template.spec.restartPolicy // "OnFailure") != "OnFailure" then error("Job/control-migrate must use restartPolicy OnFailure")
	  else . end
	| ($m.env | env_map) as $env
	| if (require_secret_ref($env; "LEPTOSKIT_CLOUD_AUTH_KEYS") != {name: $control_secret, key: $auth_field})
		or (require_secret_ref($env; "LEPTOSKIT_CLOUD_VAULT_KEYS") != {name: $control_secret, key: $vault_field})
		or (require_secret_ref($env; "LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID") != {name: $s3_secret, key: $s3_access_field})
		or (require_secret_ref($env; "LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY") != {name: $s3_secret, key: $s3_secret_field}) then
		error("Job/control-migrate Secret references do not match Deployment/control")
	  else . end
	| missing_smtp_refs($env; $control_secret; false) as $missing_smtp
	| {"app": "control-migrate", "leptoskit.dev/release-sha": $sha, "leptoskit.dev/release-key": $release_key} as $rl
	| {"leptoskit.dev/release": $tag, "leptoskit.dev/revision": $sha, "leptoskit.dev/control-digest": $digest, "leptoskit.dev/migration-source": "control-migrate"} as $ra
	| ((.metadata.labels // {}) | del(.["batch.kubernetes.io/controller-uid"], .["batch.kubernetes.io/job-name"], .["controller-uid"], .["job-name"])) as $ml
	| ((.metadata.annotations // {}) | del(.["kubectl.kubernetes.io/last-applied-configuration"])) as $ma
	| ((.spec.template.metadata.labels // {}) | del(.["batch.kubernetes.io/controller-uid"], .["batch.kubernetes.io/job-name"], .["controller-uid"], .["job-name"])) as $tl
	| (.spec.template.metadata.annotations // {}) as $ta
	| del(.status)
	| .apiVersion = "batch/v1" | .kind = "Job"
	| .metadata = {name: $job_name, namespace: $namespace, labels: ($ml + $rl), annotations: ($ma + $ra)}
	| .spec |= (
		del(.selector, .manualSelector, .suspend)
		| .backoffLimit = (.backoffLimit // 5)
		| .template.metadata = (((.template.metadata // {}) | del(.creationTimestamp)) + {labels: ($tl + $rl), annotations: ($ta + $ra)})
		| .template.spec.restartPolicy = "OnFailure"
		| .template.spec.containers |= map(if .name == "migrate" then .image = $image | .env = ((.env // []) + $missing_smtp) else . end))
' "$work/migration-template.json" >"$work/migration-job.json" 2>"$work/migration-plan.err"; then
	cat "$work/migration-plan.err" >&2
	fail "Job/$CONTROL_NAMESPACE/$MIGRATION_TEMPLATE failed validation"
fi
chmod 600 "$work/migration-job.json"

# 3. Workers & conditional notifications discovery (Deployment or StatefulSet).
kind_label() {
	case "$1" in
	deployment) printf 'Deployment' ;;
	statefulset) printf 'StatefulSet' ;;
	*) printf '%s' "$1" ;;
	esac
}

# Writes the pods of the workload declared in `$3` to `$4`.
read_pods() {
	local label="$1" ns="$2" file="$3" dest="$4" selector
	selector="$(jq -er '(.spec.selector.matchLabels // {}) | if length == 0 then error("no matchLabels") else . end | to_entries | sort_by(.key) | map(.key + "=" + .value) | join(",")' "$file" 2>"$work/selector.err")" || {
		cat "$work/selector.err" >&2
		fail "$label has no usable selector"
	}
	kubectl -n "$ns" get pods -l "$selector" -o json >"$dest" 2>"$work/pods.err" ||
		fail "cannot read pods of $label"
}

# What the containers in the pods of `$1` do that they shouldn't, a line
# each: a word (`stopped`, `restarting` or `restarted`), a tab, and the rest
# in words. With `$2`, the same pods read earlier, a container that has
# restarted since is `restarting`.
#
# No worker has a probe that tells Kubernetes whether it works: one that ends
# as soon as it starts is ready each time it is started again. Only a worker's
# own last words are shown, which it writes to be read here; this log is
# public.
# shellcheck disable=SC2016 # The dollar signs are jq variables.
JQ_STOPS='
	def restarts($pods):
		[($pods.items // [])[] | .metadata as $m
			| ((.status.initContainerStatuses // []) + (.status.containerStatuses // []))[]
			| {key: (($m.uid // $m.name // "") + "/" + .name), value: (.restartCount // 0)}]
		| from_entries;
	def said($container; $end):
		if (["build-worker", "cluster-worker"] | index($container)) and (($end.message // "") != "")
		then ": " + ($end.message | gsub("[[:cntrl:]]+"; " ") | .[0:400]) else "" end;
	(if $earlier == null then null else restarts($earlier) end) as $before
	| (.items // [])[]
	| select((.metadata.deletionTimestamp // null) == null)
	| .metadata as $m
	| (((.status.initContainerStatuses // []) | map(select(.name as $n | $beside | index($n)))) + (.status.containerStatuses // []))[]
	| (.restartCount // 0) as $count
	| (.lastState.terminated // null) as $last
	| (.state.terminated // $last) as $end
	| (if (.state | has("running") | not) then "stopped"
		elif $before != null and $count > ($before[($m.uid // $m.name // "") + "/" + .name] // 0) then "restarting"
		elif $count > 0 then "restarted"
		else empty end) as $what
	| $what + "\t" + .name + ": restarts: " + ($count | tostring)
		+ (if $end != null then
			"; last ended" + (if $end.finishedAt then " at " + $end.finishedAt else "" end)
			+ " with exit code " + (($end.exitCode // "unknown") | tostring)
			+ (if ($end.reason // "") != "" then " (" + $end.reason + ")" else "" end)
			+ said(.name; $end)
		  else "" end)
		+ (if ((.state.waiting.reason // "") != "") then "; waiting: " + .state.waiting.reason else "" end)
'
readonly JQ_STOPS

stops() {
	local pods="$1" workload="$2" earlier="${3:-/dev/null}"
	jq -r --slurpfile earlier_pods "$earlier" --slurpfile workload "$workload" \
		'($earlier_pods[0] // null) as $earlier
		| ($workload[0].spec.template.spec.initContainers // [] | map(select(.restartPolicy == "Always") | .name)) as $beside
		| '"$JQ_STOPS" "$pods"
}

# Says which of a live workload's containers stopped, and why: what a trial
# run finds before it changes anything.
report_stops() {
	local kind="$1" ns="$2" name="$3" file="$4" label what text
	label="$(kind_label "$kind")/$ns/$name"
	read_pods "$label" "$ns" "$file" "$work/$name.live-pods.json"
	stops "$work/$name.live-pods.json" "$file" >"$work/$name.stops" || fail "cannot read the state of $label"
	while IFS=$'\t' read -r what text; do
		if [ "$what" = stopped ] && [ "${GITHUB_ACTIONS:-}" = "true" ]; then
			printf '::warning::%s is not running: %s\n' "$label" "$text"
		else
			note "$label $what: $text"
		fi
	done <"$work/$name.stops"
}

discover_workload() {
	local ns="$1" name="$2" dest="$3" required="$4" hint="${5:-}"
	local dep_file="$work/discover-${ns}-${name}-deployment.json"
	local sts_file="$work/discover-${ns}-${name}-statefulset.json"
	local has_dep=no has_sts=no

	if ! kubectl -n "$ns" get deployment "$name" --ignore-not-found -o json >"$dep_file" 2>"$work/discover.err"; then
		if grep -q '(Forbidden)' "$work/discover.err"; then
			fail "not authorized to read Deployment/$ns/$name (403 Forbidden)${hint:+; $hint}"
		elif ! grep -q '(NotFound)' "$work/discover.err"; then
			fail "cannot read Deployment/$ns/$name (API error)"
		fi
		: >"$dep_file"
	fi
	[ -s "$dep_file" ] && has_dep=yes

	if ! kubectl -n "$ns" get statefulset "$name" --ignore-not-found -o json >"$sts_file" 2>"$work/discover.err"; then
		if grep -q '(Forbidden)' "$work/discover.err"; then
			fail "not authorized to read StatefulSet/$ns/$name (403 Forbidden)${hint:+; $hint}"
		elif ! grep -q '(NotFound)' "$work/discover.err"; then
			fail "cannot read StatefulSet/$ns/$name (API error)"
		fi
		: >"$sts_file"
	fi
	[ -s "$sts_file" ] && has_sts=yes

	if [ "$has_dep" = yes ] && [ "$has_sts" = yes ]; then
		fail "both Deployment/$ns/$name and StatefulSet/$ns/$name exist; remove the obsolete workload before releasing"
	elif [ "$has_dep" = yes ]; then
		mv "$dep_file" "$dest"
		rm -f "$sts_file"
		printf 'deployment\n'
	elif [ "$has_sts" = yes ]; then
		mv "$sts_file" "$dest"
		rm -f "$dep_file"
		printf 'statefulset\n'
	else
		rm -f "$dep_file" "$sts_file"
		: >"$dest"
		if [ "$required" = yes ]; then
			fail "Deployment or StatefulSet/$ns/$name was not found"
		fi
		printf 'none\n'
	fi
}

validate_workload() {
	local file="$1" ns="$2" name="$3" container="$4" first_arg="$5" digest="$6"
	jq -er --arg ns "$ns" --arg name "$name" --arg container "$container" --arg first_arg "$first_arg" \
		--arg digest "$digest" --arg tag "$RELEASE_TAG" --arg sha "$RELEASE_SHA" "$JQ_LIB"'
		if (.metadata.namespace // "") != $ns or (.metadata.name // "") != $name then error("expected " + $ns + "/" + $name)
		elif .spec.paused == true then error($ns + "/" + $name + " is paused")
		elif ((.spec.replicas // 1) | type) != "number" or (.spec.replicas // 1) < 1 then error($ns + "/" + $name + " has no running replicas")
		else . end
		| ((.spec.template.spec.containers // []) | map(select(.name == $container))) as $m
		| if ($m | length) != 1 then error($ns + "/" + $name + " must have exactly one container named " + $container) else . end
		| $m[0] as $c
		| if (($c.args // []) | length) == 0 or $c.args[0] != $first_arg then error("container " + $container + " must start with " + $first_arg) else . end
		| ($c.image | strip_repo) as $repo
		| ($repo + "@" + $digest) as $new_image
		| ((.spec.template.spec.initContainers // []) | map(select((.image | strip_repo) == $repo))) as $beside
		| {repo: $repo, old_image: $c.image, image: $new_image, beside: ($beside | map(.name)),
			up_to_date: (($c.image == $new_image) and all($beside[]; .image == $new_image) and release_annotations_match($tag; $sha; $digest))}
	' "$file"
}

stage="preflight: workers"
worker_kind="$(discover_workload "$WORKER_NAMESPACE" cluster-worker "$work/cluster-worker.json" yes)"
worker_label="$(kind_label "$worker_kind")"
worker_info="$(validate_workload "$work/cluster-worker.json" "$WORKER_NAMESPACE" cluster-worker cluster-worker run "$WORKER_DIGEST" 2>"$work/worker.err")" || {
	cat "$work/worker.err" >&2
	fail "$worker_label/$WORKER_NAMESPACE/cluster-worker failed validation"
}
worker_image="$(jq -r '.image' <<<"$worker_info")"
worker_old_image="$(jq -r '.old_image' <<<"$worker_info")"
worker_up_to_date="$(jq -r 'if .up_to_date then "yes" else "no" end' <<<"$worker_info")"
note "cluster-worker ($worker_label) image: $worker_old_image -> $worker_image"

if ! notif_config="$(
	jq -er '
		def flag($args; $f):
			reduce range(0; $args | length) as $i ({found: false, value: ""};
				if $args[$i] == $f then {found: true, value: ($args[$i + 1] // "")}
				elif ($args[$i] | startswith($f + "=")) then {found: true, value: ($args[$i] | sub("^" + $f + "="; ""))}
				else . end);
		(.spec.template.spec.containers[] | select(.name == "cluster-worker") | .args // []) as $args
		| flag($args; "--notifications-namespace") as $ns
		| flag($args; "--notifications-host") as $host
		| flag($args; "--notifications-port") as $port
		| if ($ns.found | not) and ($host.found | not) and ($port.found | not) then {configured: false, namespace: ""}
		  elif $ns.found and $host.found and $port.found then
			if ($ns.value | test("^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$") | not) then error("invalid --notifications-namespace")
			elif ($host.value | length) == 0 then error("empty --notifications-host")
			elif ($port.value | test("^[1-9][0-9]{0,4}$") | not) then error("invalid --notifications-port")
			else {configured: true, namespace: $ns.value} end
		  else error("cluster-worker has partial --notifications-* arguments; expected all three or none") end
	' "$work/cluster-worker.json" 2>"$work/notif-cfg.err"
)"; then
	cat "$work/notif-cfg.err" >&2
	fail "$worker_label/$WORKER_NAMESPACE/cluster-worker has invalid notifications configuration"
fi
notifications_configured="$(jq -r 'if .configured then "yes" else "no" end' <<<"$notif_config")"
notifications_namespace="$(jq -r '.namespace' <<<"$notif_config")"

builder_kind="$(discover_workload "$WORKER_NAMESPACE" build-worker "$work/build-worker.json" no)"
builder_label="$(kind_label "$builder_kind")"
build_worker_present=no
builder_repo=""
builder_image=""
builder_up_to_date=no
builder_beside="[]"
if [ "$builder_kind" != "none" ]; then
	builder_info="$(validate_workload "$work/build-worker.json" "$WORKER_NAMESPACE" build-worker build-worker run "$BUILDER_DIGEST" 2>"$work/builder.err")" || {
		cat "$work/builder.err" >&2
		fail "$builder_label/$WORKER_NAMESPACE/build-worker failed validation"
	}
	builder_repo="$(jq -r '.repo' <<<"$builder_info")"
	builder_image="$(jq -r '.image' <<<"$builder_info")"
	# The builds' own container runs the same image, and is moved with it.
	builder_beside="$(jq -c '.beside' <<<"$builder_info")"
	builder_old_image="$(jq -r '.old_image' <<<"$builder_info")"
	builder_up_to_date="$(jq -r 'if .up_to_date then "yes" else "no" end' <<<"$builder_info")"
	build_worker_present=yes
	note "build-worker ($builder_label) image: $builder_old_image -> $builder_image"
fi

hub_kind="none"
hub_label=""
notifications_image=""
hub_up_to_date=no
if [ "$notifications_configured" = yes ]; then
	stage="preflight: notifications"
	hub_kind="$(discover_workload "$notifications_namespace" hub "$work/hub.json" no "apply setup/scripts/cloud_release_rbac_notifications.yaml")"
	if [ "$hub_kind" = "none" ]; then
		fail "Deployment/$notifications_namespace/hub is missing even though cluster-worker configures notifications (neither Deployment nor StatefulSet found)"
	fi
	hub_label="$(kind_label "$hub_kind")"
	hub_info="$(validate_workload "$work/hub.json" "$notifications_namespace" hub hub --state "$NOTIFICATIONS_DIGEST" 2>"$work/hub.err")" || {
		cat "$work/hub.err" >&2
		fail "$hub_label/$notifications_namespace/hub failed validation"
	}
	notifications_image="$(jq -r '.image' <<<"$hub_info")"
	hub_old_image="$(jq -r '.old_image' <<<"$hub_info")"
	hub_up_to_date="$(jq -r 'if .up_to_date then "yes" else "no" end' <<<"$hub_info")"
	note "notifications hub ($hub_label) image: $hub_old_image -> $notifications_image"
fi

for workload in "$work/cluster-worker.json" "$work/build-worker.json" "$work/hub.json"; do
	[ -s "$workload" ] || continue
	jq -e --arg br "$builder_repo" '
		[.spec.template.spec.containers[]?.args[]?]
		| all((contains("leptoskit-cloud-builder@") | not) and (contains("leptoskit-cloud-builder:") | not)
			and (if $br != "" then (contains($br + "@") | not) and (contains($br + ":") | not) else true end))
	' "$workload" >/dev/null ||
		fail "a worker carries the builder image in its arguments; this adapter only updates container images"
done

# 4. Authorization probes (including named Secret resourceNames) before Secret reads/mutations.
stage="preflight: rbac"
can_i() {
	local verb="$1" resource="$2" ns="$3" hint="${4:-}" answer
	if ! answer="$(kubectl auth can-i "$verb" "$resource" -n "$ns" 2>"$work/auth.err")"; then
		[ "$answer" = "no" ] && fail "not authorized to $verb $resource in $ns${hint:+; $hint}"
		fail "cannot check authorization for $verb $resource in $ns (API error)"
	fi
	[ "$answer" = "yes" ] || fail "not authorized to $verb $resource in $ns${hint:+; $hint}"
}

check_workload_watch_rbac() {
	local ns="$1" kind="$2" hint="${3:-}"
	can_i get pods "$ns" "$hint"
	can_i list pods "$ns" "$hint"
	can_i watch pods "$ns" "$hint"
	if [ "$kind" = "statefulset" ]; then
		can_i watch statefulsets "$ns" "$hint"
	else
		can_i watch deployments "$ns" "$hint"
		can_i watch replicasets "$ns" "$hint"
	fi
}

secret_rbac_hint="substitute the discovered Secret names ($control_secret, $hot_s3_secret) into resourceNames in setup/scripts/cloud_release_rbac.yaml and reapply"
can_i patch deployment/control "$CONTROL_NAMESPACE"
check_workload_watch_rbac "$CONTROL_NAMESPACE" deployment
for verb in create get list watch; do can_i "$verb" jobs "$CONTROL_NAMESPACE"; done
can_i get "secret/$control_secret" "$CONTROL_NAMESPACE" "$secret_rbac_hint"
can_i patch "secret/$control_secret" "$CONTROL_NAMESPACE" "$secret_rbac_hint"
if [ "$hot_s3_secret" != "$control_secret" ]; then
	can_i get "secret/$hot_s3_secret" "$CONTROL_NAMESPACE" "$secret_rbac_hint"
	can_i patch "secret/$hot_s3_secret" "$CONTROL_NAMESPACE" "$secret_rbac_hint"
fi

can_i patch "${worker_kind}/cluster-worker" "$WORKER_NAMESPACE"
check_workload_watch_rbac "$WORKER_NAMESPACE" "$worker_kind"
if [ "$build_worker_present" = yes ]; then
	can_i patch "${builder_kind}/build-worker" "$WORKER_NAMESPACE"
	[ "$builder_kind" = "$worker_kind" ] || check_workload_watch_rbac "$WORKER_NAMESPACE" "$builder_kind"
fi

if [ "$notifications_configured" = yes ]; then
	notif_hint="apply setup/scripts/cloud_release_rbac_notifications.yaml for $notifications_namespace"
	can_i patch "${hub_kind}/hub" "$notifications_namespace" "$notif_hint"
	check_workload_watch_rbac "$notifications_namespace" "$hub_kind" "$notif_hint"
fi

# 5. Confirm Secret keys, detect field diffs, and prepare mode-0600 merge patches.
stage="preflight: secrets"
read_secret_json() {
	local ns="$1" name="$2" dest="$3"
	kubectl -n "$ns" get secret "$name" -o json >"$dest" 2>"$work/secret-read.err" ||
		fail "cannot read Secret/$ns/$name (authorization or API error)"
	chmod 600 "$dest"
}

require_secret_key() {
	local file="$1" key="$2" name="$3"
	jq -e --arg k "$key" '(.data // {}) | has($k)' "$file" >/dev/null ||
		fail "Secret/$name is missing expected key $key"
}

secret_key_differs() {
	local live_file="$1" patch_file="$2" key="$3"
	jq -e --slurpfile p "$patch_file" --arg k "$key" '
		((.data // {})[$k] // null) != (($p[0].data // {})[$k] // null)
	' "$live_file" >/dev/null
}

read_secret_json "$CONTROL_NAMESPACE" "$control_secret" "$work/control-secret.live.json"
require_secret_key "$work/control-secret.live.json" "$auth_field" "$control_secret"
require_secret_key "$work/control-secret.live.json" "$vault_field" "$control_secret"
if [ "$hot_s3_secret" = "$control_secret" ]; then
	cp "$work/control-secret.live.json" "$work/hot-secret.live.json"
	chmod 600 "$work/hot-secret.live.json"
else
	read_secret_json "$CONTROL_NAMESPACE" "$hot_s3_secret" "$work/hot-secret.live.json"
fi
require_secret_key "$work/hot-secret.live.json" "$s3_access_field" "$hot_s3_secret"
require_secret_key "$work/hot-secret.live.json" "$s3_secret_field" "$hot_s3_secret"

base64_value() { printf '%s' "$1" | base64 | tr -d '\n'; }

control_secret_patch="$work/control-secret.patch.json"
hot_secret_patch="$work/hot-secret.patch.json"
notify_auth_file="$work/notify-auth.json"
if [ "$verify_smtp" = 1 ] || { [ "$notify_on_change" = 1 ] && [ "$preflight" = 0 ]; }; then
	printf '%s\n%s\n' "$smtp_url" "$mail_from" |
		jq -Rn '[inputs] | {smtp_url: .[0], mail_from: .[1]}' >"$notify_auth_file"
	chmod 600 "$notify_auth_file"
fi
auth_b64="$(base64_value "$auth_keys")"
vault_b64="$(base64_value "$vault_keys")"
smtp_b64="$(base64_value "$smtp_url")"
mail_b64="$(base64_value "$mail_from")"
s3_access_b64="$(base64_value "$s3_access_key")"
s3_secret_b64="$(base64_value "$s3_secret_key")"
if [ "$hot_s3_secret" = "$control_secret" ]; then
	cat >"$control_secret_patch" <<EOF
{"data":{"$auth_field":"$auth_b64","$vault_field":"$vault_b64","smtp-url":"$smtp_b64","mail-from":"$mail_b64","$s3_access_field":"$s3_access_b64","$s3_secret_field":"$s3_secret_b64"}}
EOF
	chmod 600 "$control_secret_patch"
else
	cat >"$control_secret_patch" <<EOF
{"data":{"$auth_field":"$auth_b64","$vault_field":"$vault_b64","smtp-url":"$smtp_b64","mail-from":"$mail_b64"}}
EOF
	cat >"$hot_secret_patch" <<EOF
{"data":{"$s3_access_field":"$s3_access_b64","$s3_secret_field":"$s3_secret_b64"}}
EOF
	chmod 600 "$control_secret_patch" "$hot_secret_patch"
fi
unset auth_keys vault_keys s3_access_key s3_secret_key smtp_url mail_from \
	auth_b64 vault_b64 smtp_b64 mail_b64 s3_access_b64 s3_secret_b64

changed_env_vars=()
control_secret_changed=no
hot_s3_secret_changed=no

if secret_key_differs "$work/control-secret.live.json" "$control_secret_patch" "$auth_field"; then
	changed_env_vars+=("LEPTOSKIT_CLOUD_AUTH_KEYS")
	control_secret_changed=yes
fi
if secret_key_differs "$work/control-secret.live.json" "$control_secret_patch" "$vault_field"; then
	changed_env_vars+=("LEPTOSKIT_CLOUD_VAULT_KEYS")
	control_secret_changed=yes
fi
if secret_key_differs "$work/control-secret.live.json" "$control_secret_patch" "smtp-url"; then
	changed_env_vars+=("LEPTOSKIT_CLOUD_SMTP_URL")
	control_secret_changed=yes
fi
if secret_key_differs "$work/control-secret.live.json" "$control_secret_patch" "mail-from"; then
	changed_env_vars+=("LEPTOSKIT_CLOUD_MAIL_FROM")
	control_secret_changed=yes
fi

hot_live_file="$work/hot-secret.live.json"
hot_patch_file="$hot_secret_patch"
if [ "$hot_s3_secret" = "$control_secret" ]; then
	hot_live_file="$work/control-secret.live.json"
	hot_patch_file="$control_secret_patch"
fi
if secret_key_differs "$hot_live_file" "$hot_patch_file" "$s3_access_field"; then
	changed_env_vars+=("LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID")
	if [ "$hot_s3_secret" = "$control_secret" ]; then control_secret_changed=yes; else hot_s3_secret_changed=yes; fi
fi
if secret_key_differs "$hot_live_file" "$hot_patch_file" "$s3_secret_field"; then
	changed_env_vars+=("LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY")
	if [ "$hot_s3_secret" = "$control_secret" ]; then control_secret_changed=yes; else hot_s3_secret_changed=yes; fi
fi

changed_env_csv=""
changed_env_json="[]"
if [ "${#changed_env_vars[@]}" -gt 0 ]; then
	changed_env_csv="$(
		IFS=','
		printf '%s' "${changed_env_vars[*]}"
	)"
	changed_env_json="$(printf '%s\n' "${changed_env_vars[@]}" | jq -R . | jq -s .)"
	note "detected changed runtime env vars: $changed_env_csv"
else
	note "no runtime env vars changed"
fi

control_secret_rv="$(jq -r '.metadata.resourceVersion // ""' "$work/control-secret.live.json")"
hot_s3_secret_rv="$(jq -r '.metadata.resourceVersion // ""' "$work/hot-secret.live.json")"
alert_env_json="$(jq -nc --argjson pending "$pending_alert_env_json" --argjson changed "$changed_env_json" "$JQ_LIB"'
	($pending + $changed) as $combined
	| [allowed_env_vars[] as $v | select(($combined | index($v)) != null) | $v]
')"
alert_env_csv="$(jq -r 'join(",")' <<<"$alert_env_json")"
alert_timestamp="${pending_alert_at:-$sync_timestamp}"

write_workload_patch() {
	local dest="$1" container="$2" image="$3" digest="$4" beside="${5:-[]}"
	jq -nc --argjson beside "$beside" --arg c "$container" --arg img "$image" --arg d "$digest" --arg t "$RELEASE_TAG" --arg s "$RELEASE_SHA" --arg m "$deploy_mode" '
		{metadata: {annotations: {"leptoskit.dev/release": $t, "leptoskit.dev/revision": $s, "leptoskit.dev/image-digest": $d, "leptoskit.dev/deploy-channel": $m}},
		 spec: {template: {
			metadata: {annotations: {"leptoskit.dev/release": $t, "leptoskit.dev/revision": $s, "leptoskit.dev/image-digest": $d, "leptoskit.dev/deploy-channel": $m}},
			spec: ({containers: [{name: $c, image: $img}]}
				+ if ($beside | length) > 0 then {initContainers: ($beside | map({name: ., image: $img}))} else {} end)}}}
	' >"$dest"
	chmod 600 "$dest"
}

write_workload_patch "$work/cluster-worker.patch.json" cluster-worker "$worker_image" "$WORKER_DIGEST"
[ "$build_worker_present" = yes ] && write_workload_patch "$work/build-worker.patch.json" build-worker "$builder_image" "$BUILDER_DIGEST" "$builder_beside"
[ "$notifications_configured" = yes ] && write_workload_patch "$work/hub.patch.json" hub "$notifications_image" "$NOTIFICATIONS_DIGEST"

last_secret_patch_error=""
try_patch_secret() {
	local ns="$1" name="$2" patch_file="$3" dry_run="${4:-}"
	local args=(--type=merge --patch-file "$patch_file")
	[ "$dry_run" = "server" ] && args+=(--dry-run=server)
	last_secret_patch_error=""
	if ! kubectl -n "$ns" patch secret "$name" "${args[@]}" >/dev/null 2>"$work/secret-patch.err"; then
		if grep -q '(Forbidden)' "$work/secret-patch.err"; then
			last_secret_patch_error="not authorized to patch Secret/$ns/$name"
		elif grep -q '(Unauthorized)' "$work/secret-patch.err"; then
			last_secret_patch_error="authentication failed while patching Secret/$ns/$name"
		elif grep -q '(NotFound)' "$work/secret-patch.err"; then
			last_secret_patch_error="Secret/$ns/$name was not found while patching"
		elif grep -q '(Conflict)' "$work/secret-patch.err"; then
			last_secret_patch_error="Secret/$ns/$name changed during patch; retry"
		else
			last_secret_patch_error="kubectl rejected the patch for Secret/$ns/$name"
		fi
		return 1
	fi
}

patch_secret() {
	try_patch_secret "$@" || fail "$last_secret_patch_error"
}

is_patch_conflict_err() {
	local err_file="$1"
	if grep -qiE '\((Forbidden|Unauthorized|NotFound)\)' "$err_file"; then
		return 1
	fi
	grep -qiE '\((Conflict|Invalid)\)|\b(409|422)\b|does not match|test (operation )?failed|not equal|missing path|nonexistent|object has been modified' "$err_file"
}

secret_unchanged_after_failed_patch() {
	local ns="$1" name="$2" before_file="$3"
	local check_file="$work/secret-verify-unchanged.json"
	if ! kubectl -n "$ns" get secret "$name" -o json >"$check_file" 2>/dev/null; then
		rm -f -- "$check_file"
		return 1
	fi
	chmod 600 "$check_file"
	local same=no
	if jq -e --slurpfile before "$before_file" '
		((.metadata.resourceVersion // "") == ($before[0].metadata.resourceVersion // ""))
		and ((.data // {}) == ($before[0].data // {}))
	' "$check_file" >/dev/null 2>&1; then
		same=yes
	fi
	rm -f -- "$check_file"
	[ "$same" = yes ]
}

job_state() {
	jq -er --arg sha "$RELEASE_SHA" --arg tag "$RELEASE_TAG" --arg digest "$CONTROL_DIGEST" --arg image "$control_image" --arg mode "$deploy_mode" '
		(.metadata.annotations // {}) as $a
		| (($a["leptoskit.dev/release"] // "") == $tag
			or ($mode == "release" and (($a["leptoskit.dev/release"] // "") == ("cloud-" + ($sha[0:12]))))) as $release_ok
		| if $a["leptoskit.dev/revision"] != $sha or ($release_ok | not) or $a["leptoskit.dev/control-digest"] != $digest then
			error("existing migration Job belongs to another release")
		  else . end
		| ((.spec.template.spec.containers // []) | map(select(.name == "migrate"))) as $m
		| if ($m | length) != 1 or $m[0].image != $image then error("existing migration Job does not run the released control image") else . end
		| (.status.conditions // []) as $c
		| if any($c[]; .type == "Complete" and .status == "True") then "complete"
		  elif any($c[]; .type == "Failed" and .status == "True") then "failed"
		  else "active" end
	' "$1"
}

dry_run_workload() {
	local kind="$1" ns="$2" name="$3" patch_file="$4" label
	label="$(kind_label "$kind")"
	if ! kubectl -n "$ns" patch "$kind" "$name" --type=strategic --patch-file "$patch_file" \
		--dry-run=server >/dev/null 2>"$work/dry-run.err"; then
		cat "$work/dry-run.err" >&2
		fail "server dry-run failed for $label/$ns/$name"
	fi
}

verify_smtp_preflight() {
	stage="preflight: smtp"
	if ! "$NOTIFIER_CMD" "$notify_auth_file" --verify-connectivity; then
		rm -f -- "$notify_auth_file"
		fail "TLS SMTP connectivity preflight failed; no Secret, Job, or Deployment was changed"
	fi
}

# Persist an intent marker BEFORE any Secret mutation using a guarded
# read-union-retry JSON Patch so a crash before/during Secret patching never
# loses the alert and concurrent out-of-band runs never drop an existing marker.
persist_pending_alert_annotations() {
	local attempt live_file="$work/pending-live.json" plan_file="$work/pending-plan.json" patch_file="$work/pending-alert-set.patch.json"
	for attempt in 1 2 3 4 5; do
		read_resource "$CONTROL_NAMESPACE" deployment control "$live_file" no
		chmod 600 "$live_file"
		jq -e --argjson changed "$changed_env_json" --arg ts "$sync_timestamp" "$JQ_LIB"'
			(.metadata.annotations | type == "object") as $has_ann
			| (.metadata.annotations // {}) as $ann
			| ($ann | has("leptoskit.dev/pending-secret-alert-env")) as $env_present
			| ($ann["leptoskit.dev/pending-secret-alert-env"] // null) as $env_raw
			| ($ann | has("leptoskit.dev/pending-secret-alert-at")) as $at_present
			| ($ann["leptoskit.dev/pending-secret-alert-at"] // null) as $at_raw
			| (.metadata.resourceVersion // "") as $rv
			| sanitize_env_csv($env_raw // "") as $cur_vars
			| valid_utc_timestamp($at_raw // "") as $cur_ts
			| (($cur_vars + $changed) as $combined
				| [allowed_env_vars[] as $v | select(($combined | index($v)) != null) | $v]) as $merged_vars
			| ($merged_vars | join(",")) as $merged_csv
			| (if $cur_ts != "" and $cur_ts > $ts then $cur_ts else $ts end) as $merged_ts
			| ($env_present and $at_present and ($env_raw == $merged_csv) and ($at_raw == $merged_ts)) as $already_matches
			| {
				already_matches: $already_matches,
				prior: {
					env_present: $env_present,
					env_raw: $env_raw,
					at_present: $at_present,
					at_raw: $at_raw
				},
				expected: {
					env_present: true,
					env_raw: $merged_csv,
					at_present: true,
					at_raw: $merged_ts
				},
				merged_vars: $merged_vars,
				merged_csv: $merged_csv,
				merged_ts: $merged_ts,
				patch: (
					(if $rv != "" then [{op: "test", path: "/metadata/resourceVersion", value: $rv}] else [] end)
					+ (if $env_present then [{op: "test", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-env", value: $env_raw}] else [] end)
					+ (if $at_present then [{op: "test", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-at", value: $at_raw}] else [] end)
					+ (if $has_ann then
						[
							{op: "add", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-env", value: $merged_csv},
							{op: "add", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-at", value: $merged_ts}
						]
					   else
						[
							{op: "add", path: "/metadata/annotations", value: {
								"leptoskit.dev/pending-secret-alert-env": $merged_csv,
								"leptoskit.dev/pending-secret-alert-at": $merged_ts
							}}
						]
					   end)
				)
			}
		' "$live_file" >"$plan_file" 2>"$work/pending-plan.err" || {
			cat "$work/pending-plan.err" >&2
			rm -f -- "$live_file" "$plan_file"
			fail "could not compute pending secret alert patch for Deployment/$CONTROL_NAMESPACE/control"
		}
		chmod 600 "$plan_file"
		rm -f -- "$live_file"

		if [ "$(jq -r '.already_matches' "$plan_file")" = "true" ]; then
			jq -c '.expected' "$plan_file" >"$work/pending-expected.json"
			chmod 600 "$work/pending-expected.json"
			alert_env_json="$(jq -c '.merged_vars' "$plan_file")"
			alert_env_csv="$(jq -r '.merged_csv' "$plan_file")"
			alert_timestamp="$(jq -r '.merged_ts' "$plan_file")"
			marker_written_by_this_run=no
			rm -f -- "$plan_file"
			return 0
		fi

		jq -c '.patch' "$plan_file" >"$patch_file"
		chmod 600 "$patch_file"
		if kubectl -n "$CONTROL_NAMESPACE" patch deployment control --type=json \
			--patch-file "$patch_file" >/dev/null 2>"$work/pending-alert-set.err"; then
			jq -c '.prior' "$plan_file" >"$work/pending-prior.json"
			jq -c '.expected' "$plan_file" >"$work/pending-expected.json"
			chmod 600 "$work/pending-prior.json" "$work/pending-expected.json"
			alert_env_json="$(jq -c '.merged_vars' "$plan_file")"
			alert_env_csv="$(jq -r '.merged_csv' "$plan_file")"
			alert_timestamp="$(jq -r '.merged_ts' "$plan_file")"
			marker_written_by_this_run=yes
			rm -f -- "$plan_file" "$patch_file"
			return 0
		fi
		rm -f -- "$plan_file" "$patch_file"
		if is_patch_conflict_err "$work/pending-alert-set.err" && [ "$attempt" -lt 5 ]; then
			note "pending secret alert metadata on Deployment/$CONTROL_NAMESPACE/control changed concurrently while persisting; re-reading and retrying (attempt ${attempt}/5)"
			continue
		fi
		cat "$work/pending-alert-set.err" >&2
		fail "could not persist pending secret alert metadata on Deployment/$CONTROL_NAMESPACE/control"
	done
	fail "could not persist pending secret alert metadata on Deployment/$CONTROL_NAMESPACE/control after concurrent retries"
}

# Revert ONLY the intent marker written by this run after proving no Secret was
# mutated, guarded by exact-value JSON Patch tests so a concurrent run's newer
# marker is never erased and any pre-existing prior pending marker is restored.
rollback_pending_alert_intent() {
	[ "$marker_written_by_this_run" = yes ] || return 0
	local patch_file="$work/pending-alert-rollback.patch.json"
	jq -nc --slurpfile exp "$work/pending-expected.json" --slurpfile prior "$work/pending-prior.json" '
		$exp[0] as $e | $prior[0] as $p
		| [
			{op: "test", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-env", value: $e.env_raw},
			{op: "test", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-at", value: $e.at_raw}
		]
		+ (if $p.env_present then
			[{op: "replace", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-env", value: $p.env_raw}]
		   else
			[{op: "remove", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-env"}]
		   end)
		+ (if $p.at_present then
			[{op: "replace", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-at", value: $p.at_raw}]
		   else
			[{op: "remove", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-at"}]
		   end)
	' >"$patch_file"
	chmod 600 "$patch_file"
	if kubectl -n "$CONTROL_NAMESPACE" patch deployment control --type=json \
		--patch-file "$patch_file" >/dev/null 2>"$work/pending-alert-rollback.err"; then
		note "reverted unused pending alert intent metadata from this run after proving Secret did not change"
	elif is_patch_conflict_err "$work/pending-alert-rollback.err"; then
		note "WARN: pending secret alert metadata on Deployment/$CONTROL_NAMESPACE/control changed concurrently during rollback; leaving newer marker intact"
	else
		note "WARN: could not revert unused pending alert intent metadata after failed Secret patch; leaving pending alert for retry"
	fi
	rm -f -- "$patch_file"
}

# Clear pending alert metadata ONLY after successful email delivery, using a
# guarded JSON Patch that tests exact env + timestamp values before removal.
# On 409/422 conflict, leaves the newer marker for a later run to deliver; on
# RBAC or other errors, fails loudly.
clear_pending_alert_annotations() {
	local patch_file="$work/pending-alert-clear.patch.json"
	jq -c '
		(if .env_present then [{op: "test", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-env", value: .env_raw}] else [] end)
		+ (if .at_present then [{op: "test", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-at", value: .at_raw}] else [] end)
		+ (if .env_present then [{op: "remove", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-env"}] else [] end)
		+ (if .at_present then [{op: "remove", path: "/metadata/annotations/leptoskit.dev~1pending-secret-alert-at"}] else [] end)
	' "$work/pending-expected.json" >"$patch_file"
	chmod 600 "$patch_file"
	if [ "$(jq 'length' "$patch_file")" -eq 0 ]; then
		rm -f -- "$patch_file"
		return 0
	fi
	if kubectl -n "$CONTROL_NAMESPACE" patch deployment control --type=json \
		--patch-file "$patch_file" >/dev/null 2>"$work/pending-alert-clear.err"; then
		rm -f -- "$patch_file"
		pass "cleared pending runtime secret alert metadata on Deployment/$CONTROL_NAMESPACE/control"
		return 0
	fi
	rm -f -- "$patch_file"
	if is_patch_conflict_err "$work/pending-alert-clear.err"; then
		if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
			printf '::warning::Delivered runtime secret change alert, but pending alert metadata on Deployment/%s/control changed concurrently; leaving newer marker for a later run to deliver.\n' "$CONTROL_NAMESPACE"
		else
			note "WARN: delivered runtime secret change alert, but pending alert metadata on Deployment/$CONTROL_NAMESPACE/control changed concurrently; leaving newer marker for a later run to deliver"
		fi
		return 0
	fi
	cat "$work/pending-alert-clear.err" >&2
	fail "delivered runtime secret change alert, but could not clear pending alert metadata on Deployment/$CONTROL_NAMESPACE/control"
}

# 6. Preflight mode (server-side dry-run only; zero persistence).
if [ "$preflight" = 1 ]; then
	stage="preflight: dry run"
	patch_secret "$CONTROL_NAMESPACE" "$control_secret" "$control_secret_patch" server
	if [ "$hot_s3_secret" != "$control_secret" ]; then
		patch_secret "$CONTROL_NAMESPACE" "$hot_s3_secret" "$hot_secret_patch" server
	fi
	note "preflight would patch Secret/$CONTROL_NAMESPACE/$control_secret and Secret/$CONTROL_NAMESPACE/$hot_s3_secret"

	read_resource "$CONTROL_NAMESPACE" job "$migration_job" "$work/preflight-migration.json" yes
	if [ -s "$work/preflight-migration.json" ]; then
		existing_state="$(job_state "$work/preflight-migration.json" 2>"$work/job-state.err")" || {
			cat "$work/job-state.err" >&2
			fail "Job/$CONTROL_NAMESPACE/$migration_job does not match this release; $migration_delete_hint"
		}
		[ "$existing_state" != "failed" ] || fail "migration Job/$CONTROL_NAMESPACE/$migration_job already failed; $migration_delete_hint"
		note "preflight would reuse migration Job/$CONTROL_NAMESPACE/$migration_job (state: $existing_state)"
	else
		kubectl -n "$CONTROL_NAMESPACE" create --dry-run=server -f "$work/migration-job.json" >/dev/null 2>"$work/dry-run-create.err" || {
			cat "$work/dry-run-create.err" >&2
			fail "server dry-run failed for migration Job/$CONTROL_NAMESPACE/$migration_job"
		}
		note "preflight would create migration Job/$CONTROL_NAMESPACE/$migration_job"
	fi

	dry_run_workload deployment "$CONTROL_NAMESPACE" control "$work/control-patch.json"
	dry_run_workload "$worker_kind" "$WORKER_NAMESPACE" cluster-worker "$work/cluster-worker.patch.json"
	if [ "$build_worker_present" = yes ]; then
		dry_run_workload "$builder_kind" "$WORKER_NAMESPACE" build-worker "$work/build-worker.patch.json"
	else
		note "SKIP Deployment/$WORKER_NAMESPACE/build-worker is not deployed"
	fi
	if [ "$notifications_configured" = yes ]; then
		dry_run_workload "$hub_kind" "$notifications_namespace" hub "$work/hub.patch.json"
	else
		note "SKIP Deployment/leptoskit-notifications/hub is not configured on cluster-worker"
	fi
	report_stops deployment "$CONTROL_NAMESPACE" control "$work/control.json"
	report_stops "$worker_kind" "$WORKER_NAMESPACE" cluster-worker "$work/cluster-worker.json"
	[ "$build_worker_present" = no ] || report_stops "$builder_kind" "$WORKER_NAMESPACE" build-worker "$work/build-worker.json"
	[ "$notifications_configured" = no ] || report_stops "$hub_kind" "$notifications_namespace" hub "$work/hub.json"
	if [ -n "$pending_alert_env_csv" ]; then
		note "preflight: Deployment/$CONTROL_NAMESPACE/control has a pending secret change alert ($pending_alert_env_csv)"
	fi
	if [ "$verify_smtp" = 1 ]; then
		verify_smtp_preflight
	fi
	rm -f -- "$notify_auth_file" "$work/control-secret.live.json" "$work/hot-secret.live.json"
	pass "preflight succeeded; no Secret, Job, or Deployment was changed"
	exit 0
fi

# Verify TLS SMTP connectivity & auth before mutating Secrets or workloads when an alert is due.
if [ "$verify_smtp" = 1 ] && [ "$notify_on_change" = 1 ] && [ -n "$alert_env_csv" ] && [ -n "$alert_recipient" ]; then
	verify_smtp_preflight
fi

# 7. Persist pending-alert intent BEFORE any Secret mutation (metadata-only
#    guarded JSON Patch, zero pod restarts) so a crash before/during Secret
#    patching or a later stage failure never loses the alert. Then patch only
#    changed Secrets and stamp resourceVersions onto Deployment/control's pod
#    template so Secret updates trigger a rollout.
stage="secrets"
if [ "$notify_on_change" = 1 ] && [ -n "$alert_recipient" ] && [ -n "$changed_env_csv" ]; then
	persist_pending_alert_annotations
fi

any_secret_mutated=no
if [ "$control_secret_changed" = yes ]; then
	if try_patch_secret "$CONTROL_NAMESPACE" "$control_secret" "$control_secret_patch"; then
		any_secret_mutated=yes
	else
		if [ "$marker_written_by_this_run" = yes ]; then
			if secret_unchanged_after_failed_patch "$CONTROL_NAMESPACE" "$control_secret" "$work/control-secret.live.json"; then
				rollback_pending_alert_intent
			else
				note "WARN: could not prove Secret/$CONTROL_NAMESPACE/$control_secret was unchanged after patch failure; preserving pending alert metadata for retry"
			fi
		fi
		fail "$last_secret_patch_error"
	fi
fi
if [ "$hot_s3_secret" != "$control_secret" ] && [ "$hot_s3_secret_changed" = yes ]; then
	if try_patch_secret "$CONTROL_NAMESPACE" "$hot_s3_secret" "$hot_secret_patch"; then
		any_secret_mutated=yes
	else
		if [ "$marker_written_by_this_run" = yes ]; then
			if [ "$any_secret_mutated" = no ] && secret_unchanged_after_failed_patch "$CONTROL_NAMESPACE" "$hot_s3_secret" "$work/hot-secret.live.json"; then
				rollback_pending_alert_intent
			else
				note "WARN: preserving pending alert metadata on Deployment/$CONTROL_NAMESPACE/control because Secret mutation state is non-empty or unverified"
			fi
		fi
		fail "$last_secret_patch_error"
	fi
fi
rm -f -- "$work/control-secret.live.json" "$work/hot-secret.live.json"
pass "updated auth, vault, SMTP, and hot-storage Secret fields"

read_secret_json "$CONTROL_NAMESPACE" "$control_secret" "$work/control-secret.after.json"
for key in "$auth_field" "$vault_field" smtp-url mail-from; do
	require_secret_key "$work/control-secret.after.json" "$key" "$control_secret"
done
control_secret_rv="$(jq -r '.metadata.resourceVersion // ""' "$work/control-secret.after.json")"
if [ "$hot_s3_secret" = "$control_secret" ]; then
	for key in "$s3_access_field" "$s3_secret_field"; do
		require_secret_key "$work/control-secret.after.json" "$key" "$control_secret"
	done
	hot_s3_secret_rv="$control_secret_rv"
else
	read_secret_json "$CONTROL_NAMESPACE" "$hot_s3_secret" "$work/hot-secret.after.json"
	for key in "$s3_access_field" "$s3_secret_field"; do
		require_secret_key "$work/hot-secret.after.json" "$key" "$hot_s3_secret"
	done
	hot_s3_secret_rv="$(jq -r '.metadata.resourceVersion // ""' "$work/hot-secret.after.json")"
fi
rm -f -- "$work/control-secret.after.json" "$work/hot-secret.after.json"
pass "verified patched Secret key names"

if [ -n "$control_secret_rv" ] || [ -n "$hot_s3_secret_rv" ] || [ -n "$changed_env_csv" ]; then
	jq -c --arg c_rv "$control_secret_rv" --arg s_rv "$hot_s3_secret_rv" --arg changed "$changed_env_csv" --arg ts "$sync_timestamp" '
		(if $changed != "" then
			.metadata.annotations += {
				"leptoskit.dev/last-secret-changed-env": $changed,
				"leptoskit.dev/last-secret-sync-at": $ts
			}
		else . end)
		| .spec.template.metadata.annotations += (
			(if $c_rv != "" then {"leptoskit.dev/control-secret-rv": $c_rv} else {} end)
			+ (if $s_rv != "" then {"leptoskit.dev/hot-s3-secret-rv": $s_rv} else {} end)
		)
	' "$work/control-patch.json" >"$work/control-patch.tmp"
	mv "$work/control-patch.tmp" "$work/control-patch.json"
	chmod 600 "$work/control-patch.json"
	if { [ -n "$control_secret_rv" ] && [ "$live_control_secret_rv" != "$control_secret_rv" ]; } ||
		{ [ -n "$hot_s3_secret_rv" ] && [ "$live_hot_s3_secret_rv" != "$hot_s3_secret_rv" ]; }; then
		control_up_to_date=no
	fi
fi

# 8. Resumable versioned migration Job before any Deployment patch.
stage="migration"
wait_for_migration() {
	local deadline=$((SECONDS + MIGRATION_TIMEOUT_SECONDS)) state
	while :; do
		read_resource "$CONTROL_NAMESPACE" job "$migration_job" "$work/migration-state.json" no
		state="$(job_state "$work/migration-state.json" 2>"$work/job-state.err")" || {
			cat "$work/job-state.err" >&2
			fail "migration Job/$CONTROL_NAMESPACE/$migration_job is mismatched; $migration_delete_hint"
		}
		case "$state" in
		complete)
			pass "migration Job/$CONTROL_NAMESPACE/$migration_job completed"
			return 0
			;;
		failed) fail "migration Job/$CONTROL_NAMESPACE/$migration_job failed; serving workloads were not modified; $migration_delete_hint" ;;
		active) ;;
		*) fail "migration Job/$CONTROL_NAMESPACE/$migration_job reported unknown state: $state" ;;
		esac
		[ "$SECONDS" -lt "$deadline" ] || fail "migration Job/$CONTROL_NAMESPACE/$migration_job timed out after ${MIGRATION_TIMEOUT_SECONDS}s"
		sleep "$MIGRATION_POLL_SECONDS"
	done
}

handle_existing_migration() {
	local existing_state
	existing_state="$(job_state "$work/existing-migration.json" 2>"$work/job-state.err")" || {
		cat "$work/job-state.err" >&2
		fail "Job/$CONTROL_NAMESPACE/$migration_job exists for a different release or image; $migration_delete_hint"
	}
	case "$existing_state" in
	complete) pass "reused completed migration Job/$CONTROL_NAMESPACE/$migration_job" ;;
	failed) fail "migration Job/$CONTROL_NAMESPACE/$migration_job already failed; $migration_delete_hint" ;;
	active)
		note "waiting for running migration Job/$CONTROL_NAMESPACE/$migration_job"
		wait_for_migration
		;;
	*) fail "migration Job/$CONTROL_NAMESPACE/$migration_job has unknown state: $existing_state" ;;
	esac
}

read_resource "$CONTROL_NAMESPACE" job "$migration_job" "$work/existing-migration.json" yes
if [ -s "$work/existing-migration.json" ]; then
	handle_existing_migration
elif ! kubectl -n "$CONTROL_NAMESPACE" create -f "$work/migration-job.json" >/dev/null 2>"$work/migration-create.err"; then
	if grep -q 'AlreadyExists' "$work/migration-create.err"; then
		read_resource "$CONTROL_NAMESPACE" job "$migration_job" "$work/existing-migration.json" no
		handle_existing_migration
	else
		cat "$work/migration-create.err" >&2
		fail "could not create migration Job/$CONTROL_NAMESPACE/$migration_job"
	fi
else
	pass "created migration Job/$CONTROL_NAMESPACE/$migration_job"
	wait_for_migration
fi

# 9. Roll out & verify workloads (Deployment or StatefulSet).
verify_workload() {
	local kind="$1" ns="$2" name="$3" container="$4" image="$5" digest="$6" smtp_secret="$7"
	local label dep_file="$work/$name.after.json" pods_file="$work/$name.pods.json"
	label="$(kind_label "$kind")"

	read_resource "$ns" "$kind" "$name" "$dep_file" no
	read_pods "$label/$ns/$name" "$ns" "$dep_file" "$pods_file"

	if ! jq -ers --arg k "$kind" --arg c "$container" --arg img "$image" --arg d "$digest" --arg s "$smtp_secret" "$JQ_LIB"'
		.[0] as $w | .[1] as $pods
		| ($w.spec.replicas // 1) as $desired
		| if ($w.metadata.generation // -1) != ($w.status.observedGeneration // -2) then error("controller has not observed latest generation")
		  elif ($desired | type) != "number" or $desired < 1 then error("workload has no running replicas")
		  elif ($w.status.updatedReplicas // 0) != $desired then error("not all replicas are updated")
		  elif ($w.status.readyReplicas // 0) != $desired then error("not all replicas are ready")
		  elif $k == "deployment" and (($w.status.unavailableReplicas // 0) != 0) then error("some replicas are unavailable")
		  elif $k == "statefulset" and (($w.status.currentReplicas // 0) != $desired) then error("not all StatefulSet replicas are current")
		  elif $k == "statefulset" and (($w.status.updateRevision // "") != "") and (($w.status.currentRevision // "") != "") and ($w.status.updateRevision != $w.status.currentRevision) then error("StatefulSet revision did not converge")
		  else . end
		| (($w.spec.template.spec.containers // []) | map(select(.name == $c))) as $tc
		| if ($tc | length) != 1 or $tc[0].image != $img then error("template container does not run " + $img) else . end
		| (if $s != "" then missing_smtp_refs($tc[0].env | env_map; $s; true) else [] end) as $_ts
		| ([($pods.items // [])[] | select((.metadata.deletionTimestamp // null) == null)]) as $live
		| (reduce $live[] as $p (0;
			($p.metadata.name // "<unnamed>") as $pn
			| if ($p.status.phase // "") != "Running" then error("pod " + $pn + " is not Running") else . end
			| (($p.spec.containers // []) | map(select(.name == $c))) as $pc
			| if ($pc | length) != 1 or $pc[0].image != $img then error("pod " + $pn + " does not run " + $img) else . end
			| (if $s != "" then missing_smtp_refs($pc[0].env | env_map; $s; true) else [] end) as $_ps
			| (($p.status.containerStatuses // []) | map(select(.name == $c))) as $cs
			| if ($cs | length) != 1 then error("pod " + $pn + " missing container status")
			  elif $cs[0].ready != true then error("pod " + $pn + " is not ready")
			  elif ($cs[0].state | has("running") | not) then error("pod " + $pn + " is not running")
			  elif ($cs[0].image != $img) and ((($cs[0].imageID // "") | contains($d)) | not) then
				error("pod " + $pn + " reports wrong image")
			  else . + 1 end)) as $verified
		| if $verified < $desired then error("only " + ($verified | tostring) + " ready pods, expected " + ($desired | tostring)) else true end
	' "$dep_file" "$pods_file" >/dev/null 2>"$work/verify.err"; then
		cat "$work/verify.err" >&2
		fail "$label/$ns/$name failed verification; prior completed targets remain serving (no automatic rollback)"
	fi
}

rollout_workload() {
	local kind="$1" ns="$2" name="$3" container="$4" image="$5" digest="$6" patch_file="$7" up_to_date="$8" smtp_secret="" label
	label="$(kind_label "$kind")"
	stage="rollout: $ns/$name"
	if [ "$up_to_date" = "yes" ]; then
		note "$label/$ns/$name already matches $RELEASE_TAG ($image); skipping patch"
	elif ! kubectl -n "$ns" patch "$kind" "$name" --type=strategic --patch-file "$patch_file" \
		>/dev/null 2>"$work/deployment-patch.err"; then
		cat "$work/deployment-patch.err" >&2
		fail "could not patch $label/$ns/$name; prior completed targets remain serving (no automatic rollback)"
	fi
	if ! kubectl -n "$ns" rollout status "${kind}/${name}" --timeout "$ROLLOUT_TIMEOUT" \
		>"$work/rollout.out" 2>"$work/rollout.err"; then
		cat "$work/rollout.err" >&2
		fail "$label/$ns/$name did not complete its rollout; prior completed targets remain serving (no automatic rollback)"
	fi
	[ "$ns" = "$CONTROL_NAMESPACE" ] && [ "$name" = "control" ] && smtp_secret="$control_secret"
	verify_workload "$kind" "$ns" "$name" "$container" "$image" "$digest" "$smtp_secret"
	pass "$label/$ns/$name is ready on $image"
}

rollout_workload deployment "$CONTROL_NAMESPACE" control control "$control_image" "$CONTROL_DIGEST" "$work/control-patch.json" "$control_up_to_date"
rollout_workload "$worker_kind" "$WORKER_NAMESPACE" cluster-worker cluster-worker "$worker_image" "$WORKER_DIGEST" "$work/cluster-worker.patch.json" "$worker_up_to_date"

if [ "$build_worker_present" = yes ]; then
	rollout_workload "$builder_kind" "$WORKER_NAMESPACE" build-worker build-worker "$builder_image" "$BUILDER_DIGEST" "$work/build-worker.patch.json" "$builder_up_to_date"
else
	note "SKIP Deployment/$WORKER_NAMESPACE/build-worker is not deployed; BUILDER_DIGEST has no in-cluster target"
fi

if [ "$notifications_configured" = yes ]; then
	rollout_workload "$hub_kind" "$notifications_namespace" hub hub "$notifications_image" "$NOTIFICATIONS_DIGEST" "$work/hub.patch.json" "$hub_up_to_date"
else
	note "SKIP Deployment/leptoskit-notifications/hub is not configured on cluster-worker; NOTIFICATIONS_DIGEST has no in-cluster target"
fi

# A worker that ends soon after it starts passes a rollout, and then no job
# is taken: look again once it has had time to end.
keeps_running() {
	local kind="$1" ns="$2" name="$3" label stopped
	label="$(kind_label "$kind")/$ns/$name"
	read_pods "$label" "$ns" "$work/$name.after.json" "$work/$name.settled.json"
	stops "$work/$name.settled.json" "$work/$name.after.json" "$work/$name.pods.json" >"$work/$name.stops" ||
		fail "cannot read the state of $label"
	stopped="$(sed -n -e 's/^stopped\t//p' -e 's/^restarting\t//p' "$work/$name.stops")"
	[ -z "$stopped" ] || {
		printf '%s\n' "$stopped" >&2
		fail "$label doesn't keep running on this release; what it does waits until it is fixed (no automatic rollback)"
	}
}

stage="verify: workers keep running"
sleep "$SETTLE_SECONDS"
keeps_running "$worker_kind" "$WORKER_NAMESPACE" cluster-worker
[ "$build_worker_present" = no ] || keeps_running "$builder_kind" "$WORKER_NAMESPACE" build-worker
[ "$notifications_configured" = no ] || keeps_running "$hub_kind" "$notifications_namespace" hub
pass "the workers kept running for ${SETTLE_SECONDS}s"

if [ "$verify_readyz" = 1 ]; then
	stage="verify: readyz"
	readyz_url="${control_origin%/}/readyz"
	readyz_ok=no
	for attempt in $(seq 1 "$READYZ_ATTEMPTS"); do
		if "$CURL_CMD" --fail --silent --show-error --max-time 10 --proto '=https' --output /dev/null "$readyz_url" 2>"$work/readyz.err"; then
			readyz_ok=yes
			break
		fi
		if [ "$attempt" -lt "$READYZ_ATTEMPTS" ]; then
			note "readyz attempt ${attempt}/${READYZ_ATTEMPTS} failed for ${readyz_url}; retrying in ${READYZ_SLEEP_SECONDS}s"
			sleep "$READYZ_SLEEP_SECONDS"
		fi
	done
	if [ "$readyz_ok" != yes ]; then
		cat "$work/readyz.err" >&2 || true
		fail "public readiness check failed after ${READYZ_ATTEMPTS} attempts: ${readyz_url}"
	fi
	pass "public readiness check succeeded: ${readyz_url}"
fi

stage="summary"
note "release $RELEASE_TAG ($RELEASE_SHA) is live (channel: $deploy_mode)"
[ "$allow_rollback" = 1 ] && note "  rollback from:  $expected_live_revision ($rollback_reason)"
note "  control:        $control_image"
note "  cluster-worker: $worker_image ($worker_label)"
[ "$build_worker_present" = yes ] && note "  build-worker:   $builder_image ($builder_label)"
[ "$notifications_configured" = yes ] && note "  hub:            $notifications_image ($hub_label)"
note "  migration:      Job/$CONTROL_NAMESPACE/$migration_job"
note "  changed env:    ${changed_env_csv:-none}"
[ -n "$pending_alert_env_csv" ] && note "  pending alert:  $pending_alert_env_csv"

summary "### Cloud production rollout (${RELEASE_TAG})"
summary ""
summary "| Field | Value |"
summary "| --- | --- |"
summary "| Release | \`${RELEASE_TAG}\` (\`${RELEASE_SHA}\`) |"
summary "| Channel | \`${deploy_mode}\` |"
if [ "$allow_rollback" = 1 ]; then
	summary "| Rollback from | \`${expected_live_revision}\` |"
	summary "| Rollback reason | ${rollback_reason} |"
fi
summary "| Changed runtime env vars | ${changed_env_csv:+\`${changed_env_csv}\`}${changed_env_csv:-none} |"
if [ -n "$pending_alert_env_csv" ]; then
	summary "| Pending alert env vars | \`${pending_alert_env_csv}\` |"
fi
summary "| Migration Job | \`Job/${CONTROL_NAMESPACE}/${migration_job}\` |"

if [ -n "$alert_env_csv" ]; then
	if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
		if [ -n "$changed_env_csv" ]; then
			printf '::notice::Cloud production runtime env vars changed during %s: %s\n' "$RELEASE_TAG" "$alert_env_csv"
		else
			printf '::notice::Delivering pending Cloud production runtime env var alert during %s: %s\n' "$RELEASE_TAG" "$alert_env_csv"
		fi
	fi
	if [ "$notify_on_change" = 1 ]; then
		stage="notify"
		if [ -z "$alert_recipient" ]; then
			if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
				printf '::warning::Runtime env vars changed (%s), but no alert recipient is set (configure repository variable LEPTOSKIT_CLOUD_ALERT_EMAIL).\n' "$alert_env_csv"
			else
				note "WARN: runtime env vars changed ($alert_env_csv), but no alert recipient is set"
			fi
		else
			run_url=""
			if [ -n "${GITHUB_SERVER_URL:-}" ] && [ -n "${GITHUB_REPOSITORY:-}" ] && [ -n "${GITHUB_RUN_ID:-}" ]; then
				run_url="${GITHUB_SERVER_URL}/${GITHUB_REPOSITORY}/actions/runs/${GITHUB_RUN_ID}"
			fi
			notify_source="deploy-cloud-release"
			[ "$deploy_mode" = "candidate" ] && notify_source="deploy-cloud-candidate"
			notify_event_file="$work/notify-event.json"
			jq -nc \
				--arg recipient "$alert_recipient" \
				--arg source "$notify_source" \
				--arg origin "$control_origin" \
				--arg release_tag "$RELEASE_TAG" \
				--arg trigger "${GITHUB_EVENT_NAME:-release}" \
				--arg actor "${GITHUB_ACTOR:-}" \
				--arg run_url "$run_url" \
				--arg timestamp "$alert_timestamp" \
				--arg c_rv "$control_secret_rv" \
				--arg s_rv "$hot_s3_secret_rv" \
				--argjson changed "$alert_env_json" \
				'{
					recipient: $recipient,
					source: $source,
					control_origin: $origin,
					release_tag: $release_tag,
					trigger: $trigger,
					actor: $actor,
					run_url: $run_url,
					timestamp: $timestamp,
					control_secret_rv: $c_rv,
					hot_s3_secret_rv: $s_rv,
					changed_env_vars: $changed
				}' >"$notify_event_file"
			chmod 600 "$notify_event_file"
			if ! "$NOTIFIER_CMD" "$notify_auth_file" "$notify_event_file"; then
				rm -f -- "$notify_auth_file" "$notify_event_file"
				fail "could not deliver private runtime secret change alert"
			fi
			rm -f -- "$notify_event_file"
			clear_pending_alert_annotations
		fi
	fi
fi
rm -f -- "$notify_auth_file"
