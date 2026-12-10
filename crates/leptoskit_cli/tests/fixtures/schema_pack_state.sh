#!/usr/bin/env bash
# Read logical SQLite state without creating or modifying the fixture database.

set -euo pipefail

if [[ $# -ne 1 ]]; then
	echo "usage: schema_pack_state.sh <sqlite-database>" >&2
	exit 2
fi

db="$1"
# Refuse a missing database; a broken journey must never pass by comparing two
# newly created empty databases.
if [[ ! -f "$db" ]]; then
	echo "schema_pack_state: missing database: $db" >&2
	exit 1
fi

sql_quote_ident() {
	jq -rn --arg s "$1" '$s | gsub("\""; "\"\"") | "\"" + . + "\""'
}

sql_quote_str() {
	jq -rn --arg s "$1" '$s | gsub("'\''"; "'\'''\''") | "'\''" + . + "'\''"'
}

schema_json="$(
	sqlite3 -readonly "$db" \
		"SELECT json_array(type, name, tbl_name, sql) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name;" |
		jq -sc '.'
)"

entries_file="$(mktemp "${TMPDIR:-/tmp}/lk-schema-state-XXXXXX")"
trap 'rm -f -- "$entries_file"' EXIT
: >"$entries_file"

while IFS= read -r table_name; do
	[[ -n "$table_name" ]] || continue
	qtable="$(sql_quote_ident "$table_name")"
	stable="$(sql_quote_str "$table_name")"

	cols_sql=""
	while IFS= read -r col_name; do
		[[ -n "$col_name" ]] || continue
		qcol="$(sql_quote_ident "$col_name")"
		expr="CASE typeof(${qcol}) WHEN 'blob' THEN json_object('blob', lower(hex(${qcol}))) ELSE ${qcol} END"
		if [[ -z "$cols_sql" ]]; then
			cols_sql="$expr"
		else
			cols_sql="${cols_sql}, ${expr}"
		fi
	done < <(
		sqlite3 -readonly "$db" "SELECT json_quote(name) FROM pragma_table_info(${stable});" |
			jq -r '.'
	)

	rows_json="[]"
	if [[ -n "$cols_sql" ]]; then
		rows_json="$(
			sqlite3 -readonly "$db" "SELECT json_array(${cols_sql}) FROM ${qtable};" |
				jq -sc 'sort_by(tojson)'
		)"
	fi
	jq -nc --arg k "$table_name" --argjson v "$rows_json" '{key: $k, value: $v}' >>"$entries_file"
done < <(jq -r '.[] | select(.[0] == "table") | .[1]' <<<"$schema_json")

rows_obj="$(jq -sc 'from_entries' "$entries_file")"
jq -ncS --argjson schema "$schema_json" --argjson rows "$rows_obj" '{rows: $rows, schema: $schema}'
