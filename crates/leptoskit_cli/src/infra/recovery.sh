#!/usr/bin/env bash
# Private host-side recovery worker, generated and configured by the Rust CLI.

set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
CONFIG_FILE="${ROOT}/recovery.json"
SECRETS_FILE="${ROOT}/backup-secrets.json"

MIGRATIONS_SQL="SELECT COALESCE(json_agg(json_build_array(name, checksum)), '[]'::json) FROM _leptoskit_migrations"

ERROR_MSG=""
LOCK_OWNER=""
LOCK_EXISTING=0
ACTIVE_STAGE=0
WRITE_BACKUP_ERROR=0
ACTIVE_CONTAINER=""
ACTIVE_TEMP_DIRS=()
CMD_OUT=""
RESOLVED_SNAPSHOT=""
RESULT_JSON=""

now_iso() {
	date -u '+%Y-%m-%dT%H:%M:%S+00:00'
}

new_uuid() {
	if [[ -r /proc/sys/kernel/random/uuid ]]; then
		cat /proc/sys/kernel/random/uuid
	elif command -v uuidgen >/dev/null 2>&1; then
		uuidgen | tr '[:upper:]' '[:lower:]'
	else
		local hex
		hex="$(openssl rand -hex 16)"
		printf '%s-%s-4%s-8%s-%s\n' \
			"${hex:0:8}" "${hex:8:4}" "${hex:13:3}" "${hex:17:3}" "${hex:20:12}"
	fi
}

new_hex32() {
	local u
	u="$(new_uuid)"
	printf '%s\n' "${u//-/}"
}

atomic_write_json() {
	local path="$1"
	local value="$2"
	local dir="${path%/*}"
	local tmp
	tmp="$(mktemp "${dir}/.lk-tmp-XXXXXX")"
	if ! printf '%s' "$value" >"$tmp"; then
		rm -f -- "$tmp"
		return 1
	fi
	if ! mv -f -- "$tmp" "$path"; then
		rm -f -- "$tmp"
		return 1
	fi
}

die() {
	ERROR_MSG="$1"
	exit 1
}

on_exit() {
	local rc=$?
	set +e

	if [[ -n "$ACTIVE_CONTAINER" ]]; then
		docker rm -f -v "$ACTIVE_CONTAINER" >/dev/null 2>&1 || true
		ACTIVE_CONTAINER=""
	fi

	if [[ "$ACTIVE_STAGE" -eq 1 && -n "${STAGE:-}" ]]; then
		rm -rf -- "$STAGE" >/dev/null 2>&1 || true
		ACTIVE_STAGE=0
	fi

	local d
	for d in "${ACTIVE_TEMP_DIRS[@]+"${ACTIVE_TEMP_DIRS[@]}"}"; do
		if [[ -n "$d" ]]; then
			rm -rf -- "$d" >/dev/null 2>&1 || true
		fi
	done

	if [[ "$rc" -ne 0 && "$WRITE_BACKUP_ERROR" -eq 1 ]]; then
		local err_json
		err_json="$(jq -nc --arg t "$(now_iso)" '{failed_at: $t, error: "backup, verification, or retention failed; inspect private operator logs"}' 2>/dev/null || true)"
		if [[ -n "$err_json" ]]; then
			atomic_write_json "${ROOT}/backup-error.json" "$err_json" >/dev/null 2>&1 || true
		fi
	fi

	if [[ "$LOCK_EXISTING" -eq 0 && -n "$LOCK_OWNER" ]]; then
		local lock_path="${ROOT}/operation.lock"
		if [[ -f "$lock_path" && "$(cat "$lock_path" 2>/dev/null || true)" == "$LOCK_OWNER" ]]; then
			rm -f -- "$lock_path" >/dev/null 2>&1 || true
		fi
	fi

	if [[ "$rc" -ne 0 ]]; then
		local msg="${ERROR_MSG:-recovery worker failed}"
		jq -nc --arg e "$msg" '{error: $e}'
	fi
	exit "$rc"
}
trap on_exit EXIT

# Load configuration and secrets into environment.
[[ -f "$CONFIG_FILE" ]] || die "missing recovery.json"
[[ -f "$SECRETS_FILE" ]] || die "missing backup-secrets.json"

CONFIG_NAME="$(jq -r '.name // empty' "$CONFIG_FILE")"
CONFIG_REPO="$(jq -r '.repository // empty' "$CONFIG_FILE")"
CONFIG_DAILY="$(jq -r '.daily // 0' "$CONFIG_FILE")"
CONFIG_WEEKLY="$(jq -r '.weekly // 0' "$CONFIG_FILE")"
CONFIG_MONTHLY="$(jq -r '.monthly // 0' "$CONFIG_FILE")"
CONFIG_MAX_AGE_HOURS="$(jq -r '.max_age_hours // 0' "$CONFIG_FILE")"
CONFIG_RELAY="$(jq -r 'if .services.relay == true then "1" else "0" end' "$CONFIG_FILE")"
CONFIG_CACHE="$(jq -r 'if .services.cache == true then "1" else "0" end' "$CONFIG_FILE")"

while IFS= read -r -d '' secret_key && IFS= read -r -d '' secret_val; do
	export "${secret_key}=${secret_val}"
done < <(jq -j 'to_entries[] | .key, "\u0000", (.value | tostring), "\u0000"' "$SECRETS_FILE")

export RESTIC_REPOSITORY="$CONFIG_REPO"
export RESTIC_CACHE_DIR="${ROOT}/restic-cache"

TAG="leptoskit-${CONFIG_NAME}"
STAGE="${ROOT}/snapshot"
DB="${CONFIG_NAME}-db"

run_to_file() {
	local out_file="$1"
	local in_file="$2"
	shift 2
	local label="$1"
	local rc=0
	if [[ -n "$in_file" ]]; then
		"$@" <"$in_file" >"$out_file" 2>/dev/null || rc=$?
	else
		"$@" >"$out_file" 2>/dev/null || rc=$?
	fi
	if [[ "$rc" -ne 0 ]]; then
		# Command arguments and stderr can contain credentials. Journal only a label.
		die "${label} failed with exit ${rc}"
	fi
}

run_capture() {
	local tmp
	tmp="$(mktemp "${ROOT}/.lk-out-XXXXXX")"
	local rc=0
	"$@" >"$tmp" 2>/dev/null || rc=$?
	if [[ "$rc" -ne 0 ]]; then
		rm -f -- "$tmp"
		die "${1} failed with exit ${rc}"
	fi
	CMD_OUT="$(cat "$tmp")"
	rm -f -- "$tmp"
}

acquire_reservation() {
	local existing="$1"
	local lock_path="${ROOT}/operation.lock"
	if [[ -n "$existing" ]]; then
		if [[ ! -f "$lock_path" || "$(cat "$lock_path" 2>/dev/null || true)" != "$existing" ]]; then
			die "environment reservation changed"
		fi
		LOCK_OWNER="$existing"
		LOCK_EXISTING=1
	else
		local owner
		owner="$(new_uuid)"
		local candidate="${ROOT}/${owner}.owner"
		printf '%s' "$owner" >"$candidate"
		local linked=0
		if ln "$candidate" "$lock_path" 2>/dev/null; then
			linked=1
		fi
		rm -f -- "$candidate"
		if [[ "$linked" -ne 1 ]]; then
			die "environment reservation already held"
		fi
		LOCK_OWNER="$owner"
		LOCK_EXISTING=0
	fi
}

verify_reservation() {
	local lock_path="${ROOT}/operation.lock"
	if [[ ! -f "$lock_path" || "$(cat "$lock_path" 2>/dev/null || true)" != "$LOCK_OWNER" ]]; then
		die "environment reservation changed"
	fi
}

sql_capture() {
	local container="$1"
	local database="$2"
	local query="$3"
	local user="${4:-postgres}"
	run_capture docker exec "$container" psql -X -U "$user" -d "$database" -v ON_ERROR_STOP=1 -At -c "$query"
}

schema_json() {
	local container="$1"
	local database="$2"
	local user="${3:-postgres}"
	sql_capture "$container" "$database" "$MIGRATIONS_SQL" "$user"
	CMD_OUT="$(jq -c 'sort' <<<"$CMD_OUT")" || die "invalid migration history JSON"
}

service_schema_json() {
	local container="$1"
	local database="$2"
	local user="${3:-postgres}"
	# A service that has applied no migrations has no history table yet.
	sql_capture "$container" "$database" "SELECT to_regclass('public._leptoskit_migrations') IS NOT NULL" "$user"
	local trimmed
	trimmed="$(printf '%s' "$CMD_OUT" | tr -d '[:space:]')"
	if [[ "$trimmed" == "t" ]]; then
		schema_json "$container" "$database" "$user"
	else
		CMD_OUT="[]"
	fi
}

service_databases_json() {
	# Each database-backed service owns `leptoskit_service_<service>` under a
	# role of the same name; restore candidates and previous copies are
	# named lk_*, and leptoskit's own roles never start `leptoskit_service_`.
	sql_capture "$DB" "postgres" \
		"SELECT d.datname || ',' || r.rolname FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba WHERE d.datname LIKE 'leptoskit\\_service\\_%' ORDER BY 1" \
		"leptoskit_admin"
	local raw="$CMD_OUT"
	local obj="{}"
	local line name owner
	while IFS= read -r line; do
		[[ -n "$line" ]] || continue
		name="${line%%,*}"
		owner="${line#*,}"
		if [[ ! "$name" =~ ^leptoskit_service_[a-z0-9_]+$ || ! "$owner" =~ ^[a-z0-9_]+$ ]]; then
			die "unexpected service database name"
		fi
		obj="$(jq -nc --argjson o "$obj" --arg k "$name" --arg v "$owner" '$o + {($k): $v}')"
	done <<<"$raw"
	CMD_OUT="$obj"
}

dump_name() {
	printf 'database-%s.dump' "$1"
}

fetch_archive() {
	local snapshot="$1"
	local filename="$2"
	local dest="$3"
	if [[ "$snapshot" != "latest" && ! "$snapshot" =~ ^[a-f0-9]{8,64}$ ]]; then
		die "invalid snapshot id"
	fi
	run_to_file "$dest" "" restic dump "$snapshot" "${STAGE}/${filename}" --tag "$TAG"
}

restore_archive() {
	local container="$1"
	local database="$2"
	local path="$3"
	local user="${4:-postgres}"
	local role="${5:-}"
	local args=(docker exec -i "$container" pg_restore -U "$user" -d "$database" --exit-on-error --no-owner --no-acl)
	if [[ -n "$role" ]]; then
		args+=(--role "$role")
	fi
	run_to_file /dev/null "$path" "${args[@]}"
}

start_scratch_database() {
	local hex container
	hex="$(new_hex32)"
	container="lk-verify-${hex}"
	ACTIVE_CONTAINER="$container"
	run_to_file /dev/null "" docker run -d --name "$container" --network none \
		-e POSTGRES_HOST_AUTH_METHOD=trust -e POSTGRES_DB=verify postgres:17
	local attempt ready=0
	for ((attempt = 0; attempt < 60; attempt++)); do
		if docker exec "$container" pg_isready -U postgres >/dev/null 2>&1; then
			ready=1
			break
		fi
		sleep 1
	done
	if [[ "$ready" -ne 1 ]]; then
		die "verification database did not become ready"
	fi
}

stop_scratch_database() {
	if [[ -n "$ACTIVE_CONTAINER" ]]; then
		docker rm -f -v "$ACTIVE_CONTAINER" >/dev/null 2>&1 || true
		ACTIVE_CONTAINER=""
	fi
}

verify_snapshot() {
	local snapshot="$1"
	local tmpdir
	tmpdir="$(mktemp -d "${ROOT}/.lk-verify-XXXXXX")"
	ACTIVE_TEMP_DIRS+=("$tmpdir")

	fetch_archive "$snapshot" "database.dump" "${tmpdir}/database.dump"
	fetch_archive "$snapshot" "metadata.json" "${tmpdir}/metadata.json"
	local metadata
	metadata="$(cat "${tmpdir}/metadata.json")"

	start_scratch_database
	restore_archive "$ACTIVE_CONTAINER" "verify" "${tmpdir}/database.dump"
	schema_json "$ACTIVE_CONTAINER" "verify"
	local restored_migrations="$CMD_OUT"
	stop_scratch_database

	if ! jq -ne --argjson a "$restored_migrations" --argjson b "$(jq -c '.migrations | sort' <<<"$metadata")" '$a == $b' >/dev/null; then
		die "restored migration history differs from backup metadata"
	fi

	# Each service's database restores in a scratch server of its own.
	local svc_name svc_dump expected_svc_migrations
	while IFS= read -r svc_name; do
		[[ -n "$svc_name" ]] || continue
		svc_dump="$(dump_name "$svc_name")"
		fetch_archive "$snapshot" "$svc_dump" "${tmpdir}/${svc_dump}"
		start_scratch_database
		restore_archive "$ACTIVE_CONTAINER" "verify" "${tmpdir}/${svc_dump}"
		service_schema_json "$ACTIVE_CONTAINER" "verify"
		local actual_svc="$CMD_OUT"
		stop_scratch_database
		expected_svc_migrations="$(jq -c --arg k "$svc_name" '.databases[$k].migrations | sort' <<<"$metadata")"
		if ! jq -ne --argjson a "$actual_svc" --argjson b "$expected_svc_migrations" '$a == $b' >/dev/null; then
			die "a service's restored migration history differs from backup metadata"
		fi
	done < <(jq -r '(.databases // {}) | keys[]' <<<"$metadata")

	rm -rf -- "$tmpdir"
	CMD_OUT="$metadata"
}

snapshots_json() {
	run_capture restic snapshots --json --tag "$TAG"
	CMD_OUT="$(jq -c '. // []' <<<"$CMD_OUT")" || die "invalid snapshots JSON"
}

resolve_snapshot() {
	local snapshot="$1"
	snapshots_json
	local available="$CMD_OUT"
	local chosen
	chosen="$(jq -rn --argjson avail "$available" --arg snap "$snapshot" '
		(if $snap == "latest" then $avail else [$avail[] | select(.id | startswith($snap))] end) as $m
		| if ($m | length) == 0 or ($snap != "latest" and ($m | length) != 1) then
			""
		  else
			($m | max_by(.time) | .id)
		  end
	')"
	if [[ -z "$chosen" ]]; then
		die "snapshot is absent or ambiguous in this deployment's repository"
	fi
	RESOLVED_SNAPSHOT="$chosen"
}

retention_cmd() {
	# Pruning is only reached after a completed restore check. Each deployment
	# has a separate encrypted repository prefix as well as a snapshot tag.
	run_to_file /dev/null "" restic forget --tag "$TAG" \
		--keep-daily "$CONFIG_DAILY" \
		--keep-weekly "$CONFIG_WEEKLY" \
		--keep-monthly "$CONFIG_MONTHLY" \
		--prune
	run_to_file /dev/null "" restic check
}

backup_cmd() {
	rm -rf -- "$STAGE"
	mkdir -m 700 "$STAGE"
	ACTIVE_STAGE=1

	schema_json "$DB" "leptoskit" "leptoskit"
	local app_migrations="$CMD_OUT"
	run_to_file "${STAGE}/database.dump" "" docker exec "$DB" pg_dump -U leptoskit -d leptoskit --format=custom

	service_databases_json
	local svc_dbs="$CMD_OUT"
	local databases_obj="{}"
	local svc_name svc_owner svc_migrations svc_dump
	while IFS= read -r svc_name; do
		[[ -n "$svc_name" ]] || continue
		svc_owner="$(jq -r --arg k "$svc_name" '.[$k]' <<<"$svc_dbs")"
		service_schema_json "$DB" "$svc_name" "leptoskit_admin"
		svc_migrations="$CMD_OUT"
		databases_obj="$(jq -nc --argjson d "$databases_obj" --arg k "$svc_name" --arg o "$svc_owner" --argjson m "$svc_migrations" \
			'$d + {($k): {owner: $o, migrations: $m}}')"
		svc_dump="$(dump_name "$svc_name")"
		run_to_file "${STAGE}/${svc_dump}" "" docker exec "$DB" pg_dump -U leptoskit_admin -d "$svc_name" --format=custom
	done < <(jq -r 'keys[]' <<<"$svc_dbs")

	local metadata_json
	metadata_json="$(jq -nc --arg t "$(now_iso)" --argjson m "$app_migrations" --argjson d "$databases_obj" \
		'{created_at: $t, migrations: $m, databases: $d}')"
	atomic_write_json "${STAGE}/metadata.json" "$metadata_json"

	if [[ -f "${ROOT}/releases.json" ]]; then
		cp -- "${ROOT}/releases.json" "${STAGE}/releases.json"
	else
		printf '[]' >"${STAGE}/releases.json"
	fi

	run_capture restic backup "$STAGE" --json --tag "$TAG" --host "$CONFIG_NAME"
	local snapshot
	snapshot="$(jq -rs '[.[] | select(.message_type == "summary")] | last | .snapshot_id // empty' <<<"$CMD_OUT")"
	[[ -n "$snapshot" ]] || die "restic backup produced no summary snapshot id"

	verify_snapshot "$snapshot"

	local status_json
	status_json="$(jq -nc --arg s "$snapshot" --arg t "$(now_iso)" '{snapshot: $s, completed_at: $t, verified: true}')"
	atomic_write_json "${ROOT}/backup-status.json" "$status_json"

	retention_cmd

	rm -rf -- "$STAGE"
	ACTIVE_STAGE=0
	RESULT_JSON="$(jq -nc --arg s "$snapshot" '{snapshot: $s, verified: true}')"
}

reset_derived_state() {
	local suffix="$1"
	if [[ "$CONFIG_RELAY" == "1" ]]; then
		# A restored change log can be behind JetStream. Start a fresh derived
		# stream; publishers repopulate it from Postgres and clients resubscribe.
		local container="${CONFIG_NAME}-relay"
		run_to_file /dev/null "" docker stop --time 30 "$container"
		local parent_dir="${ROOT%/*}"
		local nats_path="${parent_dir}/nats"
		local uid_gid
		uid_gid="$(stat -c '%u:%g' "$nats_path" 2>/dev/null || stat -f '%u:%g' "$nats_path")"
		mv -- "$nats_path" "${parent_dir}/nats-before-restore-${suffix}"
		mkdir -m 700 "$nats_path"
		chown "$uid_gid" "$nats_path"
		run_to_file /dev/null "" docker start "$container"
	fi

	if [[ "$CONFIG_CACHE" == "1" ]]; then
		# shellcheck disable=SC2016
		run_to_file /dev/null "" docker exec "${CONFIG_NAME}-cache" sh -ec 'VALKEYCLI_AUTH="$VALKEY_PASSWORD" valkey-cli FLUSHALL'
	fi
}

restore_cmd() {
	local snapshot="$1"
	local confirmed="$2"
	if [[ "$confirmed" -ne 1 ]]; then
		die "restore requires explicit --yes and stopped application writers"
	fi

	verify_snapshot "$snapshot"
	local suffix
	suffix="$(new_hex32)"
	suffix="${suffix:0:16}"
	local candidate="lk_restore_${suffix}"
	local previous="lk_previous_${suffix}"

	local tmpdir
	tmpdir="$(mktemp -d "${ROOT}/.lk-restore-XXXXXX")"
	ACTIVE_TEMP_DIRS+=("$tmpdir")

	fetch_archive "$snapshot" "database.dump" "${tmpdir}/database.dump"
	fetch_archive "$snapshot" "metadata.json" "${tmpdir}/metadata.json"
	fetch_archive "$snapshot" "releases.json" "${tmpdir}/releases.json"

	local metadata history services
	metadata="$(cat "${tmpdir}/metadata.json")"
	history="$(jq -c '.' "${tmpdir}/releases.json")" || die "invalid releases.json in snapshot"
	services="$(jq -c '.databases // {}' <<<"$metadata")"

	local svc_name svc_owner
	while IFS= read -r svc_name; do
		[[ -n "$svc_name" ]] || continue
		svc_owner="$(jq -r --arg k "$svc_name" '.[$k].owner // empty' <<<"$services")"
		if [[ ! "$svc_name" =~ ^leptoskit_service_[a-z0-9_]+$ || ! "$svc_owner" =~ ^[a-z0-9_]+$ ]]; then
			die "unexpected service database name in the snapshot"
		fi
	done < <(jq -r 'keys[]' <<<"$services")

	service_databases_json
	local current_services="$CMD_OUT"

	local check_dbs=("leptoskit")
	while IFS= read -r svc_name; do
		[[ -n "$svc_name" ]] || continue
		check_dbs+=("$svc_name")
	done < <(jq -r 'keys[]' <<<"$services")

	local db_name active_count
	for db_name in "${check_dbs[@]}"; do
		sql_capture "$DB" "postgres" "SELECT count(*) FROM pg_stat_activity WHERE datname = '${db_name}'" "leptoskit_admin"
		active_count="$(printf '%s' "$CMD_OUT" | tr -d '[:space:]')"
		if [[ "$active_count" != "0" ]]; then
			die "database still has clients; stop all writers before restore"
		fi
	done

	sql_capture "$DB" "postgres" "CREATE DATABASE ${candidate} OWNER leptoskit" "leptoskit_admin"
	restore_archive "$DB" "$candidate" "${tmpdir}/database.dump" "leptoskit_admin" "leptoskit"

	schema_json "$DB" "$candidate" "leptoskit_admin"
	local cand_migrations="$CMD_OUT"
	if ! jq -ne --argjson a "$cand_migrations" --argjson b "$(jq -c '.migrations | sort' <<<"$metadata")" '$a == $b' >/dev/null; then
		die "candidate schema verification failed; original database is unchanged"
	fi

	# Every service's database is restored into a candidate beside it,
	# under the role that owns it, before anything is renamed.
	local renames=("ALTER DATABASE leptoskit RENAME TO ${previous}" "ALTER DATABASE ${candidate} RENAME TO leptoskit")
	local previous_databases="{}"
	local svc_index=0
	local role_exists svc_candidate svc_dump expected_svc_migrations prev_svc_name has_current
	while IFS= read -r svc_name; do
		[[ -n "$svc_name" ]] || continue
		svc_owner="$(jq -r --arg k "$svc_name" '.[$k].owner' <<<"$services")"
		sql_capture "$DB" "postgres" "SELECT count(*) FROM pg_roles WHERE rolname = '${svc_owner}'" "leptoskit_admin"
		role_exists="$(printf '%s' "$CMD_OUT" | tr -d '[:space:]')"
		if [[ "$role_exists" != "1" ]]; then
			die "a service's role is missing; release once so its role exists, then restore"
		fi
		svc_candidate="${candidate}_${svc_index}"
		svc_dump="$(dump_name "$svc_name")"
		fetch_archive "$snapshot" "$svc_dump" "${tmpdir}/${svc_dump}"
		sql_capture "$DB" "postgres" "CREATE DATABASE ${svc_candidate} OWNER ${svc_owner}" "leptoskit_admin"
		restore_archive "$DB" "$svc_candidate" "${tmpdir}/${svc_dump}" "leptoskit_admin" "$svc_owner"

		service_schema_json "$DB" "$svc_candidate" "leptoskit_admin"
		local actual_svc="$CMD_OUT"
		expected_svc_migrations="$(jq -c --arg k "$svc_name" '.[$k].migrations | sort' <<<"$services")"
		if ! jq -ne --argjson a "$actual_svc" --argjson b "$expected_svc_migrations" '$a == $b' >/dev/null; then
			die "a service's candidate schema verification failed; original databases are unchanged"
		fi

		has_current="$(jq -r --arg k "$svc_name" 'has($k)' <<<"$current_services")"
		if [[ "$has_current" == "true" ]]; then
			prev_svc_name="${previous}_${svc_index}"
			previous_databases="$(jq -nc --argjson p "$previous_databases" --arg k "$svc_name" --arg v "$prev_svc_name" '$p + {($k): $v}')"
			renames+=("ALTER DATABASE ${svc_name} RENAME TO ${prev_svc_name}")
		fi
		renames+=("ALTER DATABASE ${svc_candidate} RENAME TO ${svc_name}")
		svc_index=$((svc_index + 1))
	done < <(jq -r 'keys | sort[]' <<<"$services")

	# All renames commit together. PostgreSQL rejects the rename if a
	# racing unmanaged client connected; it does not kill client sessions.
	atomic_write_json "${ROOT}/derived-reset-required.json" "$(jq -nc --arg s "$snapshot" '{snapshot: $s}')"

	local rename_sql="BEGIN"
	local stmt
	for stmt in "${renames[@]}"; do
		rename_sql="${rename_sql}; ${stmt}"
	done
	rename_sql="${rename_sql}; COMMIT"
	sql_capture "$DB" "postgres" "$rename_sql" "leptoskit_admin"

	# A restored database starts with PUBLIC's default CONNECT. Put back
	# what a release's setup grants: only each database's owner connects.
	if [[ "$svc_index" -gt 0 ]]; then
		local lockdown_sql="REVOKE CONNECT ON DATABASE leptoskit FROM PUBLIC"
		while IFS= read -r svc_name; do
			[[ -n "$svc_name" ]] || continue
			lockdown_sql="${lockdown_sql}; REVOKE CONNECT ON DATABASE ${svc_name} FROM PUBLIC"
		done < <(jq -r 'keys | sort[]' <<<"$services")
		sql_capture "$DB" "postgres" "$lockdown_sql" "leptoskit_admin"
	fi

	atomic_write_json "${ROOT}/releases.json" "$history"
	reset_derived_state "$suffix"
	rm -f -- "${ROOT}/derived-reset-required.json"

	RESULT_JSON="$(jq -nc \
		--arg restored_at "$(now_iso)" \
		--arg snapshot "$snapshot" \
		--arg previous "$previous" \
		--argjson previous_databases "$previous_databases" \
		--argjson migrations "$(jq -c '.migrations' <<<"$metadata")" \
		'{
			restored_at: $restored_at,
			snapshot: $snapshot,
			previous_database: $previous,
			previous_databases: $previous_databases,
			migrations: $migrations,
			application_stopped: true
		}')"
	atomic_write_json "${ROOT}/restore-status.json" "$RESULT_JSON"
	rm -rf -- "$tmpdir"
}

status_cmd() {
	local status_path="${ROOT}/backup-status.json"
	local failure_path="${ROOT}/backup-error.json"
	local base_json='{"verified": false}'
	if [[ -f "$status_path" ]]; then
		base_json="$(cat "$status_path")"
	fi
	local failure_json="null"
	local has_failure="false"
	if [[ -f "$failure_path" ]]; then
		failure_json="$(cat "$failure_path")"
		has_failure="true"
	fi

	local out
	# shellcheck disable=SC2016
	if ! out="$(jq -nc \
		--argjson base "$base_json" \
		--argjson failure "$failure_json" \
		--argjson has_failure "$has_failure" \
		--argjson max_age_hours "$CONFIG_MAX_AGE_HOURS" \
		'
		def parse_iso_utc:
			if type != "string" then error("invalid timestamp") else . end
			| capture("^(?<y>[0-9]{4})-(?<mo>[0-9]{2})-(?<d>[0-9]{2})[T ](?<h>[0-9]{2}):(?<mi>[0-9]{2}):(?<s>[0-9]{2})(?:\\.(?<frac>[0-9]+))?(?<tz>Z|[+-][0-9]{2}:[0-9]{2})$")
				// error("invalid timestamp")
			| (.y + "-" + .mo + "-" + .d + "T" + .h + ":" + .mi + ":" + .s) as $base_ts
			| ($base_ts | strptime("%Y-%m-%dT%H:%M:%S") | mktime) as $epoch
			| (if ($epoch | gmtime | strftime("%Y-%m-%dT%H:%M:%S")) != $base_ts then error("invalid calendar date") else . end)
			| (if .frac then ("0." + .frac | tonumber) else 0 end) as $frac
			| (if .tz == "Z" then 0
				else
					(.tz[0:1]) as $sign
					| (.tz[1:3] | tonumber) as $tzh
					| (.tz[4:6] | tonumber) as $tzm
					| if $tzh > 23 or $tzm > 59 then error("invalid timezone offset") else . end
					| (($tzh * 3600) + ($tzm * 60)) * (if $sign == "+" then 1 else -1 end)
				end) as $offset
			| ($epoch + $frac - $offset);

		$base
		| (if (.completed_at // null) != null then (now - (.completed_at | parse_iso_utc)) else null end) as $age
		| .healthy = ((.verified == true) and ($age != null) and ($age >= 0) and ($age <= ($max_age_hours * 3600)))
		| .age_seconds = $age
		| if $has_failure then .last_error = $failure | .healthy = false else . end
		' 2>/dev/null)"; then
		die "invalid backup timestamp"
	fi
	RESULT_JSON="$out"
}

main() {
	umask 077
	local command=""
	local snapshot="latest"
	local reservation=""
	local yes=0

	while [[ $# -gt 0 ]]; do
		case "$1" in
		init | backup | verify | snapshots | restore | status)
			if [[ -n "$command" ]]; then
				die "unexpected extra command: $1"
			fi
			command="$1"
			shift
			;;
		--snapshot)
			[[ $# -ge 2 ]] || die "--snapshot requires a value"
			snapshot="$2"
			shift 2
			;;
		--snapshot=*)
			snapshot="${1#--snapshot=}"
			shift
			;;
		--reservation)
			[[ $# -ge 2 ]] || die "--reservation requires a value"
			reservation="$2"
			shift 2
			;;
		--reservation=*)
			reservation="${1#--reservation=}"
			shift
			;;
		--yes)
			yes=1
			shift
			;;
		*)
			die "unsupported argument: $1"
			;;
		esac
	done

	[[ -n "$command" ]] || die "missing command"

	if [[ "$command" == "status" ]]; then
		status_cmd
	else
		acquire_reservation "$reservation"
		case "$command" in
		init)
			if ! restic cat config >/dev/null 2>&1; then
				run_to_file /dev/null "" restic init
			fi
			RESULT_JSON='{"initialized":true}'
			;;
		snapshots)
			snapshots_json
			RESULT_JSON="$CMD_OUT"
			;;
		verify)
			resolve_snapshot "$snapshot"
			verify_snapshot "$RESOLVED_SNAPSHOT"
			RESULT_JSON="$CMD_OUT"
			;;
		restore)
			resolve_snapshot "$snapshot"
			restore_cmd "$RESOLVED_SNAPSHOT" "$yes"
			;;
		backup)
			WRITE_BACKUP_ERROR=1
			backup_cmd
			WRITE_BACKUP_ERROR=0
			rm -f -- "${ROOT}/backup-error.json"
			;;
		esac
		verify_reservation
	fi

	printf '%s\n' "$RESULT_JSON"
}

main "$@"
