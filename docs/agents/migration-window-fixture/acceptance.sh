#!/usr/bin/env bash
# Real separately compiled old/new executables against an owned PostgreSQL cluster.

set -euo pipefail

if [[ $# -ne 1 ]]; then
	echo "usage: acceptance.sh EVIDENCE_DIRECTORY" >&2
	exit 2
fi

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
SOURCE_DIR="$SCRIPT_DIR/fixtures"
mkdir -p "$1"
EVIDENCE="$(cd -- "$1" && pwd -P)"
PG="${LEPTOSKIT_POSTGRES_BIN:?LEPTOSKIT_POSTGRES_BIN is required}"
OLD="$EVIDENCE/old-backend"
NEW="$EVIDENCE/new-backend"
DATA="$EVIDENCE/postgres-data"
FIFO_DIR="$(mktemp -d "${TMPDIR:-/tmp}/lk-migwin-XXXXXX")"

PIDS=()
PROC_COUNT=0
PG_STARTED=0

cleanup() {
	local pid
	for pid in ${PIDS[@]+"${PIDS[@]}"}; do
		if kill -0 "$pid" 2>/dev/null; then
			kill -TERM "$pid" 2>/dev/null || true
			wait "$pid" 2>/dev/null || true
		fi
	done
	if [[ "$PG_STARTED" -eq 1 ]]; then
		"$PG/pg_ctl" -D "$DATA" -m immediate -w stop >/dev/null 2>&1 || true
	fi
	rm -rf -- "$FIFO_DIR"
}
trap cleanup EXIT

run_with_timeout() {
	local seconds="$1"
	shift
	if command -v timeout >/dev/null 2>&1; then
		timeout "$seconds" "$@"
	elif command -v gtimeout >/dev/null 2>&1; then
		gtimeout "$seconds" "$@"
	else
		"$@"
	fi
}

sha256_file() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum "$1" | awk '{print $1}'
	else
		shasum -a 256 "$1" | awk '{print $1}'
	fi
}

pick_port() {
	perl -MSocket -e '
		socket(my $s, PF_INET, SOCK_STREAM, 0) or die $!;
		bind($s, sockaddr_in(0, inet_aton("127.0.0.1"))) or die $!;
		my ($p) = sockaddr_in(getsockname($s));
		close($s);
		print "$p\n";
	'
}

read_line_with_timeout() {
	local fd="$1"
	local answer=""
	if ! IFS= read -r -t 15 answer <&"$fd"; then
		echo "executable response timed out or exited before response" >&2
		return 1
	fi
	answer="$(printf '%s' "$answer" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')"
	if [[ -z "$answer" ]]; then
		echo "executable exited before response" >&2
		return 1
	fi
	printf '%s\n' "$answer"
}

# Start a backend process with dedicated read-write FIFOs on FDs ($3=in_fd, $4=out_fd).
# Sets STARTED_PID to the background PID.
start_backend() {
	local binary="$1"
	local bootstrap="$2"
	local in_fd="$3"
	local out_fd="$4"

	local name idx in_fifo out_fifo err_file
	name="$(basename -- "$binary")"
	idx="$PROC_COUNT"
	PROC_COUNT=$((PROC_COUNT + 1))

	in_fifo="$FIFO_DIR/in.${idx}"
	out_fifo="$FIFO_DIR/out.${idx}"
	err_file="$EVIDENCE/${name}-process-${idx}.stderr"
	mkfifo "$in_fifo" "$out_fifo"

	eval "exec ${in_fd}<>\"\$in_fifo\" ${out_fd}<>\"\$out_fifo\""

	if [[ "$bootstrap" == "1" ]]; then
		"$binary" --bootstrap <&"$in_fd" >&"$out_fd" 2>"$err_file" &
	else
		"$binary" <&"$in_fd" >&"$out_fd" 2>"$err_file" &
	fi
	STARTED_PID=$!
	PIDS+=("$STARTED_PID")

	local greeting
	greeting="$(read_line_with_timeout "$out_fd")"
	if [[ "$greeting" != ready:* ]]; then
		echo "expected ready: greeting, got: ${greeting}" >&2
		exit 1
	fi
}

send_command() {
	local in_fd="$1"
	local out_fd="$2"
	local sql="$3"
	printf '%s\n' "$sql" >&"$in_fd"
	read_line_with_timeout "$out_fd"
}

stop_backend() {
	local pid="$1"
	local in_fd="$2"
	local out_fd="$3"
	printf 'quit\n' >&"$in_fd"
	local waited=0
	while kill -0 "$pid" 2>/dev/null; do
		if [[ "$waited" -ge 100 ]]; then
			kill -KILL "$pid" 2>/dev/null || true
			echo "backend did not stop within 10 seconds" >&2
			exit 1
		fi
		sleep 0.1
		waited=$((waited + 1))
	done
	local rc=0
	wait "$pid" || rc=$?
	eval "exec ${in_fd}>&- ${out_fd}<&-"
	if [[ "$rc" -ne 0 ]]; then
		echo "backend exited with ${rc}" >&2
		exit 1
	fi
}

assert_eq() {
	if [[ "$1" != "$2" ]]; then
		echo "expected '$2', got '$1'" >&2
		exit 1
	fi
}

PORT="$(pick_port)"
run_with_timeout 30 "$PG/initdb" -D "$DATA" -A trust --no-locale -E UTF8 >/dev/null
run_with_timeout 30 "$PG/pg_ctl" -D "$DATA" -l "$EVIDENCE/postgres.log" \
	-o "-h 127.0.0.1 -p ${PORT} -k /tmp" -w start >/dev/null
PG_STARTED=1

export DATABASE_URL="postgres://127.0.0.1:${PORT}/a05?sslmode=disable"
export LEPTOSKIT_MIGRATION_WINDOW="$SOURCE_DIR/window.json"
export LEPTOSKIT_MIGRATION_WINDOW_SHA256
LEPTOSKIT_MIGRATION_WINDOW_SHA256="$(cat "$SOURCE_DIR/window.sha256")"

run_with_timeout 30 "$PG/createdb" -h 127.0.0.1 -p "$PORT" a05

CHECKS=()

for binary in "$OLD" "$NEW"; do
	name="$(basename -- "$binary")"
	target="$EVIDENCE/${name}-contract.json"
	LEPTOSKIT_DB_CONTRACT_OUT="$target" DATABASE_URL="invalid" LEPTOS_SITE_ADDR="invalid" \
		run_with_timeout 30 "$binary" >/dev/null
	cp "$target" "$FIFO_DIR/${name}-contract.before"
	rc=0
	LEPTOSKIT_DB_CONTRACT_OUT="$target" DATABASE_URL="invalid" LEPTOS_SITE_ADDR="invalid" \
		run_with_timeout 10 "$binary" >/dev/null 2>&1 || rc=$?
	if [[ "$rc" -eq 0 ]]; then
		echo "expected second contract export to fail for ${name}" >&2
		exit 1
	fi
	cmp -s "$target" "$FIFO_DIR/${name}-contract.before" || {
		echo "contract file changed after refused replacement for ${name}" >&2
		exit 1
	}
done
CHECKS+=("both executable contracts export before invalid startup and refuse replacement")

start_backend "$OLD" 1 3 4
INITIAL_PID="$STARTED_PID"
assert_eq "$(send_command 3 4 "INSERT INTO notes (id, body) VALUES (1, 'baseline')")" "1"
stop_backend "$INITIAL_PID" 3 4

start_backend "$OLD" 0 3 4
PREV_PID="$STARTED_PID"
start_backend "$NEW" 0 5 6
EXP_PID="$STARTED_PID"

assert_eq "$(send_command 5 6 "UPDATE notes SET extra = 'new value' WHERE id = 1")" "1"
assert_eq "$(send_command 3 4 "UPDATE notes SET body = 'old writer' WHERE id = 1")" "1"

(
	for i in 0 1 2 3 4 5 6 7 8 9; do
		assert_eq "$(send_command 3 4 "INSERT INTO notes (id, body) VALUES ($((10 + i)), 'concurrent')")" "1"
	done
) &
W1=$!
(
	for i in 0 1 2 3 4 5 6 7 8 9; do
		assert_eq "$(send_command 5 6 "INSERT INTO notes (id, body) VALUES ($((30 + i)), 'concurrent')")" "1"
	done
) &
W2=$!
wait "$W1"
wait "$W2"
CHECKS+=("old and new executable processes coexist and perform concurrent named-column writes")

stop_backend "$PREV_PID" 3 4
start_backend "$OLD" 0 3 4
RESTARTED_PID="$STARTED_PID"

OBSERVED="$(send_command 3 4 "query SELECT body, extra FROM notes WHERE id = 1")"
if [[ "$OBSERVED" != *"old writer"* || "$OBSERVED" != *"new value"* ]]; then
	echo "unexpected restarted observation: ${OBSERVED}" >&2
	exit 1
fi
stop_backend "$EXP_PID" 5 6
assert_eq "$(send_command 3 4 "INSERT INTO notes (id, body) VALUES (100, 'old rollback')")" "1"
stop_backend "$RESTARTED_PID" 3 4
CHECKS+=("fresh old executable restart and application rollback preserve expanded schema and rows")

rc=0
LEPTOSKIT_MIGRATION_WINDOW_SHA256="0000000000000000000000000000000000000000000000000000000000000000" \
	run_with_timeout 10 "$OLD" >/dev/null 2>&1 || rc=$?
[[ "$rc" -ne 0 ]] || {
	echo "expected substituted pin to fail" >&2
	exit 1
}

rc=0
LEPTOSKIT_MIGRATION_WINDOW="$SOURCE_DIR/missing.json" \
	run_with_timeout 10 "$OLD" >/dev/null 2>&1 || rc=$?
[[ "$rc" -ne 0 ]] || {
	echo "expected missing window to fail" >&2
	exit 1
}
CHECKS+=("substituted pin and missing window fail before ready")

run_with_timeout 30 "$PG/pg_dump" -h 127.0.0.1 -p "$PORT" a05 >"$EVIDENCE/database.sql"

OLD_SHA="$(sha256_file "$OLD")"
NEW_SHA="$(sha256_file "$NEW")"
REPORT="$(jq -n \
	--arg c0 "${CHECKS[0]}" \
	--arg c1 "${CHECKS[1]}" \
	--arg c2 "${CHECKS[2]}" \
	--arg c3 "${CHECKS[3]}" \
	--arg old_sha "$OLD_SHA" \
	--arg new_sha "$NEW_SHA" \
	'{
		checks: [$c0, $c1, $c2, $c3],
		executables: {
			"old-backend": $old_sha,
			"new-backend": $new_sha
		},
		limits: ["local processes, not managed container admission or runtime attestation"]
	}')"
printf '%s\n' "$REPORT" >"$EVIDENCE/acceptance.json"
printf '%s\n' "$REPORT"
