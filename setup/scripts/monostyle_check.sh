#!/usr/bin/env bash
# Shared Monostyle enforcement for local checks, pre-push hooks, and CI.
#
# Subcommands:
#   working-tree           Check the working tree (80 floor + devenv.nix 100).
#   ref <git-ref>          Check an exact commit via git archive.
#   compare <head> <base>  Check <head> and fail on any readability drop vs <base>.
#   pre-push [--stdin]     Check each unique pushed commit against floors and local
#                          merge-base with refs/remotes/origin/main when available.
set -euo pipefail

readonly TREE_FLOOR=80
readonly DEVENV_FLOOR=100
readonly MONOSTYLE_BIN="${MONOSTYLE_BIN:-monostyle}"

WORK_ROOT=""
cleanup() { if [[ -n "$WORK_ROOT" && -d "$WORK_ROOT" ]]; then rm -rf -- "$WORK_ROOT"; fi; }
trap cleanup EXIT

die() {
	echo "error: $*" >&2
	exit 1
}
require_tool() { command -v "$1" >/dev/null 2>&1 || die "required tool not found: $1"; }
resolve_commit() { git rev-parse --verify --quiet "${1}^{commit}" || die "cannot resolve commit: $1"; }

extract_tree() {
	local commit="$1" dest="$WORK_ROOT/tree-$2"
	mkdir -p "$dest" || die "failed to create temp dir: $dest"
	git archive --format=tar "$commit" | tar -xf - -C "$dest" || die "failed to extract commit $commit"
	EXTRACTED_DIR="$dest"
}

measure() {
	local dir="$1" target="$2" json="$3" floor="$4" label="$5" rc=0
	local -a args=(check "$target" --config monostyle.toml --format json --output "$json")
	if [[ -n "$floor" ]]; then args+=(--fail-under "$floor"); fi

	(cd "$dir" && "$MONOSTYLE_BIN" "${args[@]}") || rc=$?
	[[ -s "$json" ]] || die "monostyle did not write JSON output for $label"

	local scores r c
	scores="$(jq -er '
		(.readability.value) as $r | (.complexity.value) as $c |
		if ($r | type) != "number" or ($c | type) != "number" or ($r | isfinite | not) or ($c | isfinite | not)
		then error("missing or non-finite monostyle scores") else "\($r) \($c)" end
	' "$json")" || die "invalid monostyle JSON scores for $label"
	read -r r c <<<"$scores"
	echo "monostyle: $label readability=$r complexity=$c"

	[[ "$rc" -eq 0 ]] || die "monostyle failed for $label (exit $rc)"
	if [[ -n "$floor" ]] && ! jq -en --argjson r "$r" --argjson c "$c" --argjson f "$floor" \
		'$r >= $f and $c >= $f' >/dev/null; then
		die "$label scored below exact floor $floor (readability=$r complexity=$c)"
	fi
	MEASURED_R="$r"
}

check_tree_dir() {
	local dir="$1" label="$2" tag="$3"
	[[ -f "$dir/monostyle.toml" ]] || die "monostyle.toml is missing from $label"
	[[ -f "$dir/devenv.nix" ]] || die "devenv.nix is missing from $label"
	measure "$dir" "." "$WORK_ROOT/$tag-tree.json" "$TREE_FLOOR" "$label"
	TREE_R="$MEASURED_R"
	measure "$dir" "devenv.nix" "$WORK_ROOT/$tag-devenv.json" "$DEVENV_FLOOR" "$label (devenv.nix)"
}

base_readability() {
	local commit="$1" cache="$WORK_ROOT/base-$1.score"
	if [[ -f "$cache" ]]; then
		BASE_R="$(cat "$cache")"
		return 0
	fi
	extract_tree "$commit" "base-$commit"
	local dir="$EXTRACTED_DIR"
	[[ -f "$dir/monostyle.toml" ]] || die "monostyle.toml is missing from base commit $commit"
	measure "$dir" "." "$WORK_ROOT/base-$commit.json" "" "base $commit" >&2
	printf '%s\n' "$MEASURED_R" >"$cache"
	BASE_R="$MEASURED_R"
}

check_ref_with_base() {
	local head_commit="$1" base_commit="${2:-}" head_dir head_r base_r delta
	extract_tree "$head_commit" "head-$head_commit"
	head_dir="$EXTRACTED_DIR"
	check_tree_dir "$head_dir" "head $head_commit" "head-$head_commit"
	head_r="$TREE_R"
	if [[ -n "$base_commit" ]]; then
		base_readability "$base_commit"
		base_r="$BASE_R"
		delta="$(jq -nr --argjson h "$head_r" --argjson b "$base_r" '$h - $b')"
		echo "monostyle: head $head_commit readability base=$base_r head=$head_r delta=$delta"
		jq -en --argjson h "$head_r" --argjson b "$base_r" '$h >= $b' >/dev/null ||
			die "head $head_commit readability dropped relative to base (base=$base_r head=$head_r delta=$delta)"
	fi
}

parse_pre_push_commits() {
	local input_file="$1" seen_file="$WORK_ROOT/seen-commits" line lref lsha rref rsha extra commit
	: >"$seen_file"
	while IFS= read -r line || [[ -n "$line" ]]; do
		if [[ -z "$line" ]]; then continue; fi
		extra=""
		read -r lref lsha rref rsha extra <<<"$line"
		[[ -n "${lref:-}" && -n "${lsha:-}" && -n "${rref:-}" && -n "${rsha:-}" && -z "$extra" ]] ||
			die "malformed pre-push ref line: $line"
		[[ "$lsha" =~ ^([0-9a-fA-F]{40}|[0-9a-fA-F]{64})$ && "$rsha" =~ ^([0-9a-fA-F]{40}|[0-9a-fA-F]{64})$ ]] ||
			die "invalid object id in pre-push input: $line"
		if [[ "$lsha" =~ ^0+$ ]]; then
			echo "monostyle: skipping deletion for $rref" >&2
			continue
		fi
		commit="$(resolve_commit "$lsha")"
		if ! grep -Fxq "$commit" "$seen_file"; then
			printf '%s\n' "$commit" >>"$seen_file"
			printf '%s\n' "$commit"
		fi
	done <"$input_file"
}

cmd_pre_push() {
	local input_file="$WORK_ROOT/pre-push-refs"
	if [[ "${1:-}" == "--stdin" ]]; then
		cat >"$input_file"
	elif [[ -n "${1:-}" ]]; then
		die "usage: monostyle_check.sh pre-push [--stdin]"
	elif [[ -n "${LEPTOSKIT_PRE_PUSH_REFS_FILE:-}" ]]; then
		[[ -r "$LEPTOSKIT_PRE_PUSH_REFS_FILE" ]] || die "pre-push refs file is not readable: $LEPTOSKIT_PRE_PUSH_REFS_FILE"
		input_file="$LEPTOSKIT_PRE_PUSH_REFS_FILE"
	else
		echo "monostyle: no pre-push refs provided; checking HEAD commit snapshot"
		printf 'refs/heads/HEAD %s refs/heads/HEAD 0000000000000000000000000000000000000000\n' "$(resolve_commit HEAD)" >"$input_file"
	fi

	local parsed_file="$WORK_ROOT/pre-push-commits" has_origin_main=0 commit base_commit=""
	parse_pre_push_commits "$input_file" >"$parsed_file"
	if [[ ! -s "$parsed_file" ]]; then
		echo "monostyle: no commits to check for push"
		return 0
	fi

	git rev-parse --verify --quiet "refs/remotes/origin/main^{commit}" >/dev/null && has_origin_main=1
	[[ "$has_origin_main" -eq 1 ]] || echo "monostyle: refs/remotes/origin/main not available locally; enforcing absolute floors only (CI compares the PR merge)" >&2

	while IFS= read -r commit; do
		base_commit=""
		if [[ "$has_origin_main" -eq 1 ]]; then
			if ! base_commit="$(git merge-base "$commit" refs/remotes/origin/main 2>/dev/null)"; then
				echo "monostyle: no merge-base with refs/remotes/origin/main for $commit; enforcing absolute floors only" >&2
			fi
		fi
		if [[ "$base_commit" == "$commit" ]]; then base_commit=""; fi
		check_ref_with_base "$commit" "$base_commit"
	done <"$parsed_file"
}

main() {
	require_tool git
	require_tool tar
	require_tool jq
	require_tool "$MONOSTYLE_BIN"
	WORK_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/leptoskit-monostyle.XXXXXX")"

	local mode="${1:-working-tree}" head_commit base_commit
	if [[ "$#" -gt 0 ]]; then shift; fi
	case "$mode" in
	working-tree) check_tree_dir "$(git rev-parse --show-toplevel)" "working tree" "working-tree" ;;
	ref)
		[[ -n "${1:-}" ]] || die "usage: monostyle_check.sh ref <git-ref>"
		head_commit="$(resolve_commit "$1")"
		check_ref_with_base "$head_commit"
		;;
	compare)
		[[ -n "${1:-}" && -n "${2:-}" ]] || die "usage: monostyle_check.sh compare <head-ref> <base-ref>"
		head_commit="$(resolve_commit "$1")"
		base_commit="$(resolve_commit "$2")"
		check_ref_with_base "$head_commit" "$base_commit"
		;;
	pre-push) cmd_pre_push "$@" ;;
	*) die "unknown subcommand: $mode" ;;
	esac
}

main "$@"
