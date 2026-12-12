#!/usr/bin/env bash
# Caps and boot, the blocking checks that fail on a count.
#
# Exact's six checks are build, test, lint, caps, boot, and workspace. This
# script runs caps and boot. They count, so a timer cannot flake them. build
# and workspace stay the local clippy script. test and lint stay the Linux CI
# job: cargo test, and cargo clippy with warnings denied.

set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)"
CHECKS=(build test lint caps boot workspace)
SHELLS=(
	"crates/leptoskit_cli/src/new_project/templates/app.rs"
	"crates/leptoskit_cli/src/new_project/templates/app_auth.rs"
	"crates/leptoskit_cli/src/new_project/templates/app_db.rs"
)

PROBLEMS=()

add_problem() {
	PROBLEMS+=("$1")
}

now_ms() {
	local ns
	ns="$(date +%s%N 2>/dev/null || true)"
	if [[ "$ns" =~ ^[0-9]+$ ]]; then
		awk -v ns="$ns" 'BEGIN { printf "%.3f", ns / 1000000 }'
	elif [[ -n "${EPOCHREALTIME:-}" ]]; then
		awk -v t="$EPOCHREALTIME" 'BEGIN { printf "%.3f", t * 1000 }'
	else
		awk -v s="$(date +%s)" 'BEGIN { printf "%.3f", s * 1000 }'
	fi
}

read_file() {
	local file="$ROOT/$1"
	if [[ -f "$file" ]]; then
		tr -d '\r' <"$file"
	fi
}

contains_literal() {
	local haystack="$1"
	local needle="$2"
	NEEDLE="$needle" awk '
		BEGIN {
			needle = ENVIRON["NEEDLE"]
			found = 0
		}
		{
			if (NR > 1) content = content "\n" $0
			else content = $0
		}
		END {
			exit (index(content, needle) > 0 ? 0 : 1)
		}
	' <<<"$haystack"
}

count_literal() {
	local haystack="$1"
	local needle="$2"
	NEEDLE="$needle" awk '
		BEGIN { needle = ENVIRON["NEEDLE"] }
		{
			if (NR > 1) content = content "\n" $0
			else content = $0
		}
		END {
			count = 0
			nlen = length(needle)
			if (nlen == 0) {
				print 0
				exit 0
			}
			pos = 1
			while (1) {
				idx = index(substr(content, pos), needle)
				if (idx == 0) break
				count++
				pos += idx + nlen - 1
			}
			print count
		}
	' <<<"$haystack"
}

function_body() {
	local source="$1"
	local fn_name="$2"
	FN_NAME="$fn_name" awk '
		{
			if (NR > 1) src = src "\n" $0
			else src = $0
		}
		END {
			pat = "fn " ENVIRON["FN_NAME"] "([^A-Za-z0-9_]|$)"
			pos = 1
			brace = 0
			while (match(substr(src, pos), pat)) {
				start = pos + RSTART - 1
				after = start + length("fn " ENVIRON["FN_NAME"])
				rest = substr(src, after)
				if (match(rest, /^[^{]*\{/)) {
					brace = after + RLENGTH
					break
				}
				pos = after
			}
			if (brace == 0) exit 1
			depth = 1
			len = length(src)
			for (i = brace; i <= len; i++) {
				ch = substr(src, i, 1)
				if (ch == "{") {
					depth++
				} else if (ch == "}") {
					depth--
					if (depth == 0) {
						printf "%s", substr(src, brace, i - brace)
						exit 0
					}
				}
			}
			exit 1
		}
	' <<<"$source"
}

check_caps() {
	local budgets wasm body line banned required
	budgets="$(read_file "crates/leptoskit_cli/src/budgets.rs")"
	wasm="$(read_file "crates/leptoskit_cli/src/wasm.rs")"

	if ! awk '
		{
			if (NR > 1) src = src " " $0
			else src = $0
		}
		END {
			gsub(/[[:space:]]+/, " ", src)
			pat = "pub const CHECKS: \\[&str; 6\\] = \\[ ?\"build\", ?\"test\", ?\"lint\", ?\"caps\", ?\"boot\", ?\"workspace\",? ?\\];"
			exit (src ~ pat ? 0 : 1)
		}
	' <<<"$budgets"; then
		add_problem "caps: CHECKS is not build, test, lint, caps, boot, workspace"
	fi

	for line in \
		"pub const COLD_START: Duration = Duration::from_millis(100);" \
		"pub const EDIT_TO_PRESENT: Duration = Duration::from_millis(500);" \
		"pub const CRATE_REBUILD: Duration = Duration::from_secs(30);"; do
		if ! contains_literal "$budgets" "$line"; then
			add_problem "caps: missing \`$line\`"
		fi
	done

	if ! body="$(function_body "$wasm" "dev_profile_config")"; then
		add_problem "caps: dev_profile_config is missing"
		return
	fi

	for banned in "lto" "codegen-units"; do
		if contains_literal "$body" "$banned"; then
			add_problem "caps: the dev profile contains $banned"
		fi
	done

	for required in \
		'inherits = \"dev\"' \
		'debug = \"line-tables-only\"' \
		'incremental = true'; do
		if ! contains_literal "$body" "$required"; then
			add_problem "caps: the dev profile is missing $required"
		fi
	done
}

check_boot() {
	local source body scripts shells prefix path shell
	source="$(read_file "crates/leptoskit_cli/src/new_project.rs")"

	if ! body="$(function_body "$source" "index_html")"; then
		add_problem "boot: index_html is missing"
	else
		scripts="$(count_literal "$body" "<script")"
		if [[ "$scripts" != "1" ]]; then
			add_problem "boot: web/index.html has $scripts script tags; the budget is 1"
		fi
		if ! contains_literal "$body" 'type="module"'; then
			add_problem "boot: the csr script is not type=module"
		fi
		prefix="${body%%fn *}"
		if contains_literal "$prefix" "src="; then
			add_problem "boot: the csr document loads a script by src"
		fi
	fi

	for path in "${SHELLS[@]}"; do
		shell="$(read_file "$path")"
		scripts="$(count_literal "$shell" "<script")"
		shells="$(count_literal "$shell" "pub fn shell(")"
		if [[ "$scripts" != "0" ]]; then
			add_problem "boot: $path has $scripts <script tags; the budget is 0"
		fi
		if [[ "$shells" != "1" ]]; then
			add_problem "boot: $path has $shells \`pub fn shell(\` definitions; the budget is 1"
		fi
	done
}

check_wired() {
	local ci clippy
	ci="$(read_file ".github/workflows/ci.yml")"
	clippy="$(read_file "setup/scripts/clippy.sh")"

	if ! contains_literal "$ci" "run: bash setup/scripts/clippy.sh" || ! contains_literal "$clippy" 'build.warnings="deny"'; then
		add_problem "lint: CI no longer denies warnings with clippy"
	fi
	if ! contains_literal "$ci" "cargo test"; then
		add_problem "test: CI no longer runs cargo test"
	fi
	if ! contains_literal "$clippy" "--workspace --all-features --all-targets"; then
		add_problem "build: clippy.sh no longer checks the workspace"
		add_problem "workspace: clippy.sh no longer checks the workspace"
	fi
}

has_problem_prefix() {
	local prefix="$1"
	local item
	for item in ${PROBLEMS[@]+"${PROBLEMS[@]}"}; do
		case "$item" in
		"$prefix"*) return 0 ;;
		esac
	done
	return 1
}

main() {
	local started finished elapsed name state problem
	started="$(now_ms)"
	check_caps
	check_boot
	check_wired
	finished="$(now_ms)"
	elapsed="$(awk -v s="$started" -v e="$finished" 'BEGIN { d = e - s; if (d < 0) d = 0; printf "%.1f", d }')"

	for name in "${CHECKS[@]}"; do
		if [[ "$name" == "caps" || "$name" == "boot" ]]; then
			if has_problem_prefix "$name:"; then
				state="failed"
			else
				state="ok"
			fi
		else
			if has_problem_prefix "$name:"; then
				state="failed"
			else
				state="wired"
			fi
		fi
		printf '%s\t%s\n' "$name" "$state"
	done
	printf 'cold_start_budget_ms\t100\n'
	printf 'edit_to_present_budget_ms\t500\n'
	printf 'crate_rebuild_budget_s\t30\n'
	printf 'gate_ms\t%s\n' "$elapsed"

	for problem in ${PROBLEMS[@]+"${PROBLEMS[@]}"}; do
		printf 'problem\t%s\n' "$problem" >&2
	done

	if [[ "${#PROBLEMS[@]}" -gt 0 ]]; then
		return 1
	fi
	return 0
}

main "$@"
