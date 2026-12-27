#!/usr/bin/env bash
# The acceptance observer must detect data changes and never create a DB.

set -euo pipefail

REPO="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
SCRIPT="$REPO/crates/leptoskit_cli/tests/fixtures/schema_pack_state.sh"
SCRATCH=""

cleanup() {
	if [[ -n "$SCRATCH" && -d "$SCRATCH" ]]; then
		rm -rf -- "$SCRATCH"
		SCRATCH=""
	fi
}
trap cleanup EXIT

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

new_scratch() {
	cleanup
	SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/lk-schema-pack-test-XXXXXX")"
	DB_PATH="$SCRATCH/fixture with spaces.sqlite3"
}

seed_db() {
	sqlite3 "$DB_PATH" <<'SQL'
CREATE TABLE notes(id BLOB PRIMARY KEY, body TEXT);
CREATE TABLE "a""b"(n INTEGER);
INSERT INTO notes VALUES(X'00ff', 'retained note');
INSERT INTO "a""b" VALUES(3);
SQL
}

test_missing_database_fails_without_creating_it() {
	new_scratch
	local rc=0
	bash "$SCRIPT" "$DB_PATH" >/dev/null 2>&1 || rc=$?

	if [[ "$rc" -eq 0 ]]; then
		fail "missing database unexpectedly succeeded"
	fi

	if [[ -e "$DB_PATH" ]]; then
		fail "missing database file was created"
	fi
	echo "PASS test_missing_database_fails_without_creating_it"
}

test_snapshot_reads_real_rows_and_leaves_file_unchanged() {
	new_scratch
	seed_db
	cp "$DB_PATH" "$SCRATCH/before.sqlite3"

	local first second
	first="$(bash "$SCRIPT" "$DB_PATH")"
	jq -e '
		.rows.notes == [[{"blob": "00ff"}, "retained note"]]
		and .rows["a\"b"] == [[3]]
	' <<<"$first" >/dev/null || fail "unexpected snapshot rows: $first"

	cmp -s "$SCRATCH/before.sqlite3" "$DB_PATH" || fail "snapshot modified database file"

	second="$(bash "$SCRIPT" "$DB_PATH")"

	if [[ "$first" != "$second" ]]; then
		fail "snapshot output was not deterministic"
	fi
	echo "PASS test_snapshot_reads_real_rows_and_leaves_file_unchanged"
}

test_same_schema_with_changed_data_is_distinguishable() {
	new_scratch
	seed_db
	local before after
	before="$(bash "$SCRIPT" "$DB_PATH")"
	sqlite3 "$DB_PATH" "UPDATE notes SET body='changed';"
	after="$(bash "$SCRIPT" "$DB_PATH")"

	local before_schema after_schema before_rows after_rows
	before_schema="$(jq -c '.schema' <<<"$before")"
	after_schema="$(jq -c '.schema' <<<"$after")"
	before_rows="$(jq -c '.rows' <<<"$before")"
	after_rows="$(jq -c '.rows' <<<"$after")"

	if [[ "$before_schema" != "$after_schema" ]]; then
		fail "expected identical schema"
	fi

	if [[ "$before_rows" == "$after_rows" ]]; then
		fail "expected rows to differ after UPDATE"
	fi
	echo "PASS test_same_schema_with_changed_data_is_distinguishable"
}

main() {
	test_missing_database_fails_without_creating_it
	test_snapshot_reads_real_rows_and_leaves_file_unchanged
	test_same_schema_with_changed_data_is_distinguishable
}

main "$@"
