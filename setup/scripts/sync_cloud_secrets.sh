#!/usr/bin/env bash
# Synchronizes the six LeptosKit Cloud runtime credentials from 1Password into
# the existing cluster's discovered control and hot-storage Secrets, and rolls
# Deployment/leptoskit-cloud-control/control only when a Secret changed or SMTP
# secretKeyRefs are missing.
#
# Never modifies container images, never creates migration Jobs, never touches
# kube-system or leptoskit-notifications, and never writes secret values or
# secret hashes into logs, argv, or Kubernetes annotations. Pod restarts are
# driven exclusively by Kubernetes's opaque Secret `metadata.resourceVersion`.
#
# Inputs come exclusively from environment variables (never CLI arguments):
#   LK_DEPLOY_KUBECONFIG              raw kubeconfig YAML (inline CA + cert/key or token)
#   LK_RUNTIME_AUTH_KEYS              complete auth signing key ring, newest first
#   LK_RUNTIME_VAULT_KEYS             complete vault master key ring, newest first
#   LK_RUNTIME_S3_ACCESS_KEY_ID       hot object-storage access key ID
#   LK_RUNTIME_S3_SECRET_ACCESS_KEY   hot object-storage secret access key
#   LK_RUNTIME_SMTP_URL               production sign-in mail transport URL (TLS required)
#   LK_RUNTIME_MAIL_FROM              verified sign-in mail sender
#   LK_DEPLOY_PREFLIGHT               optional 0|1 (1 = server-side dry-run only)
#   LK_DEPLOY_VERIFY_READYZ           optional 0|1 (1 = probe https://<origin>/readyz after rollout)
#   LK_DEPLOY_VERIFY_SMTP             optional 0|1 (1 = verify TLS SMTP connectivity & auth with zero email sent during preflight, and before Secret mutation when an alert is due)
#   LK_DEPLOY_NOTIFY_ON_CHANGE        optional 0|1 (1 = send private TLS email alert when env vars change)
#   LK_DEPLOY_ALERT_EMAIL             optional recipient email (falls back to LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL)
#
# Usage:
#   setup/scripts/with_cloud_release_secrets.sh setup/scripts/sync_cloud_secrets.sh
#
# Operator contract and RBAC: docs/agents/cloud-release-rollouts.md
set -euo pipefail
umask 077

readonly CONTROL_NAMESPACE="leptoskit-cloud-control"
readonly ROLLOUT_TIMEOUT="300s"
readonly CURL_CMD="${CLOUD_RELEASE_CURL:-curl}"
readonly READYZ_ATTEMPTS="${CLOUD_RELEASE_READYZ_ATTEMPTS:-12}"
readonly READYZ_SLEEP_SECONDS="${CLOUD_RELEASE_READYZ_SLEEP_SECONDS:-5}"

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
readonly script_dir
readonly NOTIFIER_CMD="${CLOUD_RELEASE_NOTIFIER:-$script_dir/notify_cloud_secret_change.py}"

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
	LK_RUNTIME_SMTP_URL LK_RUNTIME_MAIL_FROM; do
	[ -n "${!name:-}" ] || fail "$name is required in the environment"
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
# kubectl or curl child inherits credentials or OP_SERVICE_ACCOUNT_TOKEN.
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

# Offline validation of runtime values before contacting the cluster. Never
# include any secret value in error messages.
validate_keyring() {
	local label="$1" ring="$2" entry id key seen_ids=","
	local -a entries
	IFS=',' read -r -a entries <<<"$ring"
	[ "${#entries[@]}" -ge 1 ] || fail "$label must contain at least one id:key pair"
	for entry in "${entries[@]}"; do
		[[ "$entry" =~ ^([A-Za-z0-9._-]+):([A-Za-z0-9_-]{32,})$ ]] ||
			fail "$label contains a malformed id:key entry (expected id:base64url with at least 32 chars)"
		id="${BASH_REMATCH[1]}"
		key="${BASH_REMATCH[2]}"
		case "$seen_ids" in
		*",$id,"*) fail "$label contains duplicate key ID" ;;
		esac
		seen_ids="${seen_ids}${id},"
	done
}

validate_keyring "auth-keys" "$auth_keys"
validate_keyring "vault-keys" "$vault_keys"

# Verify auth-keys and vault-keys never share key material.
IFS=',' read -r -a auth_entries <<<"$auth_keys"
IFS=',' read -r -a vault_entries <<<"$vault_keys"
for a_entry in "${auth_entries[@]}"; do
	a_key="${a_entry#*:}"
	for v_entry in "${vault_entries[@]}"; do
		v_key="${v_entry#*:}"
		[ "$a_key" != "$v_key" ] || fail "vault-keys must not reuse any key from auth-keys"
	done
done
unset auth_entries vault_entries a_entry v_entry a_key v_key

# Require TLS on SMTP transport and a valid email address in mail-from.
[[ "$smtp_url" != *[[:space:]]* ]] || fail "smtp-url must not contain whitespace"
case "$smtp_url" in
smtps://*) ;;
smtp://*)
	[[ "$smtp_url" =~ [?\&]tls=required(\&|$) ]] ||
		fail "smtp-url using smtp:// must enforce TLS with tls=required"
	;;
*)
	fail "smtp-url must use smtps:// or smtp://...?tls=required"
	;;
esac

bare_email_re='^[^[:space:]<>@]+@[^[:space:]<>@]+\.[^[:space:]<>@]+$'
named_email_re='^[^<>]*<[^[:space:]<>@]+@[^[:space:]<>@]+\.[^[:space:]<>@]+>$'
if ! [[ "$mail_from" =~ $bare_email_re ]] && ! [[ "$mail_from" =~ $named_email_re ]]; then
	fail "mail-from must be a verified email address (for example 'LeptosKit Cloud <sender@your-domain>')"
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/leptoskit-cloud-secrets-sync.XXXXXXXX")" || fail "could not create temp dir"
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
pass "kubeconfig and runtime secret formats validated offline"

# shellcheck disable=SC2016
readonly JQ_LIB='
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

# 1. Inspect Deployment/control (read-only) and discover Secret names.
stage="preflight: control"
if ! kubectl -n "$CONTROL_NAMESPACE" get deployment control -o json >"$work/control.json" 2>"$work/control-read.err"; then
	grep -q '(Forbidden)' "$work/control-read.err" && fail "not authorized to read Deployment/$CONTROL_NAMESPACE/control (403 Forbidden)"
	grep -q '(NotFound)' "$work/control-read.err" && fail "Deployment/$CONTROL_NAMESPACE/control was not found"
	fail "cannot read Deployment/$CONTROL_NAMESPACE/control (API error)"
fi

if ! control_meta="$(
	jq -er "$JQ_LIB"'
		if (.metadata.name // "") != "control" then error("expected Deployment/control")
		elif .spec.paused == true then error("Deployment/control is paused")
		elif ((.spec.replicas // 1) | type) != "number" or (.spec.replicas // 1) < 1 then error("Deployment/control has no running replicas")
		else . end
		| ((.spec.template.spec.containers // []) | map(select(.name == "control"))) as $m
		| if ($m | length) != 1 then error("Deployment/control must have exactly one container named control") else . end
		| $m[0] as $c
		| if ($c.args // []) != ["serve"] then error("container control must run exactly [\"serve\"]") else . end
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
		| {
			control_secret: $auth.name, hot_s3_secret: $s3a.name,
			auth_field: $auth.key, vault_field: $vault.key,
			s3_access_field: $s3a.key, s3_secret_field: $s3s.key,
			control_origin: ($env["LEPTOSKIT_CLOUD_ORIGIN"].value // ""),
			bootstrap_operator_email: ($env["LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL"].value // ""),
			control_image: $c.image,
			live_control_secret_rv: (.spec.template.metadata.annotations["leptoskit.dev/control-secret-rv"] // ""),
			live_hot_s3_secret_rv: (.spec.template.metadata.annotations["leptoskit.dev/hot-s3-secret-rv"] // ""),
			pending_alert_env_vars: sanitize_env_csv(.metadata.annotations["leptoskit.dev/pending-secret-alert-env"] // ""),
			pending_alert_at: valid_utc_timestamp(.metadata.annotations["leptoskit.dev/pending-secret-alert-at"] // ""),
			missing_smtp: $missing_smtp
		}
	' "$work/control.json" 2>"$work/control-meta.err"
)"; then
	cat "$work/control-meta.err" >&2
	fail "Deployment/$CONTROL_NAMESPACE/control failed validation"
fi

control_secret="$(jq -r '.control_secret' <<<"$control_meta")"
hot_s3_secret="$(jq -r '.hot_s3_secret' <<<"$control_meta")"
auth_field="$(jq -r '.auth_field' <<<"$control_meta")"
vault_field="$(jq -r '.vault_field' <<<"$control_meta")"
s3_access_field="$(jq -r '.s3_access_field' <<<"$control_meta")"
s3_secret_field="$(jq -r '.s3_secret_field' <<<"$control_meta")"
control_origin="$(jq -r '.control_origin' <<<"$control_meta")"
bootstrap_operator_email="$(jq -r '.bootstrap_operator_email' <<<"$control_meta")"
control_image="$(jq -r '.control_image' <<<"$control_meta")"
live_control_secret_rv="$(jq -r '.live_control_secret_rv' <<<"$control_meta")"
live_hot_s3_secret_rv="$(jq -r '.live_hot_s3_secret_rv' <<<"$control_meta")"
pending_alert_env_json="$(jq -c '.pending_alert_env_vars' <<<"$control_meta")"
pending_alert_env_csv="$(jq -r '.pending_alert_env_vars | join(",")' <<<"$control_meta")"
pending_alert_at="$(jq -r '.pending_alert_at' <<<"$control_meta")"
missing_smtp_count="$(jq -r '.missing_smtp | length' <<<"$control_meta")"
alert_recipient="$alert_email"
if [ -z "$alert_recipient" ] && [ -n "$bootstrap_operator_email" ]; then
	alert_recipient="$bootstrap_operator_email"
fi
if [ -n "$pending_alert_env_csv" ]; then
	note "detected pending runtime secret alert on Deployment/$CONTROL_NAMESPACE/control: $pending_alert_env_csv"
fi

if [ "$verify_readyz" = 1 ] && [ "$preflight" = 0 ]; then
	[[ "$control_origin" =~ ^https://[^/@[:space:]]+(/.*)?$ ]] ||
		fail "Deployment/$CONTROL_NAMESPACE/control must declare an https:// LEPTOSKIT_CLOUD_ORIGIN for /readyz verification"
fi

# 2. RBAC probes before any Secret read or mutation.
stage="preflight: rbac"
can_i() {
	local verb="$1" resource="$2" ns="$3" hint="${4:-}" answer
	if ! answer="$(kubectl auth can-i "$verb" "$resource" -n "$ns" 2>"$work/auth.err")"; then
		[ "$answer" = "no" ] && fail "not authorized to $verb $resource in $ns${hint:+; $hint}"
		fail "cannot check authorization for $verb $resource in $ns (API error)"
	fi
	[ "$answer" = "yes" ] || fail "not authorized to $verb $resource in $ns${hint:+; $hint}"
}

secret_rbac_hint="substitute the discovered Secret names ($control_secret, $hot_s3_secret) into resourceNames in setup/scripts/cloud_release_rbac.yaml and reapply"
can_i patch deployment/control "$CONTROL_NAMESPACE"
can_i watch deployments "$CONTROL_NAMESPACE"
can_i watch replicasets "$CONTROL_NAMESPACE"
for verb in get list watch; do can_i "$verb" pods "$CONTROL_NAMESPACE"; done
can_i get "secret/$control_secret" "$CONTROL_NAMESPACE" "$secret_rbac_hint"
can_i patch "secret/$control_secret" "$CONTROL_NAMESPACE" "$secret_rbac_hint"
if [ "$hot_s3_secret" != "$control_secret" ]; then
	can_i get "secret/$hot_s3_secret" "$CONTROL_NAMESPACE" "$secret_rbac_hint"
	can_i patch "secret/$hot_s3_secret" "$CONTROL_NAMESPACE" "$secret_rbac_hint"
fi

# 3. Read live Secrets (mode-0600 temp files), validate existing keys, prepare
#    merge patches, and detect exact field diffs without leaking values.
stage="preflight: secrets"
read_secret() {
	local name="$1" dest="$2"
	kubectl -n "$CONTROL_NAMESPACE" get secret "$name" -o json >"$dest" 2>"$work/secret-read.err" ||
		fail "cannot read Secret/$CONTROL_NAMESPACE/$name (authorization or API error)"
	chmod 600 "$dest"
}

require_secret_key() {
	local file="$1" key="$2" name="$3"
	jq -e --arg k "$key" '(.data // {}) | has($k)' "$file" >/dev/null ||
		fail "Secret/$name is missing expected key $key"
}

read_secret "$control_secret" "$work/control-secret.live.json"
require_secret_key "$work/control-secret.live.json" "$auth_field" "$control_secret"
require_secret_key "$work/control-secret.live.json" "$vault_field" "$control_secret"

if [ "$hot_s3_secret" = "$control_secret" ]; then
	cp "$work/control-secret.live.json" "$work/hot-secret.live.json"
	chmod 600 "$work/hot-secret.live.json"
else
	read_secret "$hot_s3_secret" "$work/hot-secret.live.json"
fi
require_secret_key "$work/hot-secret.live.json" "$s3_access_field" "$hot_s3_secret"
require_secret_key "$work/hot-secret.live.json" "$s3_secret_field" "$hot_s3_secret"

base64_value() { printf '%s' "$1" | base64 | tr -d '\n'; }

control_secret_patch="$work/control-secret.patch.json"
hot_secret_patch="$work/hot-secret.patch.json"
notify_auth_file="$work/notify-auth.json"
if [ "$verify_smtp" = 1 ] || { [ "$notify_on_change" = 1 ] && [ "$preflight" = 0 ]; }; then
	# Builtin printf pipes credentials over stdin so they never enter subprocess argv.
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

# Compare live Secret .data against desired patch file without printing values.
secret_key_differs() {
	local live_file="$1" patch_file="$2" key="$3"
	jq -e --slurpfile p "$patch_file" --arg k "$key" '
		((.data // {})[$k] // null) != (($p[0].data // {})[$k] // null)
	' "$live_file" >/dev/null
}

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
[ -n "$control_secret_rv" ] || fail "Secret/$CONTROL_NAMESPACE/$control_secret has no metadata.resourceVersion"
[ -n "$hot_s3_secret_rv" ] || fail "Secret/$CONTROL_NAMESPACE/$hot_s3_secret has no metadata.resourceVersion"
sync_timestamp="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
alert_env_json="$(jq -nc --argjson pending "$pending_alert_env_json" --argjson changed "$changed_env_json" "$JQ_LIB"'
	($pending + $changed) as $combined
	| [allowed_env_vars[] as $v | select(($combined | index($v)) != null) | $v]
')"
alert_env_csv="$(jq -r 'join(",")' <<<"$alert_env_json")"
alert_timestamp="${pending_alert_at:-$sync_timestamp}"

rm -f -- "$work/control-secret.live.json" "$work/hot-secret.live.json"

patch_secret() {
	local name="$1" patch_file="$2" dry_run="${3:-}"
	local args=(--type=merge --patch-file "$patch_file")
	[ "$dry_run" = "server" ] && args+=(--dry-run=server)
	if ! kubectl -n "$CONTROL_NAMESPACE" patch secret "$name" "${args[@]}" >/dev/null 2>"$work/secret-patch.err"; then
		grep -q '(Forbidden)' "$work/secret-patch.err" && fail "not authorized to patch Secret/$CONTROL_NAMESPACE/$name"
		grep -q '(Unauthorized)' "$work/secret-patch.err" && fail "authentication failed while patching Secret/$CONTROL_NAMESPACE/$name"
		grep -q '(NotFound)' "$work/secret-patch.err" && fail "Secret/$CONTROL_NAMESPACE/$name was not found while patching"
		grep -q '(Conflict)' "$work/secret-patch.err" && fail "Secret/$CONTROL_NAMESPACE/$name changed during patch; retry"
		fail "kubectl rejected the patch for Secret/$CONTROL_NAMESPACE/$name"
	fi
}

build_control_patch() {
	local c_rv="$1" s_rv="$2" dest="$3"
	local pending_env="" pending_ts=""
	if [ "$notify_on_change" = 1 ] && [ -n "$alert_recipient" ] && [ -n "$alert_env_csv" ]; then
		pending_env="$alert_env_csv"
		pending_ts="$alert_timestamp"
	fi
	jq -nc \
		--arg c_rv "$c_rv" \
		--arg s_rv "$s_rv" \
		--arg changed "$changed_env_csv" \
		--arg ts "$sync_timestamp" \
		--arg pending_env "$pending_env" \
		--arg pending_ts "$pending_ts" \
		--argjson missing_smtp "$(jq -c '.missing_smtp' <<<"$control_meta")" '
		(
			(if $changed != "" then
				{
					"leptoskit.dev/last-secret-changed-env": $changed,
					"leptoskit.dev/last-secret-sync-at": $ts
				}
			else {} end)
			+ (if $pending_env != "" then
				{
					"leptoskit.dev/pending-secret-alert-env": $pending_env,
					"leptoskit.dev/pending-secret-alert-at": $pending_ts
				}
			else {} end)
		) as $meta_ann
		| (if ($meta_ann | length) > 0 then {metadata: {annotations: $meta_ann}} else {} end)
		+ {
			spec: {
				template: ({
					metadata: {
						annotations: {
							"leptoskit.dev/control-secret-rv": $c_rv,
							"leptoskit.dev/hot-s3-secret-rv": $s_rv
						}
					}
				} + (if ($missing_smtp | length) > 0 then
					{spec: {containers: [{name: "control", env: $missing_smtp}]}}
				else {} end))
			}
		}
	' >"$dest"
	chmod 600 "$dest"
}

verify_smtp_preflight() {
	stage="preflight: smtp"
	if ! "$NOTIFIER_CMD" "$notify_auth_file" --verify-connectivity; then
		rm -f -- "$notify_auth_file"
		fail "TLS SMTP connectivity preflight failed; no Secret or Deployment was changed"
	fi
}

clear_pending_alert_annotations() {
	local patch_file="$work/pending-alert-clear.patch.json"
	cat >"$patch_file" <<'EOF'
{"metadata":{"annotations":{"leptoskit.dev/pending-secret-alert-env":null,"leptoskit.dev/pending-secret-alert-at":null}}}
EOF
	chmod 600 "$patch_file"
	if ! kubectl -n "$CONTROL_NAMESPACE" patch deployment control --type=merge \
		--patch-file "$patch_file" >/dev/null 2>"$work/pending-alert-clear.err"; then
		cat "$work/pending-alert-clear.err" >&2
		fail "delivered runtime secret change alert, but could not clear pending alert metadata on Deployment/$CONTROL_NAMESPACE/control"
	fi
	rm -f -- "$patch_file"
}

deliver_and_clear_alert() {
	stage="notify"
	if [ -z "$alert_recipient" ]; then
		if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
			printf '::warning::Runtime env vars changed (%s), but no alert recipient is set (configure repository variable LEPTOSKIT_CLOUD_ALERT_EMAIL).\n' "$alert_env_csv"
		else
			note "WARN: runtime env vars changed ($alert_env_csv), but no alert recipient is set"
		fi
		return 0
	fi
	local run_url="" notify_event_file="$work/notify-event.json"
	if [ -n "${GITHUB_SERVER_URL:-}" ] && [ -n "${GITHUB_REPOSITORY:-}" ] && [ -n "${GITHUB_RUN_ID:-}" ]; then
		run_url="${GITHUB_SERVER_URL}/${GITHUB_REPOSITORY}/actions/runs/${GITHUB_RUN_ID}"
	fi
	jq -nc \
		--arg recipient "$alert_recipient" \
		--arg source "sync-cloud-secrets" \
		--arg origin "$control_origin" \
		--arg trigger "${GITHUB_EVENT_NAME:-manual}" \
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
	pass "cleared pending runtime secret alert metadata on Deployment/$CONTROL_NAMESPACE/control"
}

write_audit_summary() {
	local mode_label="$1" status_label="$2"
	summary "### Cloud runtime secret sync (${mode_label})"
	summary ""
	summary "| Field | Value |"
	summary "| --- | --- |"
	summary "| Status | \`${status_label}\` |"
	summary "| Changed env vars | ${changed_env_csv:+\`${changed_env_csv}\`}${changed_env_csv:-none} |"
	if [ -n "$pending_alert_env_csv" ]; then
		summary "| Pending alert env vars | \`${pending_alert_env_csv}\` |"
	fi
	summary "| Control Secret RV | \`${control_secret_rv}\` |"
	summary "| Hot S3 Secret RV | \`${hot_s3_secret_rv}\` |"
	summary "| Timestamp (UTC) | \`${sync_timestamp}\` |"
}

# 4. Preflight mode (server-side dry-run only; zero persisted mutations).
if [ "$preflight" = 1 ]; then
	stage="preflight: dry run"
	if [ "$control_secret_changed" = yes ]; then
		patch_secret "$control_secret" "$control_secret_patch" server
		note "preflight: Secret/$CONTROL_NAMESPACE/$control_secret has changed fields and would be patched"
	else
		note "preflight: Secret/$CONTROL_NAMESPACE/$control_secret is already up to date"
	fi
	if [ "$hot_s3_secret" != "$control_secret" ]; then
		if [ "$hot_s3_secret_changed" = yes ]; then
			patch_secret "$hot_s3_secret" "$hot_secret_patch" server
			note "preflight: Secret/$CONTROL_NAMESPACE/$hot_s3_secret has changed fields and would be patched"
		else
			note "preflight: Secret/$CONTROL_NAMESPACE/$hot_s3_secret is already up to date"
		fi
	fi
	if [ "$control_secret_changed" = yes ] || [ "$hot_s3_secret_changed" = yes ] ||
		[ "$live_control_secret_rv" != "$control_secret_rv" ] ||
		[ "$live_hot_s3_secret_rv" != "$hot_s3_secret_rv" ] ||
		[ "$missing_smtp_count" -gt 0 ]; then
		build_control_patch "$control_secret_rv" "$hot_s3_secret_rv" "$work/control-patch.json"
		kubectl -n "$CONTROL_NAMESPACE" patch deployment control --type=strategic \
			--patch-file "$work/control-patch.json" --dry-run=server >/dev/null 2>"$work/dry-run.err" || {
			cat "$work/dry-run.err" >&2
			fail "server dry-run failed for Deployment/$CONTROL_NAMESPACE/control"
		}
		note "preflight: Deployment/$CONTROL_NAMESPACE/control would roll to pick up updated runtime Secrets"
		write_audit_summary "dry-run" "drift detected"
	else
		note "preflight: Deployment/$CONTROL_NAMESPACE/control already matches current Secret resourceVersions (no rollout needed)"
		write_audit_summary "dry-run" "in sync"
	fi
	if [ -n "$pending_alert_env_csv" ]; then
		note "preflight: Deployment/$CONTROL_NAMESPACE/control has a pending secret change alert ($pending_alert_env_csv)"
	fi
	if [ "$verify_smtp" = 1 ]; then
		verify_smtp_preflight
	fi
	rm -f -- "$notify_auth_file"
	pass "preflight succeeded; no Secret or Deployment was changed"
	exit 0
fi

# Verify TLS SMTP connectivity & auth before mutating Secrets or Deployment when an alert is due.
if [ "$verify_smtp" = 1 ] && [ "$notify_on_change" = 1 ] && [ -n "$alert_env_csv" ] && [ -n "$alert_recipient" ]; then
	verify_smtp_preflight
fi

# 5. Patch only Secrets whose target fields actually changed, then read back
#    their opaque Kubernetes resourceVersion.
stage="secrets"
if [ "$control_secret_changed" = yes ]; then
	patch_secret "$control_secret" "$control_secret_patch"
	pass "updated Secret/$CONTROL_NAMESPACE/$control_secret"
	read_secret "$control_secret" "$work/control-secret.after.json"
	for key in "$auth_field" "$vault_field" smtp-url mail-from; do
		require_secret_key "$work/control-secret.after.json" "$key" "$control_secret"
	done
	control_secret_rv="$(jq -r '.metadata.resourceVersion // ""' "$work/control-secret.after.json")"
	[ -n "$control_secret_rv" ] || fail "Secret/$CONTROL_NAMESPACE/$control_secret missing metadata.resourceVersion after patch"
	if [ "$hot_s3_secret" = "$control_secret" ]; then
		for key in "$s3_access_field" "$s3_secret_field"; do
			require_secret_key "$work/control-secret.after.json" "$key" "$control_secret"
		done
		hot_s3_secret_rv="$control_secret_rv"
	fi
	rm -f -- "$work/control-secret.after.json"
else
	note "Secret/$CONTROL_NAMESPACE/$control_secret already matches 1Password; skipping patch"
fi

if [ "$hot_s3_secret" != "$control_secret" ]; then
	if [ "$hot_s3_secret_changed" = yes ]; then
		patch_secret "$hot_s3_secret" "$hot_secret_patch"
		pass "updated Secret/$CONTROL_NAMESPACE/$hot_s3_secret"
		read_secret "$hot_s3_secret" "$work/hot-secret.after.json"
		for key in "$s3_access_field" "$s3_secret_field"; do
			require_secret_key "$work/hot-secret.after.json" "$key" "$hot_s3_secret"
		done
		hot_s3_secret_rv="$(jq -r '.metadata.resourceVersion // ""' "$work/hot-secret.after.json")"
		[ -n "$hot_s3_secret_rv" ] || fail "Secret/$CONTROL_NAMESPACE/$hot_s3_secret missing metadata.resourceVersion after patch"
		rm -f -- "$work/hot-secret.after.json"
	else
		note "Secret/$CONTROL_NAMESPACE/$hot_s3_secret already matches 1Password; skipping patch"
	fi
fi
rm -f -- "$control_secret_patch" "$hot_secret_patch"

# 6. Roll Deployment/control only when a Secret resourceVersion changed or SMTP
#    secretKeyRefs were missing. Never touches container images.
stage="rollout: $CONTROL_NAMESPACE/control"
needs_rollout=no
if [ "$control_secret_changed" = yes ] || [ "$hot_s3_secret_changed" = yes ] ||
	[ "$live_control_secret_rv" != "$control_secret_rv" ] ||
	[ "$live_hot_s3_secret_rv" != "$hot_s3_secret_rv" ] ||
	[ "$missing_smtp_count" -gt 0 ]; then
	needs_rollout=yes
fi

if [ "$needs_rollout" = no ]; then
	if [ -n "$alert_env_csv" ] && [ "$notify_on_change" = 1 ]; then
		if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
			printf '::notice::Delivering pending Cloud production runtime env var alert: %s\n' "$alert_env_csv"
		fi
		write_audit_summary "live" "in sync (delivering pending alert)"
		deliver_and_clear_alert
		rm -f -- "$notify_auth_file"
		pass "runtime Secrets and Deployment/$CONTROL_NAMESPACE/control are already in sync; delivered pending alert (no rollout needed)"
		exit 0
	fi
	rm -f -- "$notify_auth_file"
	write_audit_summary "live" "in sync (no changes)"
	pass "runtime Secrets and Deployment/$CONTROL_NAMESPACE/control are already in sync (no rollout needed)"
	exit 0
fi

build_control_patch "$control_secret_rv" "$hot_s3_secret_rv" "$work/control-patch.json"
if ! kubectl -n "$CONTROL_NAMESPACE" patch deployment control --type=strategic \
	--patch-file "$work/control-patch.json" >/dev/null 2>"$work/deployment-patch.err"; then
	cat "$work/deployment-patch.err" >&2
	fail "could not patch Deployment/$CONTROL_NAMESPACE/control"
fi

if ! kubectl -n "$CONTROL_NAMESPACE" rollout status deployment/control --timeout "$ROLLOUT_TIMEOUT" \
	>"$work/rollout.out" 2>"$work/rollout.err"; then
	cat "$work/rollout.err" >&2
	fail "Deployment/$CONTROL_NAMESPACE/control did not complete its rolling update"
fi

# Verify Deployment generation, replica counts, unchanged image, SMTP secretKeyRefs, and live pods.
kubectl -n "$CONTROL_NAMESPACE" get deployment control -o json >"$work/control.after.json" 2>"$work/read.err" ||
	fail "cannot read Deployment/$CONTROL_NAMESPACE/control after rollout"
selector="$(jq -er '(.spec.selector.matchLabels // {}) | if length == 0 then error("no matchLabels") else . end | to_entries | sort_by(.key) | map(.key + "=" + .value) | join(",")' "$work/control.after.json" 2>"$work/selector.err")" || {
	cat "$work/selector.err" >&2
	fail "Deployment/$CONTROL_NAMESPACE/control has no usable selector"
}
kubectl -n "$CONTROL_NAMESPACE" get pods -l "$selector" -o json >"$work/control.pods.json" 2>"$work/pods.err" ||
	fail "cannot read pods of Deployment/$CONTROL_NAMESPACE/control"

if ! jq -ers --arg img "$control_image" --arg s "$control_secret" --arg c_rv "$control_secret_rv" --arg s_rv "$hot_s3_secret_rv" "$JQ_LIB"'
	.[0] as $dep | .[1] as $pods
	| ($dep.spec.replicas // 1) as $desired
	| if ($dep.metadata.generation // -1) != ($dep.status.observedGeneration // -2) then error("controller has not observed latest generation")
	  elif ($desired | type) != "number" or $desired < 1 then error("Deployment has no running replicas")
	  elif ($dep.status.updatedReplicas // 0) != $desired then error("not all replicas are updated")
	  elif ($dep.status.readyReplicas // 0) != $desired then error("not all replicas are ready")
	  elif ($dep.status.unavailableReplicas // 0) != 0 then error("some replicas are unavailable")
	  elif ($dep.spec.template.metadata.annotations["leptoskit.dev/control-secret-rv"] // "") != $c_rv then error("control-secret-rv annotation did not update")
	  elif ($dep.spec.template.metadata.annotations["leptoskit.dev/hot-s3-secret-rv"] // "") != $s_rv then error("hot-s3-secret-rv annotation did not update")
	  else . end
	| (($dep.spec.template.spec.containers // []) | map(select(.name == "control"))) as $tc
	| if ($tc | length) != 1 or $tc[0].image != $img then error("template container image changed unexpectedly") else . end
	| missing_smtp_refs($tc[0].env | env_map; $s; true) as $_ts
	| ([($pods.items // [])[] | select((.metadata.deletionTimestamp // null) == null)]) as $live
	| (reduce $live[] as $p (0;
		($p.metadata.name // "<unnamed>") as $pn
		| if ($p.status.phase // "") != "Running" then error("pod " + $pn + " is not Running") else . end
		| (($p.spec.containers // []) | map(select(.name == "control"))) as $pc
		| if ($pc | length) != 1 or $pc[0].image != $img then error("pod " + $pn + " image mismatch") else . end
		| missing_smtp_refs($pc[0].env | env_map; $s; true) as $_ps
		| (($p.status.containerStatuses // []) | map(select(.name == "control"))) as $cs
		| if ($cs | length) != 1 then error("pod " + $pn + " missing container status")
		  elif $cs[0].ready != true then error("pod " + $pn + " is not ready")
		  elif ($cs[0].state | has("running") | not) then error("pod " + $pn + " is not running")
		  else . + 1 end)) as $verified
	| if $verified < $desired then error("only " + ($verified | tostring) + " ready pods, expected " + ($desired | tostring)) else true end
' "$work/control.after.json" "$work/control.pods.json" >/dev/null 2>"$work/verify.err"; then
	cat "$work/verify.err" >&2
	fail "Deployment/$CONTROL_NAMESPACE/control failed post-sync verification"
fi
pass "Deployment/$CONTROL_NAMESPACE/control rolled cleanly with updated runtime Secrets"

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

# 7. Audit notice, job summary, and private TLS email notification on change.
if [ -n "$alert_env_csv" ]; then
	if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
		if [ -n "$changed_env_csv" ]; then
			printf '::notice::Cloud production runtime env vars changed: %s\n' "$alert_env_csv"
		else
			printf '::notice::Delivering pending Cloud production runtime env var alert: %s\n' "$alert_env_csv"
		fi
	fi
	write_audit_summary "live" "updated"

	if [ "$notify_on_change" = 1 ]; then
		deliver_and_clear_alert
	fi
else
	write_audit_summary "live" "rolled (annotations/SMTP refs aligned)"
fi
rm -f -- "$notify_auth_file"
