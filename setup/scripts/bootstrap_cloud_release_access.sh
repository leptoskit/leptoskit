#!/usr/bin/env bash
# Automates one-time production release access setup for an installed LeptosKit
# Cloud cluster (RBAC discovery & application, dedicated mTLS client certificate
# and self-contained kubeconfig issuance, positive/negative RBAC verification,
# optional 1Password vault population, and optional deploy-runner variable).
#
# Never prints any secret, private key, kubeconfig, keyring, or credential to
# stdout, stderr, or process arguments.
#
# Usage:
#   setup/scripts/bootstrap_cloud_release_access.sh [options]
#
# See --help for options and docs/agents/cloud-release-rollouts.md for details.
set -euo pipefail
umask 077

readonly CONTROL_NAMESPACE="leptoskit-cloud-control"
readonly WORKER_NAMESPACE="kube-system"

kubectl_cmd="${CLOUD_RELEASE_KUBECTL:-kubectl}"
openssl_cmd="${CLOUD_RELEASE_OPENSSL:-openssl}"
op_cmd="${CLOUD_RELEASE_OP:-op}"
gh_cmd="${CLOUD_RELEASE_GH:-gh}"

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
readonly script_dir
readonly rbac_main="$script_dir/cloud_release_rbac.yaml"
readonly rbac_notif="$script_dir/cloud_release_rbac_notifications.yaml"

admin_ctx=""
api_server=""
subject="leptoskit-release"
expiration_seconds="7776000"
kubeconfig_in=""
kubeconfig_out=""
skip_csr=0
push_1password=0
vault_name="LeptosKit"
import_cluster_keyrings=0
generate_fresh_keyrings=0
deploy_runner=""
gh_repo="leptoskit/leptoskit"
dry_run=0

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

usage() {
	cat <<'EOF'
Usage: bootstrap_cloud_release_access.sh [options]

Automates one-time release access setup for an installed LeptosKit Cloud cluster:
  1. Verifies control, migration Job, cluster-worker, optional build-worker, and
     conditional notifications hub (Deployment or StatefulSet).
  2. Discovers Secret names from Deployment/control and applies least-privilege
     namespaced RBAC (with custom Secret names and notifications namespace).
  3. Issues a dedicated mTLS client certificate + self-contained kubeconfig for
     the release identity (or validates --kubeconfig-in).
  4. Runs positive and negative `kubectl auth can-i` checks with the release
     kubeconfig.
  5. Optionally stores Deployment/kubeconfig and Runtime/* items in 1Password
     (--push-1password) and configures LEPTOSKIT_DEPLOY_RUNNER (--deploy-runner).

Options:
  --api-server <https://host:6443>  Runner-reachable HTTPS Kubernetes API URL
  --admin-context <context>         Admin kubectl context (default: current-context)
  --subject <user>                  RBAC User / CSR CN (default: leptoskit-release)
  --expiration-seconds <seconds>    Client cert validity (default: 7776000 = 90d)
  --kubeconfig-in <path>            Use existing release kubeconfig (skip CSR)
  --kubeconfig-out <path>           Write assembled kubeconfig (mode 0600)
  --skip-csr                        Only discover workloads and apply RBAC
  --push-1password                  Upsert Deployment/Runtime items in 1Password via op
  --vault <name>                    1Password vault name (default: LeptosKit)
  --import-cluster-keyrings         Read existing auth/vault keyrings from cluster Secret
  --generate-fresh-keyrings         Generate fresh k1:... keyrings (brand-new install only)
  --deploy-runner <label>           Set GitHub Actions variable LEPTOSKIT_DEPLOY_RUNNER
  --repo <owner/repo>               GitHub repository (default: leptoskit/leptoskit)
  --dry-run                         Server dry-run RBAC only; make no persistent changes
  -h, --help                        Show this help

Runtime credentials for --push-1password come only from environment variables:
  LK_RUNTIME_AUTH_KEYS, LK_RUNTIME_VAULT_KEYS (unless imported or generated),
  LK_RUNTIME_S3_ACCESS_KEY_ID, LK_RUNTIME_S3_SECRET_ACCESS_KEY,
  LK_RUNTIME_SMTP_URL, LK_RUNTIME_MAIL_FROM.
EOF
}

while [ "$#" -gt 0 ]; do
	case "$1" in
	--api-server)
		[ "$#" -ge 2 ] || fail "--api-server requires a value"
		api_server="$2"
		shift 2
		;;
	--admin-context)
		[ "$#" -ge 2 ] || fail "--admin-context requires a value"
		admin_ctx="$2"
		shift 2
		;;
	--subject)
		[ "$#" -ge 2 ] || fail "--subject requires a value"
		subject="$2"
		shift 2
		;;
	--expiration-seconds)
		[ "$#" -ge 2 ] || fail "--expiration-seconds requires a value"
		expiration_seconds="$2"
		shift 2
		;;
	--kubeconfig-in)
		[ "$#" -ge 2 ] || fail "--kubeconfig-in requires a value"
		kubeconfig_in="$2"
		shift 2
		;;
	--kubeconfig-out)
		[ "$#" -ge 2 ] || fail "--kubeconfig-out requires a value"
		kubeconfig_out="$2"
		shift 2
		;;
	--skip-csr)
		skip_csr=1
		shift
		;;
	--push-1password)
		push_1password=1
		shift
		;;
	--vault)
		[ "$#" -ge 2 ] || fail "--vault requires a value"
		vault_name="$2"
		shift 2
		;;
	--import-cluster-keyrings)
		import_cluster_keyrings=1
		shift
		;;
	--generate-fresh-keyrings)
		generate_fresh_keyrings=1
		shift
		;;
	--deploy-runner)
		[ "$#" -ge 2 ] || fail "--deploy-runner requires a value"
		deploy_runner="$2"
		shift 2
		;;
	--repo)
		[ "$#" -ge 2 ] || fail "--repo requires a value"
		gh_repo="$2"
		shift 2
		;;
	--dry-run)
		dry_run=1
		shift
		;;
	-h | --help)
		usage
		exit 0
		;;
	*)
		fail "unknown argument: $1 (see --help)"
		;;
	esac
done

# Capture optional runtime credentials and scrub the environment immediately so
# kubectl/openssl/gh children never inherit them.
env_auth_keys="${LK_RUNTIME_AUTH_KEYS:-}"
env_vault_keys="${LK_RUNTIME_VAULT_KEYS:-}"
env_s3_access_key="${LK_RUNTIME_S3_ACCESS_KEY_ID:-}"
env_s3_secret_key="${LK_RUNTIME_S3_SECRET_ACCESS_KEY:-}"
env_smtp_url="${LK_RUNTIME_SMTP_URL:-}"
env_mail_from="${LK_RUNTIME_MAIL_FROM:-}"
unset LK_RUNTIME_AUTH_KEYS LK_RUNTIME_VAULT_KEYS \
	LK_RUNTIME_S3_ACCESS_KEY_ID LK_RUNTIME_S3_SECRET_ACCESS_KEY \
	LK_RUNTIME_SMTP_URL LK_RUNTIME_MAIL_FROM

# Validate inputs before contacting any external tool.
[[ "$subject" =~ ^[A-Za-z0-9][A-Za-z0-9._:-]{0,62}$ ]] ||
	fail "--subject '$subject' must be a valid Kubernetes username"
[[ "$expiration_seconds" =~ ^[1-9][0-9]*$ ]] ||
	fail "--expiration-seconds must be a positive integer"
if [ "$import_cluster_keyrings" = 1 ] && [ "$generate_fresh_keyrings" = 1 ]; then
	fail "--import-cluster-keyrings and --generate-fresh-keyrings are mutually exclusive"
fi
if [ -n "$kubeconfig_in" ] && [ ! -r "$kubeconfig_in" ]; then
	fail "--kubeconfig-in file is not readable: $kubeconfig_in"
fi
if [ "$skip_csr" = 0 ] && [ -z "$kubeconfig_in" ] && [ "$dry_run" = 0 ]; then
	[ -n "$api_server" ] ||
		fail "--api-server https://<host>:6443 is required when issuing a CSR (or pass --kubeconfig-in / --skip-csr)"
	[[ "$api_server" =~ ^https://[^/@[:space:]]+(/.*)?$ ]] ||
		fail "--api-server must be an https:// URL without embedded credentials"
	if [[ "$api_server" =~ ^https://(127\.|localhost([:/]|$)|\[::1\]) ]]; then
		fail "--api-server must not use a loopback address; supply the address reachable by the deploy runner"
	fi
	if [ -z "$kubeconfig_out" ] && [ "$push_1password" = 0 ]; then
		fail "specify --kubeconfig-out <path> or --push-1password so the issued kubeconfig is saved"
	fi
fi

for cmd in "$kubectl_cmd" jq base64 tr mktemp chmod rm grep; do
	command -v "$cmd" >/dev/null 2>&1 || fail "required command not found: $cmd"
done
if [ "$skip_csr" = 0 ] && [ -z "$kubeconfig_in" ] && [ "$dry_run" = 0 ]; then
	command -v "$openssl_cmd" >/dev/null 2>&1 || fail "required command not found: $openssl_cmd"
fi
if [ "$generate_fresh_keyrings" = 1 ]; then
	command -v "$openssl_cmd" >/dev/null 2>&1 || fail "required command not found: $openssl_cmd"
fi
if [ "$push_1password" = 1 ]; then
	command -v "$op_cmd" >/dev/null 2>&1 || fail "required command not found for --push-1password: $op_cmd"
fi
if [ -n "$deploy_runner" ]; then
	command -v "$gh_cmd" >/dev/null 2>&1 || fail "required command not found for --deploy-runner: $gh_cmd"
	[[ "$gh_repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] ||
		fail "--repo '$gh_repo' must be an owner/repo pair"
fi

[ -f "$rbac_main" ] || fail "missing RBAC manifest: $rbac_main"
[ -f "$rbac_notif" ] || fail "missing notifications RBAC manifest: $rbac_notif"

work="$(mktemp -d "${TMPDIR:-/tmp}/leptoskit-release-bootstrap.XXXXXXXX")" || fail "could not create temp dir"
chmod 700 "$work"

if [ -z "$admin_ctx" ]; then
	admin_ctx="$("$kubectl_cmd" config current-context 2>"$work/ctx.err")" || {
		cat "$work/ctx.err" >&2
		fail "could not determine current kubectl context; pass --admin-context"
	}
fi
note "admin context: $admin_ctx"
note "release identity: User/$subject"

admin_kubectl() {
	"$kubectl_cmd" --context "$admin_ctx" "$@"
}

kind_label() {
	case "$1" in
	deployment) printf 'Deployment' ;;
	statefulset) printf 'StatefulSet' ;;
	*) printf '%s' "$1" ;;
	esac
}

discover_workload() {
	local ns="$1" name="$2" dest="$3" required="$4"
	local dep_file="$work/discover-${ns}-${name}-dep.json"
	local sts_file="$work/discover-${ns}-${name}-sts.json"
	local has_dep=no has_sts=no

	if ! admin_kubectl -n "$ns" get deployment "$name" --ignore-not-found -o json >"$dep_file" 2>"$work/discover.err"; then
		grep -q '(NotFound)' "$work/discover.err" || fail "cannot read Deployment/$ns/$name: $(cat "$work/discover.err")"
		: >"$dep_file"
	fi
	[ -s "$dep_file" ] && has_dep=yes

	if ! admin_kubectl -n "$ns" get statefulset "$name" --ignore-not-found -o json >"$sts_file" 2>"$work/discover.err"; then
		grep -q '(NotFound)' "$work/discover.err" || fail "cannot read StatefulSet/$ns/$name: $(cat "$work/discover.err")"
		: >"$sts_file"
	fi
	[ -s "$sts_file" ] && has_sts=yes

	if [ "$has_dep" = yes ] && [ "$has_sts" = yes ]; then
		fail "both Deployment/$ns/$name and StatefulSet/$ns/$name exist; remove the obsolete workload first"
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
		[ "$required" = yes ] && fail "neither Deployment nor StatefulSet found for $ns/$name"
		printf 'none\n'
	fi
}

# 1. Inspect installed cluster workloads and Secret references.
stage="discover"
admin_kubectl -n "$CONTROL_NAMESPACE" get deployment control -o json >"$work/control.json" 2>"$work/control.err" || {
	cat "$work/control.err" >&2
	fail "Deployment/$CONTROL_NAMESPACE/control not found; bootstrap the platform before configuring release access"
}
admin_kubectl -n "$CONTROL_NAMESPACE" get job control-migrate -o json >"$work/migrate.json" 2>"$work/migrate.err" || {
	cat "$work/migrate.err" >&2
	fail "Job/$CONTROL_NAMESPACE/control-migrate not found; bootstrap the platform before configuring release access"
}

if ! control_meta="$(
	jq -er '
		def valid_secret_name($w):
			if (type != "string") or (length == 0) or (length > 253) or (test("^[a-z0-9]([-a-z0-9.]*[a-z0-9])?$") | not) then error($w + " names an invalid Secret") else . end;
		def env_map:
			reduce (. // [])[] as $e ({}; if ($e.name // "") != "" then . + {($e.name): $e} else . end);
		def secret_ref($env; $var):
			($env[$var].valueFrom.secretKeyRef // error("missing secretKeyRef for " + $var))
			| {name: (.name | valid_secret_name($var)), key: (.key // error("missing key for " + $var))};
		(.spec.template.spec.containers[] | select(.name == "control") | .env | env_map) as $env
		| secret_ref($env; "LEPTOSKIT_CLOUD_AUTH_KEYS") as $auth
		| secret_ref($env; "LEPTOSKIT_CLOUD_VAULT_KEYS") as $vault
		| secret_ref($env; "LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID") as $s3a
		| secret_ref($env; "LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY") as $s3s
		| if $auth.name != $vault.name then error("auth and vault keys must share one Secret")
		  elif $s3a.name != $s3s.name then error("S3 access and secret keys must share one Secret")
		  elif $auth.name == "control-app" or $s3a.name == "control-app" then error("refusing to grant access to CNPG Secret control-app")
		  else {
			control_secret: $auth.name,
			auth_key: $auth.key,
			vault_key: $vault.key,
			hot_s3_secret: $s3a.name,
			origin: ($env["LEPTOSKIT_CLOUD_ORIGIN"].value // "")
		  } end
	' "$work/control.json" 2>"$work/control-meta.err"
)"; then
	cat "$work/control-meta.err" >&2
	fail "could not discover control Secret references from Deployment/$CONTROL_NAMESPACE/control"
fi

control_secret="$(jq -r '.control_secret' <<<"$control_meta")"
auth_key_field="$(jq -r '.auth_key' <<<"$control_meta")"
vault_key_field="$(jq -r '.vault_key' <<<"$control_meta")"
hot_s3_secret="$(jq -r '.hot_s3_secret' <<<"$control_meta")"
control_origin="$(jq -r '.origin' <<<"$control_meta")"

worker_kind="$(discover_workload "$WORKER_NAMESPACE" cluster-worker "$work/cluster-worker.json" yes)"
builder_kind="$(discover_workload "$WORKER_NAMESPACE" build-worker "$work/build-worker.json" no)"

notif_config="$(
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
		  elif $ns.found and $host.found and $port.found then {configured: true, namespace: $ns.value}
		  else error("cluster-worker has partial --notifications-* arguments") end
	' "$work/cluster-worker.json" 2>"$work/notif-cfg.err"
)" || {
	cat "$work/notif-cfg.err" >&2
	fail "invalid notifications configuration on cluster-worker"
}
notifications_configured="$(jq -r 'if .configured then "yes" else "no" end' <<<"$notif_config")"
notifications_namespace="$(jq -r '.namespace' <<<"$notif_config")"

hub_kind="none"
if [ "$notifications_configured" = yes ]; then
	hub_kind="$(discover_workload "$notifications_namespace" hub "$work/hub.json" yes)"
fi

pass "discovered workloads: control (Deployment), cluster-worker ($(kind_label "$worker_kind"))$([ "$builder_kind" != none ] && printf ', build-worker (%s)' "$(kind_label "$builder_kind")")$([ "$notifications_configured" = yes ] && printf ', hub (%s in %s)' "$(kind_label "$hub_kind")" "$notifications_namespace")"
note "discovered Secrets: control=$control_secret, hot_s3=$hot_s3_secret"

# 2. Render & apply least-privilege namespaced RBAC.
stage="rbac"
if [ "$control_secret" = "$hot_s3_secret" ]; then
	secret_resource_names="[\"$control_secret\"]"
else
	secret_resource_names="[\"$control_secret\", \"$hot_s3_secret\"]"
fi

awk -v secrets="$secret_resource_names" -v subj="$subject" '
	/^    resourceNames: \["control-secrets", "object-storage"\]$/ {
		print "    resourceNames: " secrets
		next
	}
	/^    name: leptoskit-release$/ {
		print "    name: " subj
		next
	}
	{ print }
' "$rbac_main" >"$work/rbac-main.yaml"

admin_kubectl apply --dry-run=server -f "$work/rbac-main.yaml" >/dev/null 2>"$work/rbac-dry.err" || {
	cat "$work/rbac-dry.err" >&2
	fail "server dry-run failed for main release RBAC"
}
if [ "$dry_run" = 0 ]; then
	admin_kubectl apply -f "$work/rbac-main.yaml" >/dev/null 2>"$work/rbac-apply.err" || {
		cat "$work/rbac-apply.err" >&2
		fail "could not apply main release RBAC"
	}
	pass "applied least-privilege release RBAC for $CONTROL_NAMESPACE and $WORKER_NAMESPACE"
else
	note "dry-run: verified server admission for main release RBAC"
fi

if [ "$notifications_configured" = yes ]; then
	awk -v ns="$notifications_namespace" -v subj="$subject" '
		/^  namespace: leptoskit-notifications$/ {
			print "  namespace: " ns
			next
		}
		/^    name: leptoskit-release$/ {
			print "    name: " subj
			next
		}
		{ print }
	' "$rbac_notif" >"$work/rbac-notif.yaml"
	admin_kubectl apply --dry-run=server -f "$work/rbac-notif.yaml" >/dev/null 2>"$work/rbac-notif-dry.err" || {
		cat "$work/rbac-notif-dry.err" >&2
		fail "server dry-run failed for notifications release RBAC"
	}
	if [ "$dry_run" = 0 ]; then
		admin_kubectl apply -f "$work/rbac-notif.yaml" >/dev/null 2>"$work/rbac-notif-apply.err" || {
			cat "$work/rbac-notif-apply.err" >&2
			fail "could not apply notifications release RBAC"
		}
		pass "applied least-privilege notifications release RBAC for $notifications_namespace"
	else
		note "dry-run: verified server admission for notifications release RBAC"
	fi
fi

# 3. Issue or load the release kubeconfig.
release_kubeconfig=""
cert_enddate=""
if [ -n "$kubeconfig_in" ]; then
	stage="kubeconfig"
	release_kubeconfig="$work/release.kubeconfig"
	cp "$kubeconfig_in" "$release_kubeconfig"
	chmod 600 "$release_kubeconfig"
	pass "loaded existing release kubeconfig from $kubeconfig_in"
elif [ "$skip_csr" = 0 ] && [ "$dry_run" = 0 ]; then
	stage="csr"
	csr_name="leptoskit-release-$(date -u +%Y%m%d%H%M%S)"
	"$openssl_cmd" req -new -newkey rsa:3072 -nodes -subj "/CN=${subject}" \
		-keyout "$work/client.key" -out "$work/client.csr" >/dev/null 2>"$work/openssl.err" || {
		cat "$work/openssl.err" >&2
		fail "openssl failed to generate client key and CSR"
	}
	chmod 600 "$work/client.key"
	request_b64="$("$openssl_cmd" base64 -A -in "$work/client.csr")"

	cat >"$work/csr.yaml" <<EOF
apiVersion: certificates.k8s.io/v1
kind: CertificateSigningRequest
metadata:
  name: ${csr_name}
spec:
  signerName: kubernetes.io/kube-apiserver-client
  request: ${request_b64}
  expirationSeconds: ${expiration_seconds}
  usages: ["client auth"]
EOF

	admin_kubectl create -f "$work/csr.yaml" >/dev/null 2>"$work/csr-create.err" || {
		cat "$work/csr-create.err" >&2
		fail "could not create CertificateSigningRequest/$csr_name"
	}
	observed_request="$(admin_kubectl get csr "$csr_name" -o jsonpath='{.spec.request}')"
	[ "$observed_request" = "$request_b64" ] ||
		fail "pending CSR $csr_name payload did not match locally generated CSR; refusing to approve"

	admin_kubectl certificate approve "$csr_name" >/dev/null 2>"$work/csr-approve.err" || {
		cat "$work/csr-approve.err" >&2
		fail "could not approve CertificateSigningRequest/$csr_name"
	}
	admin_kubectl wait --for='jsonpath={.status.certificate}' "csr/$csr_name" --timeout=90s >/dev/null 2>"$work/csr-wait.err" || {
		cat "$work/csr-wait.err" >&2
		fail "timed out waiting for signed certificate on csr/$csr_name"
	}
	admin_kubectl get csr "$csr_name" -o jsonpath='{.status.certificate}' |
		"$openssl_cmd" base64 -d -A >"$work/client.crt"
	chmod 600 "$work/client.crt"
	cert_enddate="$("$openssl_cmd" x509 -in "$work/client.crt" -noout -enddate)"
	pass "issued client certificate for CN=$subject ($cert_enddate)"

	stage="kubeconfig"
	ca_b64="$(admin_kubectl config view --minify --flatten --raw -o jsonpath='{.clusters[0].cluster.certificate-authority-data}')"
	[ -n "$ca_b64" ] || fail "admin context has no inline certificate-authority-data"
	printf '%s' "$ca_b64" | "$openssl_cmd" base64 -d -A >"$work/cluster-ca.crt"
	chmod 600 "$work/cluster-ca.crt"

	release_kubeconfig="$work/release.kubeconfig"
	"$kubectl_cmd" --kubeconfig "$release_kubeconfig" config set-cluster leptoskit-production \
		--server="$api_server" --certificate-authority="$work/cluster-ca.crt" --embed-certs=true >/dev/null
	"$kubectl_cmd" --kubeconfig "$release_kubeconfig" config set-credentials "$subject" \
		--client-certificate="$work/client.crt" --client-key="$work/client.key" --embed-certs=true >/dev/null
	"$kubectl_cmd" --kubeconfig "$release_kubeconfig" config set-context "$subject" \
		--cluster=leptoskit-production --user="$subject" --namespace="$CONTROL_NAMESPACE" >/dev/null
	"$kubectl_cmd" --kubeconfig "$release_kubeconfig" config use-context "$subject" >/dev/null
	chmod 600 "$release_kubeconfig"

	"$kubectl_cmd" --kubeconfig "$release_kubeconfig" auth whoami >/dev/null 2>"$work/whoami.err" || {
		cat "$work/whoami.err" >&2
		fail "newly assembled release kubeconfig failed auth whoami against $api_server"
	}
	pass "assembled self-contained release kubeconfig and verified auth whoami"
fi

# 4. Verify positive and negative RBAC bounds with the release kubeconfig.
if [ -n "$release_kubeconfig" ] && [ "$dry_run" = 0 ]; then
	stage="verify-rbac"
	expect_can_i() {
		local expected="$1" verb="$2" resource="$3" ns="${4:-}" ans
		local args=(--kubeconfig "$release_kubeconfig" auth can-i "$verb" "$resource")
		[ -n "$ns" ] && args+=(-n "$ns")
		ans="$("$kubectl_cmd" "${args[@]}" 2>/dev/null || true)"
		if [ "$ans" != "$expected" ]; then
			fail "RBAC check failed: can-i $verb $resource${ns:+ -n $ns} returned '${ans:-error}', expected '$expected'"
		fi
	}

	expect_can_i yes patch deployment/control "$CONTROL_NAMESPACE"
	expect_can_i yes create jobs.batch "$CONTROL_NAMESPACE"
	expect_can_i yes get "secret/$control_secret" "$CONTROL_NAMESPACE"
	expect_can_i yes patch "secret/$control_secret" "$CONTROL_NAMESPACE"
	expect_can_i yes get "secret/$hot_s3_secret" "$CONTROL_NAMESPACE"
	expect_can_i yes patch "secret/$hot_s3_secret" "$CONTROL_NAMESPACE"
	expect_can_i yes patch "${worker_kind}/cluster-worker" "$WORKER_NAMESPACE"
	[ "$builder_kind" = none ] || expect_can_i yes patch "${builder_kind}/build-worker" "$WORKER_NAMESPACE"
	[ "$notifications_configured" != yes ] || expect_can_i yes patch "${hub_kind}/hub" "$notifications_namespace"

	expect_can_i no get secret/control-app "$CONTROL_NAMESPACE"
	expect_can_i no patch secret/control-app "$CONTROL_NAMESPACE"
	expect_can_i no list secrets "$CONTROL_NAMESPACE"
	expect_can_i no delete jobs.batch "$CONTROL_NAMESPACE"
	expect_can_i no create jobs.batch "$WORKER_NAMESPACE"
	expect_can_i no create clusterrolebindings.rbac.authorization.k8s.io

	pass "verified least-privilege RBAC (all positive grants allowed; control-app, secrets/list, delete, kube-system jobs, and cluster-wide grants denied)"

	if [ -n "$kubeconfig_out" ]; then
		install -m 600 "$release_kubeconfig" "$kubeconfig_out"
		pass "wrote mode-0600 release kubeconfig to $kubeconfig_out"
	fi
fi

# 5. Optional 1Password vault population (stdin JSON templates; zero secret argv).
if [ "$push_1password" = 1 ] && [ "$dry_run" = 0 ]; then
	stage="1password"
	vault_id="$("$op_cmd" vault list --format json 2>"$work/op.err" | jq -r --arg v "$vault_name" '.[] | select(.name == $v) | .id' | head -n 1)"
	if [ -z "$vault_id" ]; then
		"$op_cmd" vault create "$vault_name" >/dev/null 2>"$work/op.err" || {
			cat "$work/op.err" >&2
			fail "1Password vault '$vault_name' does not exist and could not be created"
		}
		pass "created 1Password vault $vault_name"
	fi

	upsert_op_note() {
		local title="$1" fields_json="$2" existing_id payload_file
		payload_file="$work/op-${title}.json"
		existing_id="$("$op_cmd" item list --vault "$vault_name" --format json 2>"$work/op.err" | jq -r --arg t "$title" '.[] | select(.title == $t) | .id' | head -n 1)"
		jq -nc --arg title "$title" --argjson fields "$fields_json" '
			{title: $title, category: "SECURE_NOTE", fields: $fields}
		' >"$payload_file"
		chmod 600 "$payload_file"
		if [ -n "$existing_id" ]; then
			"$op_cmd" item edit "$existing_id" --vault "$vault_name" --template "$payload_file" >/dev/null 2>"$work/op.err" || {
				cat "$work/op.err" >&2
				fail "could not update 1Password item $vault_name/$title"
			}
			pass "updated 1Password item $vault_name → $title"
		else
			"$op_cmd" item create --vault "$vault_name" --template "$payload_file" >/dev/null 2>"$work/op.err" || {
				cat "$work/op.err" >&2
				fail "could not create 1Password item $vault_name/$title"
			}
			pass "created 1Password item $vault_name → $title"
		fi
		rm -f "$payload_file"
	}

	if [ -n "$release_kubeconfig" ]; then
		dep_fields="$(jq -Rs '[{id:"kubeconfig",label:"kubeconfig",type:"CONCEALED",value:.}]' "$release_kubeconfig")"
		upsert_op_note "Deployment" "$dep_fields"
		unset dep_fields
	fi

	auth_val="$env_auth_keys"
	vault_val="$env_vault_keys"
	if [ "$import_cluster_keyrings" = 1 ]; then
		auth_val="$(admin_kubectl -n "$CONTROL_NAMESPACE" get secret "$control_secret" -o json |
			jq -er --arg k "$auth_key_field" '.data[$k]' | base64 -d)"
		vault_val="$(admin_kubectl -n "$CONTROL_NAMESPACE" get secret "$control_secret" -o json |
			jq -er --arg k "$vault_key_field" '.data[$k]' | base64 -d)"
	elif [ "$generate_fresh_keyrings" = 1 ]; then
		auth_val="k1:$("$openssl_cmd" rand -base64 32 | tr '+/' '-_' | tr -d '=\n')"
		vault_val="k1:$("$openssl_cmd" rand -base64 32 | tr '+/' '-_' | tr -d '=\n')"
	fi

	if [ -n "$auth_val" ] || [ -n "$vault_val" ] || [ -n "$env_s3_access_key" ] || [ -n "$env_s3_secret_key" ] || [ -n "$env_smtp_url" ] || [ -n "$env_mail_from" ]; then
		for required_runtime in auth_val vault_val env_s3_access_key env_s3_secret_key env_smtp_url env_mail_from; do
			[ -n "${!required_runtime}" ] ||
				fail "partial Runtime credentials supplied; provide all six fields (auth-keys, vault-keys, LK_RUNTIME_S3_ACCESS_KEY_ID, LK_RUNTIME_S3_SECRET_ACCESS_KEY, LK_RUNTIME_SMTP_URL, LK_RUNTIME_MAIL_FROM)"
		done
		runtime_fields="$(
			jq -nc \
				--arg a "$auth_val" \
				--arg v "$vault_val" \
				--arg si "$env_s3_access_key" \
				--arg ss "$env_s3_secret_key" \
				--arg su "$env_smtp_url" \
				--arg mf "$env_mail_from" '
				[
					{id:"auth-keys",label:"auth-keys",type:"CONCEALED",value:$a},
					{id:"vault-keys",label:"vault-keys",type:"CONCEALED",value:$v},
					{id:"s3-access-key-id",label:"s3-access-key-id",type:"CONCEALED",value:$si},
					{id:"s3-secret-access-key",label:"s3-secret-access-key",type:"CONCEALED",value:$ss},
					{id:"smtp-url",label:"smtp-url",type:"CONCEALED",value:$su},
					{id:"mail-from",label:"mail-from",type:"CONCEALED",value:$mf}
				]'
		)"
		upsert_op_note "Runtime" "$runtime_fields"
		unset runtime_fields
	fi
	unset auth_val vault_val env_auth_keys env_vault_keys env_s3_access_key env_s3_secret_key env_smtp_url env_mail_from
fi

# 6. Optional GitHub Actions deploy-runner variable.
if [ -n "$deploy_runner" ] && [ "$dry_run" = 0 ]; then
	stage="github"
	"$gh_cmd" variable set LEPTOSKIT_DEPLOY_RUNNER --repo "$gh_repo" --body "$deploy_runner" >/dev/null 2>"$work/gh.err" || {
		cat "$work/gh.err" >&2
		fail "could not set LEPTOSKIT_DEPLOY_RUNNER variable on $gh_repo"
	}
	pass "set Actions variable LEPTOSKIT_DEPLOY_RUNNER=$deploy_runner on $gh_repo"
fi

stage="summary"
note ""
note "Cloud release access bootstrap complete."
[ -n "$cert_enddate" ] && note "  certificate expiry: $cert_enddate (schedule renewal before this date)"
[ -n "$control_origin" ] && note "  control origin:     $control_origin"
note "Remaining one-time steps (if not already done):"
note "  1. Create 1Password Service Account 'LeptosKit GitHub Deploy' with Read Items on vault '$vault_name' only."
note "  2. Save its token as environment secret OP_SERVICE_ACCOUNT_TOKEN on GitHub environment 'cloud-production'."
note "  3. Verify with: gh workflow run deploy-cloud-release.yml --ref main -f preflight_only=true ..."
