#!/usr/bin/env bash
# Exercise real PostgreSQL and Restic with a local Docker transport adapter.
#
# The adapter substitutes separate databases for containers; archive encryption,
# dump/restore, SQL, ownership, and atomic database replacement are real.

set -euo pipefail

worker="$1"
database="$2"
root="$(cd -- "$(dirname -- "$worker")" && pwd -P)"
parent_dir="${root%/*}"
bin_path="${root}/bin"
mkdir -p "$bin_path"
export PATH="${bin_path}:${PATH}"
export LK_TEST_ROOT="$root"

psqlrc="${root}/psqlrc"
printf '\\o /dev/null\n' >"$psqlrc"
export PSQLRC="$psqlrc"

# Parse postgresql://[user@]host:port/db without Python.
url_rest="${database#*://}"
url_auth_host="${url_rest%%/*}"
if [[ "$url_auth_host" == *"@"* ]]; then
	pg_user="${url_auth_host%%@*}"
	pg_user="${pg_user%%:*}"
	pg_hostport="${url_auth_host#*@}"
else
	pg_user="postgres"
	pg_hostport="$url_auth_host"
fi
export PGHOST="${pg_hostport%%:*}"
export PGPORT="${pg_hostport#*:}"
export PGUSER="${pg_user:-postgres}"

psql_query() {
	local query="$1"
	local db="${2:-$database}"
	psql -X "$db" -v ON_ERROR_STOP=1 -At -c "$query" | tr -d '\r'
}

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

assert_eq() {
	local actual="$1"
	local expected="$2"
	local msg="${3:-value mismatch}"
	if [[ "$actual" != "$expected" ]]; then
		fail "${msg}: expected '${expected}', got '${actual}'"
	fi
}

psql_query "CREATE ROLE leptoskit_admin SUPERUSER LOGIN; CREATE ROLE leptoskit LOGIN"
psql_query "CREATE DATABASE leptoskit OWNER leptoskit"
psql_query "CREATE TABLE _leptoskit_migrations(name TEXT PRIMARY KEY, checksum TEXT NOT NULL); INSERT INTO _leptoskit_migrations VALUES ('first', 'fixture'); CREATE TABLE notes(body TEXT); INSERT INTO notes VALUES ('original'); ALTER TABLE notes OWNER TO leptoskit; ALTER TABLE _leptoskit_migrations OWNER TO leptoskit" "leptoskit"

# Two services' databases, each owned by its own role: one with a migration
# history, one that has applied none.
psql_query "CREATE ROLE leptoskit_service_analytics LOGIN; CREATE ROLE leptoskit_service_cards LOGIN"
psql_query "CREATE DATABASE leptoskit_service_analytics OWNER leptoskit_service_analytics"
psql_query "CREATE DATABASE leptoskit_service_cards OWNER leptoskit_service_cards"
psql_query "CREATE TABLE _leptoskit_migrations(name TEXT PRIMARY KEY, checksum TEXT NOT NULL); INSERT INTO _leptoskit_migrations VALUES ('events', 'fixture'); CREATE TABLE events(name TEXT); INSERT INTO events VALUES ('signup'); ALTER TABLE events OWNER TO leptoskit_service_analytics; ALTER TABLE _leptoskit_migrations OWNER TO leptoskit_service_analytics" "leptoskit_service_analytics"
psql_query "CREATE TABLE cards(id INTEGER); INSERT INTO cards VALUES (1); ALTER TABLE cards OWNER TO leptoskit_service_cards" "leptoskit_service_cards"

cat >"${bin_path}/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
root="$LK_TEST_ROOT"
state="${root}/containers.json"
mapping="{}"
if [[ -f "$state" ]]; then
	mapping="$(cat "$state")"
fi

sql_exec() {
	psql -X -d postgres -v ON_ERROR_STOP=1 -c "$1" >/dev/null
}

case "${1:-}" in
run)
	shift
	container=""
	while [[ $# -gt 0 ]]; do
		if [[ "$1" == "--name" ]]; then
			container="$2"
			shift 2
		else
			shift
		fi
	done
	underscored="${container//-/_}"
	len="${#underscored}"
	if [[ "$len" -gt 24 ]]; then
		tail24="${underscored:$((len - 24)):24}"
	else
		tail24="$underscored"
	fi
	dbname="verify_${tail24}"
	sql_exec "CREATE DATABASE ${dbname}"
	mapping="$(jq -nc --argjson m "$mapping" --arg k "$container" --arg v "$dbname" '$m + {($k): $v}')"
	printf '%s\n' "$mapping" >"$state"
	printf '%s\n' "$container"
	;;
rm)
	container="${!#}"
	dbname="$(jq -r --arg k "$container" '.[$k] // empty' <<<"$mapping")"
	if [[ -n "$dbname" ]]; then
		sql_exec "DROP DATABASE ${dbname}"
		mapping="$(jq -nc --argjson m "$mapping" --arg k "$container" '$m | del(.[$k])')"
		printf '%s\n' "$mapping" >"$state"
	fi
	;;
exec)
	shift
	if [[ "${1:-}" == "-i" ]]; then
		shift
	fi
	container="$1"
	shift
	joined="$*"
	if [[ "$joined" == *"FLUSHALL"* ]]; then
		rm -f -- "${root}/cache-stale"
		exit 0
	fi
	mapped_db="$(jq -r --arg k "$container" '.[$k] // empty' <<<"$mapping")"
	rewritten=()
	replace_next=0
	for arg in "$@"; do
		if [[ "$replace_next" -eq 1 ]]; then
			if [[ "$arg" == "verify" && -n "$mapped_db" ]]; then
				rewritten+=("$mapped_db")
			else
				rewritten+=("$arg")
			fi
			replace_next=0
		else
			rewritten+=("$arg")
			if [[ "$arg" == "-d" ]]; then
				replace_next=1
			fi
		fi
	done
	if [[ -n "${LK_FAIL_RESTORE:-}" && "${rewritten[0]:-}" == "pg_restore" ]]; then
		exit 1
	fi
	exec "${rewritten[@]}"
	;;
stop | start)
	exit 0
	;;
*)
	exit 99
	;;
esac
EOF
chmod 700 "${bin_path}/docker"

jq -nc --arg repo "${root}/repo" '{
	name: "fixture",
	services: {relay: true, cache: true},
	repository: $repo,
	daily: 7,
	weekly: 4,
	monthly: 3,
	max_age_hours: 36
}' >"${root}/recovery.json"
printf '%s\n' '{"RESTIC_PASSWORD":"fixture-encryption-password"}' >"${root}/backup-secrets.json"

# A release records each service database's schema beside the app's; a
# restore brings the snapshot's records back unchanged.
RELEASES='[{"version":"v1","migrations":"app","services":{"analytics":{"migrations":"a","schema":[["init","sum"]]}}}]'
printf '%s\n' "$RELEASES" >"${root}/releases.json"
printf 'stale value' >"${root}/cache-stale"
mkdir -m 700 "${parent_dir}/nats"
printf 'events ahead of the restored database' >"${parent_dir}/nats/old-stream"

INVOKE_OUT=""
invoke() {
	local expect_ok="$1"
	shift
	local out_file="${root}/.invoke.out"
	local err_file="${root}/.invoke.err"
	local rc=0
	bash "$worker" "$@" >"$out_file" 2>"$err_file" || rc=$?
	INVOKE_OUT="$(cat "$out_file")"
	local err_text
	err_text="$(cat "$err_file")"
	rm -f -- "$out_file" "$err_file"
	if [[ "$expect_ok" == "ok" && "$rc" -ne 0 ]]; then
		fail "expected success for [$*], got rc=${rc}: stdout=${INVOKE_OUT} stderr=${err_text}"
	fi
	if [[ "$expect_ok" == "fail" && "$rc" -eq 0 ]]; then
		fail "expected failure for [$*], got rc=0: stdout=${INVOKE_OUT}"
	fi
	jq -e '.' <<<"$INVOKE_OUT" >/dev/null || fail "invalid JSON from [$*]: ${INVOKE_OUT}"
}

invoke ok init
invoke ok status
assert_eq "$(jq -r '.healthy' <<<"$INVOKE_OUT")" "false" "initial status healthy"

invoke ok backup
snapshot="$(jq -r '.snapshot' <<<"$INVOKE_OUT")"
invoke ok status
assert_eq "$(jq -r '.healthy' <<<"$INVOKE_OUT")" "true" "post-backup status healthy"

invoke ok snapshots
assert_eq "$(jq -r 'length' <<<"$INVOKE_OUT")" "1" "snapshot count"

invoke ok verify --snapshot "$snapshot"

psql_query "UPDATE notes SET body = 'changed'" "leptoskit" >/dev/null
psql_query "UPDATE events SET name = 'changed'" "leptoskit_service_analytics" >/dev/null
psql_query "UPDATE cards SET id = 2" "leptoskit_service_cards" >/dev/null

invoke fail restore --snapshot "$snapshot"
assert_eq "$(psql_query "SELECT body FROM notes" "leptoskit")" "changed" "unconfirmed restore kept change"

invoke ok restore --snapshot "$snapshot" --yes
restored="$INVOKE_OUT"
assert_eq "$(jq -r '.application_stopped' <<<"$restored")" "true" "application_stopped"
assert_eq "$(psql_query "SELECT body FROM notes" "leptoskit")" "original" "restored app notes"
prev_db="$(jq -r '.previous_database' <<<"$restored")"
assert_eq "$(psql_query "SELECT body FROM notes" "$prev_db")" "changed" "previous app notes"

# The services' databases come back with the app's, owned by their roles.
assert_eq "$(psql_query "SELECT name FROM events" "leptoskit_service_analytics")" "signup" "restored analytics"
assert_eq "$(psql_query "SELECT id FROM cards" "leptoskit_service_cards")" "1" "restored cards"
prev_analytics="$(jq -r '.previous_databases.leptoskit_service_analytics' <<<"$restored")"
prev_cards="$(jq -r '.previous_databases.leptoskit_service_cards' <<<"$restored")"
assert_eq "$(psql_query "SELECT name FROM events" "$prev_analytics")" "changed" "previous analytics"
assert_eq "$(psql_query "SELECT id FROM cards" "$prev_cards")" "2" "previous cards"
assert_eq "$(psql_query "SELECT tableowner FROM pg_tables WHERE tablename = 'events'" "leptoskit_service_analytics")" "leptoskit_service_analytics" "analytics owner"
assert_eq "$(psql_query "SELECT pg_get_userbyid(datdba) FROM pg_database WHERE datname = 'leptoskit_service_cards'" "$database")" "leptoskit_service_cards" "cards owner"

# A restored database is locked down again: only its owner connects.
for name in leptoskit leptoskit_service_analytics leptoskit_service_cards; do
	assert_eq "$(psql_query "SELECT has_database_privilege('public', '${name}', 'CONNECT')")" "f" "public connect lockdown for ${name}"
done

jq -ne --argjson actual "$(cat "${root}/releases.json")" --argjson expected "$RELEASES" '$actual == $expected' >/dev/null || fail "releases.json mismatch"
[[ ! -e "${root}/cache-stale" ]] || fail "cache-stale still exists"
[[ -z "$(ls -A "${parent_dir}/nats")" ]] || fail "nats directory not empty"
moved_count=0
for f in "${parent_dir}"/nats-before-restore-*/old-stream; do
	[[ -f "$f" ]] && moved_count=$((moved_count + 1))
done
assert_eq "$moved_count" "1" "moved nats archive count"
[[ ! -e "${root}/derived-reset-required.json" ]] || fail "derived-reset-required.json still exists"
[[ ! -e "${root}/operation.lock" ]] || fail "operation.lock still exists"

# Restore verification failure blocks pruning and leaves the original intact.
export LK_FAIL_RESTORE=1
invoke fail backup
invoke ok status
assert_eq "$(jq -r '.healthy' <<<"$INVOKE_OUT")" "false" "failed backup status healthy"
assert_eq "$(psql_query "SELECT body FROM notes" "leptoskit")" "original" "original intact after failed backup"
invoke ok snapshots
assert_eq "$(jq -r 'length' <<<"$INVOKE_OUT")" "2" "failed verification did not prune"
[[ ! -e "${root}/snapshot" ]] || fail "snapshot staging dir left behind"
unset LK_FAIL_RESTORE

# No implicit expiry or unlock can steal another operation's reservation.
owner="163e4567-e89b-42d3-a456-426614174000"
printf '%s' "$owner" >"${root}/operation.lock"
invoke fail backup
assert_eq "$(cat "${root}/operation.lock")" "$owner" "reservation untouched"
rm -f -- "${root}/operation.lock"

# An incorrect key cannot read an archive or replace the database.
printf '%s\n' '{"RESTIC_PASSWORD":"wrong-password"}' >"${root}/backup-secrets.json"
invoke fail verify --snapshot "$snapshot"
assert_eq "$(psql_query "SELECT body FROM notes" "leptoskit")" "original" "original intact after wrong key"

echo "Verified encrypted backup, restore, services' databases, ownership, connect lockdown, retention gating, and reservations"
