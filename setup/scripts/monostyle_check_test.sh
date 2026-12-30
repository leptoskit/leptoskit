#!/usr/bin/env bash
# Regression tests for setup/scripts/monostyle_check.sh using a fake monostyle binary.
set -euo pipefail

# Clear inherited repository-local git variables so git -C never targets a caller checkout.
while IFS= read -r git_var; do
	unset "$git_var"
done < <(git rev-parse --local-env-vars)

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
CHECK_SCRIPT="${MONOSTYLE_CHECK_SCRIPT:-$SCRIPT_DIR/monostyle_check.sh}"
CASE_ROOT="" CASE_RC=0 CASE_OUT="" CASE_ERR=""

cleanup() {
	if [[ -n "$CASE_ROOT" && -d "$CASE_ROOT" ]]; then
		rm -rf -- "$CASE_ROOT"
	fi
}
trap cleanup EXIT

fail() {
	echo "FAIL: $*" >&2
	exit 1
}
assert_eq() { [[ "$1" == "$2" ]] || fail "$3 (expected '$2', got '$1')"; }
assert_has() { [[ "$1" == *"$2"* ]] || fail "$3 (missing '$2' in: $1)"; }
assert_not_has() { [[ "$1" != *"$2"* ]] || fail "$3 (unexpected '$2' in: $1)"; }
assert_clean_tmp() {
	local left
	left="$(find "$CASE_ROOT/tmp" -mindepth 1 -maxdepth 1 2>/dev/null || true)"
	[[ -z "$left" ]] || fail "leaked temp dirs: $left"
}

write_mock() {
	cat >"$CASE_ROOT/bin/monostyle" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "${1:-}" != "check" ]; then
	echo "mock: expected check" >&2
	exit 2
fi
shift
target="$1"
shift
out=""
floor=""
while [ "$#" -gt 0 ]; do
	case "$1" in
	--output | -o)
		out="$2"
		shift 2
		;;
	--fail-under)
		floor="$2"
		shift 2
		;;
	--config | -c | --format | -f)
		shift 2
		;;
	*) shift ;;
	esac
done
if [ -f .crash ]; then
	exit 42
fi
file=".scores"
if [ "$target" = "devenv.nix" ]; then
	file=".devenv-scores"
fi
[ -f "$file" ] || {
	echo "mock: missing $file" >&2
	exit 2
}
read -r r c <"$file"
if [ -n "${MOCK_LOG:-}" ]; then
	printf '%s %s %s %s\n' "$(cat .marker 2>/dev/null || true)" "$target" "$r" "$c" >>"$MOCK_LOG"
fi
if [ -f .invalid-json ]; then
	printf '{"readability": ' >"$out"
	exit 0
fi
if [ -f .non-finite ]; then
	printf '{"readability":{"value":1e999},"complexity":{"value":90},"files":[]}' >"$out"
	exit 0
fi
files='[]'
if [ -f .files.json ]; then
	files="$(cat .files.json)"
fi
jq -nc --argjson r "$r" --argjson c "$c" --argjson files "$files" \
	'{readability:{value:$r},complexity:{value:$c},files:$files}' >"$out"
if [ -n "$floor" ]; then
	jq -en --argjson r "$r" --argjson c "$c" --argjson f "$floor" '$r >= $f and $c >= $f' >/dev/null || exit 1
fi
EOF
	chmod +x "$CASE_ROOT/bin/monostyle"
}

json_files() {
	local out='[' sep='' path value

	while [[ "$#" -ge 2 ]]; do
		path="$1"
		value="$2"
		shift 2
		out+="$sep{\"path\":\"$path\",\"readability\":{\"value\":$value}}"
		sep=','
	done

	out+=']'
	printf '%s' "$out"
}

# Build synthetic commits with git fast-import (no git config or real commits).
fi_blob() {
	local data="$1"$'\n'
	printf 'data %d\n%s\n' "${#data}" "$data"
}

fi_commit() {
	local ref="$1" parent="$2" marker="$3" scores="$4" dscores="$5" files="$6" flags="${7:-}"
	printf 'commit %s\ncommitter Test Fixture <fixture@example.invalid> 1700000000 +0000\n' "$ref"
	fi_blob "$marker"

	if [[ -n "$parent" ]]; then printf 'from %s\n' "$parent"; fi

	printf 'deleteall\n'
	printf 'M 100644 inline monostyle.toml\n'
	fi_blob $'[rules]\nmax-unit-lines = 100'
	printf 'M 100644 inline devenv.nix\n'
	fi_blob '{}'
	printf 'M 100644 inline .marker\n'
	fi_blob "$marker"

	printf 'M 100644 inline .scores\n'
	fi_blob "$scores"
	printf 'M 100644 inline .devenv-scores\n'
	fi_blob "$dscores"
	printf 'M 100644 inline .files.json\n'
	fi_blob "$files"

	case " $flags " in
	*" invalid-json "*)
		printf 'M 100644 inline .invalid-json\n'
		fi_blob 'marker'
		;;
	esac

	case " $flags " in
	*" non-finite "*)
		printf 'M 100644 inline .non-finite\n'
		fi_blob 'marker'
		;;
	esac

	case " $flags " in
	*" crash "*)
		printf 'M 100644 inline .crash\n'
		fi_blob 'marker'
		;;
	esac
}

setup_case() {
	cleanup
	CASE_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/monostyle-check-test.XXXXXX")"
	mkdir -p "$CASE_ROOT/repo" "$CASE_ROOT/bin" "$CASE_ROOT/tmp"
	write_mock

	git -C "$CASE_ROOT/repo" init -q -b main
	local base_files
	base_files="$(json_files "./src/stable.rs" 90)"

	{
		fi_commit refs/heads/main "" "base" "85.0 90.0" "100.0 100.0" "$base_files"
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

echo "test 1: working-tree pass and floors"
setup_case
run_check working-tree
assert_eq "$CASE_RC" "0" "working-tree should pass"
assert_has "$CASE_OUT" "working tree readability=85.0 complexity=90.0" "should report raw working tree scores"
assert_has "$CASE_OUT" "working tree (devenv.nix) readability=100.0 complexity=100.0" "should report devenv.nix scores"

printf '79.9999 95.0\n' >"$CASE_ROOT/repo/.scores"
run_check working-tree
assert_eq "$CASE_RC" "1" "working tree below 80 must fail"
assert_has "$CASE_ERR" "below floor 80" "should report working tree floor"

printf '85.0 90.0\n' >"$CASE_ROOT/repo/.scores"
printf '99.9999 100.0\n' >"$CASE_ROOT/repo/.devenv-scores"
run_check working-tree
assert_eq "$CASE_RC" "1" "devenv.nix below 100 must fail"
assert_has "$CASE_ERR" "below floor 100" "should report devenv.nix floor"
assert_clean_tmp

echo "test 2: compare equal and rising scores pass"
setup_case
{
	fi_commit refs/heads/equal refs/heads/main "equal" "85.0 90.0" "100.0 100.0" \
		"$(json_files "./src/stable.rs" 85)"
	fi_commit refs/heads/rise refs/heads/main "rise" "88.0 90.0" "100.0 100.0" \
		"$(json_files "./src/stable.rs" 88)"
} | git -C "$CASE_ROOT/repo" fast-import --quiet

run_check compare refs/heads/equal refs/heads/main
assert_eq "$CASE_RC" "0" "equal readability should pass"
assert_has "$CASE_OUT" "base=85.0 head=85.0 delta=0" "should print equal base, head and delta"

run_check compare refs/heads/rise refs/heads/main
assert_eq "$CASE_RC" "0" "rising readability should pass"
assert_has "$CASE_OUT" "base=85.0 head=88.0 delta=3" "should print rising base, head and delta"
assert_clean_tmp

echo "test 3: a readability drop above 80 fails and names the top falling files"
setup_case
base_files="$(json_files \
	"./src/drop1.rs" 90 "./src/drop2.rs" 90 "./src/drop3.rs" 90 \
	"./src/drop4.rs" 90 "./src/drop5.rs" 90 "./src/drop6.rs" 90 "./src/stable.rs" 95)"
head_files="$(json_files \
	"./src/drop1.rs" 80 "./src/drop2.rs" 82 "./src/drop3.rs" 84 \
	"./src/drop4.rs" 85 "./src/drop5.rs" 86 "./src/drop6.rs" 87 "./src/stable.rs" 95)"

{
	fi_commit refs/heads/drop-base refs/heads/main "drop-base" "90.0 95.0" "100.0 100.0" "$base_files"
	fi_commit refs/heads/drop refs/heads/drop-base "drop" "84.0 95.0" "100.0 100.0" "$head_files"
} | git -C "$CASE_ROOT/repo" fast-import --quiet

run_check compare refs/heads/drop refs/heads/drop-base
assert_eq "$CASE_RC" "1" "readability drop above 80 must fail"
assert_has "$CASE_OUT" "base=90.0 head=84.0 delta=-6" "should print base, head and negative delta"
assert_has "$CASE_ERR" "readability dropped relative to base" "should report readability drop"
assert_has "$CASE_ERR" "./src/drop1.rs" "should name the largest falling file"
assert_has "$CASE_ERR" "./src/drop5.rs" "should name the fifth largest falling file"
assert_not_has "$CASE_ERR" "./src/drop6.rs" "should list only the top five falling files"
assert_clean_tmp

echo "test 4: head below the 80 floor fails"
setup_case
{
	fi_commit refs/heads/below refs/heads/main "below" "79.9999 95.0" "100.0 100.0" \
		"$(json_files "./src/stable.rs" 79.9999)"
} | git -C "$CASE_ROOT/repo" fast-import --quiet

run_check compare refs/heads/below refs/heads/main
assert_eq "$CASE_RC" "1" "head below 80 must fail"
assert_has "$CASE_ERR" "below floor 80" "should report the head floor"
assert_clean_tmp

echo "test 5: base below 80 that improves to the floor passes"
setup_case
{
	fi_commit refs/heads/low-base refs/heads/main "low-base" "70.0 90.0" "100.0 100.0" \
		"$(json_files "./src/stable.rs" 70)"
	fi_commit refs/heads/low-head refs/heads/low-base "low-head" "80.0 90.0" "100.0 100.0" \
		"$(json_files "./src/stable.rs" 80)"
} | git -C "$CASE_ROOT/repo" fast-import --quiet

run_check compare refs/heads/low-head refs/heads/low-base
assert_eq "$CASE_RC" "0" "base below 80 improving to 80 should pass"
assert_has "$CASE_OUT" "base=70.0 head=80.0 delta=10" "should compare against the low base"
assert_clean_tmp

echo "test 6: invalid and non-finite JSON scores fail closed"
setup_case
{
	fi_commit refs/heads/bad-json refs/heads/main "bad-json" "88.0 90.0" "100.0 100.0" \
		"$(json_files "./src/stable.rs" 88)" invalid-json
	fi_commit refs/heads/non-finite refs/heads/main "non-finite" "88.0 90.0" "100.0 100.0" \
		"$(json_files "./src/stable.rs" 88)" non-finite
} | git -C "$CASE_ROOT/repo" fast-import --quiet

run_check compare refs/heads/bad-json refs/heads/main
assert_eq "$CASE_RC" "1" "invalid JSON must fail"
assert_has "$CASE_ERR" "invalid monostyle JSON" "should report invalid JSON scores"

run_check compare refs/heads/non-finite refs/heads/main
assert_eq "$CASE_RC" "1" "non-finite scores must fail"
assert_has "$CASE_ERR" "invalid monostyle JSON" "should report non-finite scores"
assert_clean_tmp

echo "test 7: unresolvable commit and archive failure fail closed"
setup_case
run_check compare refs/heads/main refs/heads/does-not-exist
assert_eq "$CASE_RC" "1" "unresolvable base must fail"
assert_has "$CASE_ERR" "cannot resolve commit" "should report the unresolved commit"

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
chmod +x "$CASE_ROOT/fail-git/git"

PATH="$CASE_ROOT/fail-git:$PATH" run_check compare refs/heads/main refs/heads/main
assert_eq "$CASE_RC" "1" "failing git archive must fail closed"
assert_has "$CASE_ERR" "failed to extract commit" "should report the archive failure"
assert_clean_tmp

echo "test 8: one scan crashing fails closed"
setup_case
{
	fi_commit refs/heads/crash-base refs/heads/main "crash-base" "85.0 90.0" "100.0 100.0" \
		"$(json_files "./src/stable.rs" 85)" crash
	fi_commit refs/heads/crash-head refs/heads/crash-base "crash-head" "88.0 90.0" "100.0 100.0" \
		"$(json_files "./src/stable.rs" 88)"
} | git -C "$CASE_ROOT/repo" fast-import --quiet

run_check compare refs/heads/crash-head refs/heads/crash-base
assert_eq "$CASE_RC" "1" "a crashing base scan must fail"
assert_has "$CASE_ERR" "monostyle scan failed for base" "should report the crashing scan"
assert_has "$CASE_ERR" "exit 42" "should include the scan exit status"
assert_clean_tmp

echo "monostyle_check_test: all 8 suites passed"
