#!/usr/bin/env bash
# Loads the Kamal configuration `lk infra` releases with into a real Kamal,
# and checks the commands Kamal derives from it.
#
#   services_deploy_kamal.sh
#
# The configurations are the insta snapshots `leptoskit_cli`'s infra tests
# pin, so what Kamal reads here is exactly what `runtime::kamal` writes:
# `managed_kamal` (no services) and `managed_services` (two process services,
# one public, and a remote one). `kamal config` parses and validates each one
# without a host; the Ruby below asks Kamal for the `docker run` and
# kamal-proxy options of each role, which is where the §8 claims of
# docs/agents/services.md land.
set -euo pipefail

repository="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
snapshots="$repository/crates/leptoskit_cli/src/infra/snapshots"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

fail() {
	echo "FAIL $*" >&2
	exit 1
}

pass() {
	echo "PASS $*"
}

# An insta snapshot's body: everything after its front matter.
body() {
	awk 'found { print } /^---$/ { seen++; if (seen == 2) found = 1 }' "$1"
}

kamal version

# Each configuration, with the snapshot of the secrets file `lk infra`
# writes beside it.
for pair in managed_kamal:managed_secret_references managed_services:managed_services_secret_references; do
	name="${pair%%:*}"
	secrets="${pair#*:}"
	dir="$work/$name"
	mkdir -p "$dir/.kamal"
	body "$snapshots/leptoskit_cli__infra__tests__$name.snap" >"$dir/release.yml"
	body "$snapshots/leptoskit_cli__infra__tests__$secrets.snap" >"$dir/.kamal/secrets"
	[ -s "$dir/release.yml" ] && [ -s "$dir/.kamal/secrets" ] || fail "$name: empty snapshot"

	grep -q '^{' "$dir/release.yml" || fail "$name: release.yml isn't the configuration"
	grep -q '^[A-Z_][A-Z0-9_]*=' "$dir/.kamal/secrets" || fail "$name: .kamal/secrets isn't a secrets file"
	printf '#!/bin/bash\n' >"$dir/db-init.sh"
	: >"$dir/nats.conf"
	# The names the file reads from the environment, to give them values.
	grep -o '^[A-Z_][A-Z0-9_]*=\$[A-Z_][A-Z0-9_]*$' "$dir/.kamal/secrets" | cut -d= -f1 >"$dir/names"
	[ -s "$dir/names" ] || fail "$name: the secrets file reads nothing from the environment"
done

# Every secret a configuration's file refers to, with a placeholder value,
# in a subshell of its own so one configuration's values never reach the
# other's.
with_secrets() {
	local dir="$1"
	shift
	(
		cd "$dir"
		while IFS= read -r variable; do
			export "$variable=placeholder-$variable"
		done <names
		"$@"
	)
}

for name in managed_kamal managed_services; do
	with_secrets "$work/$name" kamal config --config-file release.yml --version check >"$work/$name/config.out"
	pass "$name: kamal config loads and validates release.yml"
done

dir="$work/managed_services"
with_secrets "$dir" ruby -rkamal -rjson -e '
config = Kamal::Configuration.create_from(config_file: Pathname.new("release.yml"), version: "check")
report = {}
config.roles.each do |role|
  app = Kamal::Commands::App.new(config, role: role, host: role.hosts.first)
  entry = {
    "run" => app.run.flatten.map(&:to_s).join(" "),
    "secrets" => role.secrets_io(role.hosts.first).string,
  }
  entry["proxy"] = role.proxy.deploy_command_args(target: "container").join(" ") if role.running_proxy?
  report[role.name] = entry
end
puts JSON.pretty_generate(report)
' >"$dir/roles.json"
cat "$dir/roles.json"

check() {
	local condition="$1"
	local message="$2"
	if [[ "$condition" != "1" ]]; then
		fail "$message"
	fi
	pass "$message"
}

role_field() {
	local role="$1"
	local field="$2"
	jq -r --arg r "$role" --arg f "$field" '(.[$r][$f] // "") | gsub("\""; "")' "$dir/roles.json"
}

role_secret() {
	local role="$1"
	local key="$2"
	jq -r --arg r "$role" --arg k "$key" '
		(.[$r].secrets // "")
		| split("\n")
		| map(select(contains("=")) | capture("^(?<k>[^=]*)=(?<v>.*)$") | {key: .k, value: .v})
		| from_entries[$k] // ""
	' "$dir/roles.json"
}

roles_list="$(jq -c 'keys | sort' "$dir/roles.json")"
[[ "$roles_list" == '["service-analytics","service-cards","web"]' ]] && ok=1 || ok=0
check "$ok" "the roles are the app's and each process service's: $roles_list"

web_run="$(role_field web run)"
analytics_run="$(role_field service-analytics run)"
cards_run="$(role_field service-cards run)"

# Each role's options become docker run flags on the kamal network.
for pair in \
	"web|notes-production-app|$web_run" \
	"service-analytics|notes-production-analytics|$analytics_run" \
	"service-cards|notes-production-cards|$cards_run"; do
	IFS='|' read -r name alias run_cmd <<<"$pair"
	[[ "$run_cmd" == *"--network kamal"* ]] && ok=1 || ok=0
	check "$ok" "${name} runs on the kamal network"
	[[ "$run_cmd" == *"--network-alias ${alias}"* ]] && ok=1 || ok=0

	check "$ok" "${name} gets the network alias ${alias}"
	[[ "$run_cmd" == *"--read-only"* ]] && ok=1 || ok=0
	check "$ok" "${name} runs read-only"
done

analytics_run_trimmed="$(printf '%s' "$analytics_run" | sed 's/[[:space:]]*$//')"
[[ "$analytics_run_trimmed" == */app/services/analytics ]] && ok=1 || ok=0
check "$ok" "service-analytics runs its own command"
[[ "$analytics_run" == *"--volume /var/lib/leptoskit/notes-production/services/analytics/exports:/volumes/exports"* ]] && ok=1 || ok=0
check "$ok" "service-analytics mounts its volume"

# `NAME:SECRET` aliases: each service reads its own secrets under the
# contract's names, and nothing of the app's.
[[ "$(role_secret service-analytics LEPTOSKIT_SERVICE_TOKEN)" == "placeholder-LEPTOSKIT_SERVICE_ANALYTICS_TOKEN" ]] && ok=1 || ok=0
check "$ok" "service-analytics reads its token as LEPTOSKIT_SERVICE_TOKEN"
[[ "$(role_secret service-analytics DATABASE_URL)" == "placeholder-LEPTOSKIT_SERVICE_ANALYTICS_DATABASE_URL" ]] && ok=1 || ok=0
check "$ok" "service-analytics reads its own database URL as DATABASE_URL"
[[ "$(role_secret service-cards LEPTOSKIT_SERVICE_TOKEN)" == "placeholder-LEPTOSKIT_SERVICE_CARDS_TOKEN" ]] && ok=1 || ok=0
check "$ok" "service-cards reads its own token"

for name in service-analytics service-cards; do
	leaked="$(jq -c --arg r "$name" '
		(.[$r].secrets // "")
		| split("\n")
		| map(select(contains("=")) | split("=")[0])
		| map(select(. == "DATABASE_PASSWORD" or . == "POSTGRES_PASSWORD" or . == "AUTH_KEY" or . == "LEPTOSKIT_SERVICE_BILLING_TOKEN"))
		| unique | sort
	' "$dir/roles.json")"
	[[ "$leaked" == "[]" ]] && ok=1 || ok=0
	check "$ok" "${name} receives none of the app's secrets ${leaked}"
done

[[ "$(role_secret web DATABASE_URL)" == "placeholder-DATABASE_URL" ]] && ok=1 || ok=0
check "$ok" "the app reads its own database URL"
[[ "$(role_secret web ANALYTICS_AUTHORIZATION)" == "Bearer placeholder-LEPTOSKIT_SERVICE_ANALYTICS_TOKEN" ]] && ok=1 || ok=0
check "$ok" "the app's token-bearing binding is filled in from the token"

# kamal-proxy keeps the public prefixes on the app's host.
jq -e '."service-analytics" | has("proxy")' "$dir/roles.json" >/dev/null && ok=1 || ok=0
check "$ok" "service-analytics is behind kamal-proxy"
analytics_proxy="$(role_field service-analytics proxy)"
web_proxy="$(role_field web proxy)"
# Kamal splits the comma-separated list into one flag per prefix.
for prefix in "/_leptoskit/services/analytics" "/_analytics"; do
	[[ "$analytics_proxy" == *"--path-prefix=${prefix} "* ]] && ok=1 || ok=0
	check "$ok" "service-analytics routes ${prefix}"
done
[[ "$web_proxy" != *"--path-prefix"* ]] && ok=1 || ok=0

check "$ok" "the app takes every other path on the host"
[[ "$analytics_proxy" == *"--strip-path-prefix=false"* ]] && ok=1 || ok=0
check "$ok" "service-analytics keeps the prefix on its paths"
[[ "$analytics_proxy" == *"--host=app.example.com "* ]] && ok=1 || ok=0
check "$ok" "service-analytics shares the app's host"
[[ "$analytics_proxy" == *"--target=container:3100 "* ]] && ok=1 || ok=0
check "$ok" "kamal-proxy sends service-analytics its own port"
[[ "$analytics_proxy" == *"--health-check-path=/readyz "* ]] && ok=1 || ok=0
check "$ok" "kamal-proxy checks service-analytics at /readyz"
jq -e '."service-cards" | has("proxy") | not' "$dir/roles.json" >/dev/null && ok=1 || ok=0
check "$ok" "service-cards, private, isn't behind kamal-proxy"
