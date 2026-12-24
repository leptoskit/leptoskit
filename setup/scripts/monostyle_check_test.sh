#!/usr/bin/env bash
# Regression tests for setup/scripts/monostyle_check.sh using git fast-import.
set -euo pipefail

# Clear inherited repository-local git variables so git -C never targets a caller checkout.
while IFS= read -r git_var; do
	unset "$git_var"
done < <(git rev-parse --local-env-vars)

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
CHECK_SCRIPT="${MONOSTYLE_CHECK_SCRIPT:-$SCRIPT_DIR/monostyle_check.sh}"
ZEROS="0000000000000000000000000000000000000000"
CASE_ROOT="" CASE_RC=0 CASE_OUT="" CASE_ERR=""

cleanup() { if [[ -n "$CASE_ROOT" && -d "$CASE_ROOT" ]]; then rm -rf -- "$CASE_ROOT"; fi; }
trap cleanup EXIT
fail() {
	echo "FAIL: $*" >&2
	exit 1
}
assert_eq() { [[ "$1" == "$2" ]] || fail "$3 (expected '$2', got '$1')"; }
assert_has() { [[ "$1" == *"$2"* ]] || fail "$3 (missing '$2' in: $1)"; }
assert_clean_tmp() {
	local left
	left="$(find "$CASE_ROOT/tmp" -mindepth 1 -maxdepth 1 2>/dev/null || true)"
	[[ -z "$left" ]] || fail "leaked temp dirs: $left"
}

write_mock() {
	cat >"$CASE_ROOT/bin/monostyle" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
shift; target="$1"; shift; out=""; floor=""
while [[ "$#" -gt 0 ]]; do
	case "$1" in
	--output | -o) out="$2"; shift 2 ;;
	--fail-under) floor="$2"; shift 2 ;;
	--config | -c | --format | -f) shift 2 ;;
	*) shift ;;
	esac
done
file=".scores"
if [[ "$target" == "devenv.nix" ]]; then file=".devenv-scores"; fi
[[ -f "$file" ]] || { echo "mock: missing $file" >&2; exit 2; }
read -r r c <"$file"
if [[ -n "${MOCK_LOG:-}" ]]; then printf '%s %s %s %s\n' "$(cat .marker)" "$target" "$r" "$c" >>"$MOCK_LOG"; fi
if [[ -n "$out" ]]; then jq -nc --argjson r "$r" --argjson c "$c" '{readability:{value:$r},complexity:{value:$c},floor_violations:[]}' >"$out"; fi
if [[ -n "$floor" && -z "${MOCK_SKIP_FLOOR:-}" ]]; then
	jq -en --argjson r "$r" --argjson c "$c" --argjson f "$floor" '$r >= $f and $c >= $f' >/dev/null || exit 1
fi
EOF
	chmod 0755 "$CASE_ROOT/bin/monostyle"
}

# Build synthetic commits with git fast-import (no git config or real commits).
fi_blob() {
	local data="$1"$'\n'
	printf 'data %d\n%s\n' "${#data}" "$data"
}

fi_commit() {
	local ref="$1" mark="$2" parent="$3" marker="$4" scores="$5" dscores="$6" cfg="${7:-present}"
	printf 'commit %s\nmark :%d\ncommitter Test Fixture <fixture@example.invalid> 1700000000 +0000\n' "$ref" "$mark"
	fi_blob "$marker"
	if [[ -n "$parent" ]]; then printf 'from %s\n' "$parent"; fi
	printf 'deleteall\n'
	if [[ "$cfg" == "present" ]]; then
		printf 'M 100644 inline monostyle.toml\n'
		fi_blob $'[rules]\nmax-unit-lines = 100'
	fi
	printf 'M 100644 inline devenv.nix\n'
	fi_blob '{}'
	printf 'M 100644 inline .marker\n'
	fi_blob "$marker"
	printf 'M 100644 inline .scores\n'
	fi_blob "$scores"
	printf 'M 100644 inline .devenv-scores\n'
	fi_blob "$dscores"
}

setup_case() {
	cleanup
	CASE_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/monostyle-check-test.XXXXXX")"
	mkdir -p "$CASE_ROOT/repo" "$CASE_ROOT/bin" "$CASE_ROOT/tmp"
	write_mock
	git -C "$CASE_ROOT/repo" init -q -b main
	{
		fi_commit refs/heads/main 1 "" "base" "88.1234 90.0" "100.0 100.0"
		fi_commit refs/remotes/origin/main 2 :1 "origin" "88.1234 90.0" "100.0 100.0"
	} | git -C "$CASE_ROOT/repo" fast-import --quiet
	git -C "$CASE_ROOT/repo" checkout -q -f main
}

run_check() {
	CASE_RC=0
	(cd "$CASE_ROOT/repo" && TMPDIR="$CASE_ROOT/tmp" MONOSTYLE_BIN="$CASE_ROOT/bin/monostyle" \
		bash "$CHECK_SCRIPT" "$@") >"$CASE_ROOT/out" 2>"$CASE_ROOT/err" || CASE_RC=$?
	CASE_OUT="$(cat "$CASE_ROOT/out")"
	CASE_ERR="$(cat "$CASE_ROOT/err")"
}

echo "test 1: working-tree pass and raw unrounded floor checks"
setup_case
run_check working-tree
assert_eq "$CASE_RC" "0" "working-tree should pass"
assert_has "$CASE_OUT" "readability=88.1234 complexity=90" "should report raw scores"
for pair in "79.9999 95.0:100.0 100.0:exact floor 80" "95.0 79.9999:100.0 100.0:exact floor 80" "95.0 95.0:99.9999 100.0:devenv.nix"; do
	IFS=: read -r sc dsc expect <<<"$pair"
	printf '%s\n' "$sc" >"$CASE_ROOT/repo/.scores"
	printf '%s\n' "$dsc" >"$CASE_ROOT/repo/.devenv-scores"
	MOCK_SKIP_FLOOR=1 run_check working-tree
	assert_eq "$CASE_RC" "1" "sub-floor score ($sc / $dsc) must fail"
	assert_has "$CASE_ERR" "$expect" "should report failure reason"
done
assert_clean_tmp

echo "test 2: ref ignores dirty checkout and missing monostyle.toml fails"
setup_case
printf '10.0 10.0\n' >"$CASE_ROOT/repo/.scores"
run_check ref HEAD
assert_eq "$CASE_RC" "0" "ref HEAD should ignore dirty working tree"
assert_has "$CASE_OUT" "readability=88.1234 complexity=90" "should read committed snapshot"
{ fi_commit refs/heads/no-cfg 3 refs/heads/main "no-cfg" "90.0 90.0" "100.0 100.0" missing; } | git -C "$CASE_ROOT/repo" fast-import --quiet
run_check ref refs/heads/no-cfg
assert_eq "$CASE_RC" "1" "missing monostyle.toml must fail"
assert_has "$CASE_ERR" "monostyle.toml is missing" "should explain missing config"
assert_clean_tmp

echo "test 3: compare equal/improved, readability drop, and merge vs first parent"
setup_case
{
	fi_commit refs/heads/equal 3 refs/heads/main "equal" "88.1234 80.0" "100.0 100.0"
	fi_commit refs/heads/drop 4 refs/heads/main "drop" "88.1233 95.0" "100.0 100.0"
	fi_commit refs/heads/feat 5 refs/heads/main "feat" "90.5 85.0" "100.0 100.0"
	printf 'commit refs/heads/merged\nmark :6\ncommitter Test Fixture <fixture@example.invalid> 1700000000 +0000\n'
	fi_blob "merge feat"
	printf 'from refs/heads/main\nmerge :5\nM 100644 inline .scores\n'
	fi_blob "90.5 85.0"
	printf 'M 100644 inline .marker\n'
	fi_blob "merged"
} | git -C "$CASE_ROOT/repo" fast-import --quiet
run_check compare refs/heads/equal refs/heads/main
assert_eq "$CASE_RC" "0" "equal readability should pass"
run_check compare refs/heads/drop refs/heads/main
assert_eq "$CASE_RC" "1" "0.0001 readability drop must fail"
assert_has "$CASE_ERR" "readability dropped relative to base" "should report readability drop"
run_check compare refs/heads/equal refs/heads/does-not-exist
assert_eq "$CASE_RC" "1" "invalid base ref in compare must fail"
assert_has "$CASE_ERR" "cannot resolve commit" "should report unresolved base commit"
printf '1.0 1.0\n' >"$CASE_ROOT/repo/.scores"
run_check compare refs/heads/merged refs/heads/merged^1
assert_eq "$CASE_RC" "0" "merge commit compare should ignore dirty checkout"
assert_has "$CASE_OUT" "base=88.1234 head=90.5" "should compare merge against first parent"
mkdir -p "$CASE_ROOT/fail-git"
real_git="$(command -v git)"
cat >"$CASE_ROOT/fail-git/git" <<EOF
#!/usr/bin/env bash
if [[ "\${1:-}" == "archive" ]]; then
	echo "archive boom" >&2
	exit 23
fi
exec $(printf '%q' "$real_git") "\$@"
EOF
chmod 0755 "$CASE_ROOT/fail-git/git"
PATH="$CASE_ROOT/fail-git:$PATH" run_check ref refs/heads/main
assert_eq "$CASE_RC" "1" "failing git archive must fail closed"
assert_has "$CASE_ERR" "failed to extract commit" "should report archive failure"
assert_clean_tmp

echo "test 4: pre-push catches non-HEAD drop above 80, caches base, skips deletions"
setup_case
{
	fi_commit refs/heads/good 3 refs/remotes/origin/main "good" "89.0 90.0" "100.0 100.0"
	fi_commit refs/heads/drop-above-80 4 refs/remotes/origin/main "drop80" "85.0 90.0" "100.0 100.0"
} | git -C "$CASE_ROOT/repo" fast-import --quiet
good_sha="$(git -C "$CASE_ROOT/repo" rev-parse refs/heads/good)"
drop_sha="$(git -C "$CASE_ROOT/repo" rev-parse refs/heads/drop-above-80)"
log_file="$CASE_ROOT/mock.log"
printf 'refs/heads/del %s refs/heads/del %s\nrefs/heads/good %s refs/heads/good %s\nrefs/heads/dup %s refs/heads/dup %s\nrefs/heads/drop %s refs/heads/drop %s\n' \
	"$ZEROS" "$good_sha" "$good_sha" "$ZEROS" "$good_sha" "$ZEROS" "$drop_sha" "$ZEROS" >"$CASE_ROOT/refs"
MOCK_LOG="$log_file" LEPTOSKIT_PRE_PUSH_REFS_FILE="$CASE_ROOT/refs" run_check pre-push
assert_eq "$CASE_RC" "1" "non-HEAD readability drop above 80 must fail pre-push"
assert_has "$CASE_ERR" "skipping deletion" "should skip deletion"
assert_has "$CASE_ERR" "readability dropped relative to base" "should catch drop above 80"
base_runs="$(grep -c '^origin \. ' "$log_file" || true)"
assert_eq "$base_runs" "1" "shared merge-base should be scored only once"
dup_runs="$(grep -c '^good \. ' "$log_file" || true)"
assert_eq "$dup_runs" "1" "duplicate pushed commit should be scored only once"
assert_clean_tmp

echo "test 5: pre-push empty, deletion-only, missing origin/main, and malformed input"
setup_case
head_sha="$(git -C "$CASE_ROOT/repo" rev-parse HEAD)"
: >"$CASE_ROOT/empty"
LEPTOSKIT_PRE_PUSH_REFS_FILE="$CASE_ROOT/empty" run_check pre-push
assert_eq "$CASE_RC" "0" "empty pre-push input should pass"
assert_has "$CASE_OUT" "no commits to check" "should report nothing to check"
printf 'refs/heads/old %s refs/heads/old %s\n' "$ZEROS" "$head_sha" >"$CASE_ROOT/del"
LEPTOSKIT_PRE_PUSH_REFS_FILE="$CASE_ROOT/del" run_check pre-push
assert_eq "$CASE_RC" "0" "deletion-only pre-push should pass"
git -C "$CASE_ROOT/repo" update-ref -d refs/remotes/origin/main
printf 'refs/heads/main %s refs/heads/main %s\n' "$head_sha" "$ZEROS" >"$CASE_ROOT/one"
LEPTOSKIT_PRE_PUSH_REFS_FILE="$CASE_ROOT/one" run_check pre-push
assert_eq "$CASE_RC" "0" "missing origin/main should fall back to absolute floors"
assert_has "$CASE_ERR" "refs/remotes/origin/main not available locally" "should emit diagnostic"
printf 'bad line\n' >"$CASE_ROOT/bad"
LEPTOSKIT_PRE_PUSH_REFS_FILE="$CASE_ROOT/bad" run_check pre-push
assert_eq "$CASE_RC" "1" "malformed pre-push line must fail"
LEPTOSKIT_PRE_PUSH_REFS_FILE="$CASE_ROOT/missing" run_check pre-push
assert_eq "$CASE_RC" "1" "unreadable refs file must fail"
printf 'refs/heads/main not-a-sha refs/heads/main %s\n' "$ZEROS" >"$CASE_ROOT/bad-sha"
LEPTOSKIT_PRE_PUSH_REFS_FILE="$CASE_ROOT/bad-sha" run_check pre-push
assert_eq "$CASE_RC" "1" "invalid sha must fail"
assert_clean_tmp

echo "monostyle_check_test: all 5 suites passed"
