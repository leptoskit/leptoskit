#!/usr/bin/env bash
# Shared Monostyle enforcement for lint:monostyle, the pre-push hook, and CI.
#
# Modes:
#   working-tree           Check the working tree (80 floor, devenv.nix 100).
#   compare <head> <base>  Scan both commits in parallel, enforce the floors on
#                          <head>, and fail when <head> readability is lower
#                          than <base>.
set -euo pipefail

TREE_FLOOR=80
DEVENV_FLOOR=100
MONOSTYLE_BIN="${MONOSTYLE_BIN:-monostyle}"

WORK_ROOT=""
cleanup() {
	if [[ -n "$WORK_ROOT" && -d "$WORK_ROOT" ]]; then
		rm -rf -- "$WORK_ROOT"
	fi
}
trap cleanup EXIT

die() {
	echo "error: $*" >&2
	exit 1
}

require_tool() {
	command -v "$1" >/dev/null 2>&1 || die "required tool not found: $1"
}

resolve_commit() {
	git rev-parse --verify --quiet "${1}^{commit}" || die "cannot resolve commit: $1"
}

extract_tree() {
	local commit="$1" dest="$2"
	mkdir -p -- "$dest" || die "failed to create temp dir: $dest"
	git archive --format=tar "$commit" | tar -xf - -C "$dest" || die "failed to extract commit $commit"
}

scan_tree() {
	local dir="$1" target="$2" json="$3" floor="${4:-}"
	local -a args=(check "$target" --config monostyle.toml --format json --output "$json")

	if [[ -n "$floor" ]]; then
		args+=(--fail-under "$floor")
	fi

	(cd "$dir" && "$MONOSTYLE_BIN" "${args[@]}")
}

validate_json() {
	local json="$1" label="$2" scan_status="${3:-0}"

	if [[ ! -s "$json" ]]; then
		if [[ "$scan_status" -ne 0 ]]; then
			die "monostyle scan failed for $label (exit $scan_status)"
		fi

		die "monostyle did not write JSON output for $label"
	fi

	if ! jq -e '
		(.readability.value | type) == "number"
		and (.complexity.value | type) == "number"
		and (.readability.value | isfinite)
		and (.complexity.value | isfinite)
	' "$json" >/dev/null 2>&1; then
		die "invalid monostyle JSON scores for $label"
	fi
}

scores_from() {
	jq -r '"\(.readability.value) \(.complexity.value)"' "$1"
}

enforce_floor() {
	local label="$1" r="$2" c="$3" floor="$4"
	if ! jq -en --argjson r "$r" --argjson c "$c" --argjson f "$floor" \
		'$r >= $f and $c >= $f' >/dev/null; then
		die "$label scored below floor $floor (readability=$r complexity=$c)"
	fi
}

report_readability_drops() {
	local head_json="$1" base_json="$2" drops
	drops="$(jq -nr \
		--slurpfile head "$head_json" \
		--slurpfile base "$base_json" '
		def scored_files($doc):
			($doc.files // [])
			| if type == "array" then . else [] end
			| map(select(type == "object"
				and (.path? | type) == "string"
				and (.readability? | type) == "object"
				and (.readability.value? | type) == "number"
				and (.readability.value? | isfinite)));
		(scored_files($base[0])
			| map({key: .path, value: .readability.value})
			| from_entries) as $base_scores
		| scored_files($head[0])
		| map(select($base_scores[.path] != null)
			| {
				path: .path,
				base: $base_scores[.path],
				head: .readability.value,
				drop: ($base_scores[.path] - .readability.value)
			})
		| map(select(.drop > 0))
		| sort_by(.drop)
		| reverse
		| .[:5]
		| .[]
		| "  \(.path): readability fell from \(.base) to \(.head) (delta -\(((.drop * 1000000 | round) / 1000000)))"
		')"

	if [[ -n "$drops" ]]; then
		{
			echo "Files with the largest readability drops:"
			printf '%s\n' "$drops"
		} >&2
	fi
}

check_working_tree_target() {
	local root="$1" target="$2" json="$3" floor="$4" label="$5"
	local scan_status=0 readability complexity

	scan_tree "$root" "$target" "$WORK_ROOT/$json" "$floor" || scan_status=$?
	validate_json "$WORK_ROOT/$json" "$label" "$scan_status"
	read -r readability complexity <<<"$(scores_from "$WORK_ROOT/$json")"
	echo "monostyle: $label readability=$readability complexity=$complexity"
	enforce_floor "$label" "$readability" "$complexity" "$floor"

	if [[ "$scan_status" -ne 0 ]]; then
		die "monostyle failed for $label (exit $scan_status)"
	fi
}

cmd_working_tree() {
	local root
	root="$(git rev-parse --show-toplevel)" || die "not inside a git repository"
	[[ -f "$root/monostyle.toml" ]] || die "monostyle.toml is missing from working tree"
	[[ -f "$root/devenv.nix" ]] || die "devenv.nix is missing from working tree"

	check_working_tree_target "$root" "." "working-tree.json" "$TREE_FLOOR" "working tree"
	check_working_tree_target "$root" "devenv.nix" "working-tree-devenv.json" "$DEVENV_FLOOR" "working tree (devenv.nix)"
}

# Runs head and base scans in parallel so a comparison costs one scan, then
# checks each exit status and score before trusting the readability delta.
cmd_compare() {
	local head_ref="$1" base_ref="$2"
	local head_commit base_commit head_dir base_dir

	head_commit="$(resolve_commit "$head_ref")"
	base_commit="$(resolve_commit "$base_ref")"

	head_dir="$WORK_ROOT/head"
	base_dir="$WORK_ROOT/base"
	extract_tree "$head_commit" "$head_dir"
	extract_tree "$base_commit" "$base_dir"
	[[ -f "$head_dir/monostyle.toml" ]] || die "monostyle.toml is missing from head $head_commit"
	[[ -f "$base_dir/monostyle.toml" ]] || die "monostyle.toml is missing from base $base_commit"
	[[ -f "$head_dir/devenv.nix" ]] || die "devenv.nix is missing from head $head_commit"

	local head_json base_json devenv_json
	head_json="$WORK_ROOT/head.json"
	base_json="$WORK_ROOT/base.json"
	devenv_json="$WORK_ROOT/head-devenv.json"

	local head_pid base_pid devenv_pid head_rc=0 base_rc=0 devenv_rc=0
	scan_tree "$head_dir" "." "$head_json" "$TREE_FLOOR" &
	head_pid=$!
	scan_tree "$base_dir" "." "$base_json" "" &
	base_pid=$!
	scan_tree "$head_dir" "devenv.nix" "$devenv_json" "$DEVENV_FLOOR" &
	devenv_pid=$!

	wait "$devenv_pid" || devenv_rc=$?
	wait "$base_pid" || base_rc=$?
	wait "$head_pid" || head_rc=$?

	validate_json "$head_json" "head $head_commit" "$head_rc"
	validate_json "$base_json" "base $base_commit" "$base_rc"
	validate_json "$devenv_json" "head $head_commit (devenv.nix)" "$devenv_rc"

	local head_r head_c base_r devenv_r devenv_c delta
	read -r head_r head_c <<<"$(scores_from "$head_json")"
	base_r="$(jq -r '.readability.value' "$base_json")"
	read -r devenv_r devenv_c <<<"$(scores_from "$devenv_json")"

	enforce_floor "head $head_commit" "$head_r" "$head_c" "$TREE_FLOOR"
	enforce_floor "head $head_commit (devenv.nix)" "$devenv_r" "$devenv_c" "$DEVENV_FLOOR"

	if [[ "$head_rc" -ne 0 ]]; then
		die "monostyle failed for head $head_commit (exit $head_rc)"
	fi

	if [[ "$base_rc" -ne 0 ]]; then
		die "monostyle failed for base $base_commit (exit $base_rc)"
	fi

	if [[ "$devenv_rc" -ne 0 ]]; then
		die "monostyle failed for head $head_commit (devenv.nix) (exit $devenv_rc)"
	fi

	delta="$(jq -nr --argjson h "$head_r" --argjson b "$base_r" '$h - $b')"
	echo "monostyle: base=$base_r head=$head_r delta=$delta"

	if ! jq -en --argjson h "$head_r" --argjson b "$base_r" '$h >= $b' >/dev/null; then
		report_readability_drops "$head_json" "$base_json"
		die "head $head_commit readability dropped relative to base (base=$base_r head=$head_r delta=$delta)"
	fi
}

main() {
	require_tool git
	require_tool tar
	require_tool jq
	require_tool "$MONOSTYLE_BIN"
	WORK_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/leptoskit-monostyle.XXXXXX")"

	local mode="${1:-working-tree}"
	if [[ "$#" -gt 0 ]]; then
		shift
	fi
	case "$mode" in
	working-tree)
		[[ "$#" -eq 0 ]] || die "usage: monostyle_check.sh working-tree"
		cmd_working_tree
		;;
	compare)
		[[ "$#" -eq 2 ]] || die "usage: monostyle_check.sh compare <head-ref> <base-ref>"
		cmd_compare "$1" "$2"
		;;
	*) die "usage: monostyle_check.sh working-tree | compare <head-ref> <base-ref>" ;;
	esac
}

main "$@"
