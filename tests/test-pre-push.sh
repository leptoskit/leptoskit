#!/usr/bin/env bash
# Exercises the real pre-push hook against disposable repositories whose only
# remotes are local bare repositories. No test push leaves this machine and no
# fake secret marker is written into the checkout that owns this script.
set -euo pipefail
export GIT_ALLOW_PROTOCOL=file

while IFS= read -r git_var; do
	unset "$git_var"
done < <(git rev-parse --local-env-vars 2>/dev/null || true)
for env_var in PRE_COMMIT_FROM_REF PRE_COMMIT_LOCAL_BRANCH PRE_COMMIT_ORIGIN PRE_COMMIT_REMOTE_BRANCH PRE_COMMIT_REMOTE_NAME PRE_COMMIT_REMOTE_URL PRE_COMMIT_SOURCE PRE_COMMIT_TO_REF LEPTOSKIT_PRE_PUSH_INPUT; do
	unset "$env_var"
done

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
hook_source="${PRE_PUSH_HOOK:-$repo_root/.devenv/profile/bin/git-hooks:pre-push}"
if [ ! -x "$hook_source" ]; then
	echo "missing pre-push hook at $hook_source; run devenv shell -- true first" >&2
	exit 1
fi

root="$(mktemp -d "${TMPDIR:-/tmp}/leptoskit-pre-push-test.XXXXXX")"
cleanup() {
	rm -rf -- "$root"
}
trap cleanup EXIT

origin="$root/origin.git"
other="$root/other.git"
work="$root/work"
work_hook="$work/.git/hooks/pre-push"
git init --bare -q "$origin"
git init --bare -q "$other"
git init -q -b main "$work"
git -C "$work" remote add origin "$origin"
git -C "$work" remote add other "$other"
cp -- "$hook_source" "$work_hook"
chmod 0755 "$work_hook"
cp -- "$repo_root/rustfmt.toml" "$repo_root/dprint.json" "$work/"

cat >"$work/README.md" <<'EOF'
# Pre-push hook test repository

This repository is disposable.
EOF
printf 'fn main() {\n\tprintln!("ok");\n}\n' >"$work/hello.rs"
printf 'mod child;\n\npub fn answer() -> i32 {\n\t42\n}\n' >"$work/lib.rs"
printf 'pub fn child() -> i32 {\n\t1\n}\n' >"$work/child.rs"
git -C "$work" add .
git -C "$work" commit -q -m "base"

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

expect_rejected() {
	local name="$1"
	shift
	local log="$root/$name.log"
	if git -C "$work" "$@" >"$log" 2>&1; then
		cat "$log" >&2
		fail "$name push should have been rejected"
	fi
	echo "rejected: $name"
}

ref_exists() {
	local remote="$1"
	local ref="$2"
	git --git-dir="$remote" rev-parse --verify --quiet "$ref" >/dev/null
}

# A valid-looking credential assembled at runtime, so this tracked script never
# contains the full marker itself.
secret_marker="$(printf 'AKIA%s' 'Z3X7QW2RT5YU9PLM')"
write_secret() {
	local file="$1"
	local target_root="${2:-$work}"
	printf 'token = "%s"\n' "$secret_marker" >"$target_root/$file"
}

make_branch() {
	local branch="$1"
	local base="$2"
	git -C "$work" checkout -q "$base"
	git -C "$work" checkout -q -b "$branch"
}

# Root push exercises the conservative fallback for a remote with no tracking
# refs; it is also the clean push whose timing we report.
root_log="$root/root-push.log"
git -C "$work" push origin HEAD:refs/heads/main >"$root_log" 2>&1
grep -q "Currently running: gitleaks" "$root_log" || fail "root push did not run gitleaks"
grep -q "Currently running: dprint check" "$root_log" || fail "root push did not run dprint"

clean_log="$root/clean-push.log"
git -C "$work" checkout -q -b clean-feature main
printf '# Clean feature\n\nThis file is formatted.\n' >"$work/clean.md"
printf '\n// Clean feature change.\n' >>"$work/lib.rs"
git -C "$work" add clean.md lib.rs
git -C "$work" commit -q -m "clean feature"
clean_start="$(date +%s%N)"
git -C "$work" push origin clean-feature >"$clean_log" 2>&1
clean_end="$(date +%s%N)"
clean_ms=$(((clean_end - clean_start) / 1000000))
grep -q "Currently running: gitleaks" "$clean_log" || fail "clean push did not run gitleaks"
grep -q "Currently running: dprint check" "$clean_log" || fail "clean push did not run dprint"
ref_exists "$origin" refs/heads/clean-feature || fail "clean branch was not pushed"
echo "timing: clean feature push ${clean_ms}ms (hook plus local transfer)"

# Changed-file names are read NUL-delimited and passed to the tools as paths,
# including names that start with a dash or contain spaces and newlines.
untrusted_dash="-untrusted.rs"
untrusted_markdown=$'-untrusted name\nline.md'
make_branch untrusted-paths main
printf 'fn main() {\n\tprintln!("ok");\n}\n' >"$work/$untrusted_dash"
printf '# Untrusted path\n\nFormatted.\n' >"$work/$untrusted_markdown"
git -C "$work" add -- "$untrusted_dash" "$untrusted_markdown"
git -C "$work" commit -q -m "untrusted file names"
git -C "$work" checkout -q main
untrusted_log="$root/untrusted-paths.log"
git -C "$work" push origin untrusted-paths >"$untrusted_log" 2>&1
grep -q "Currently running: leptoskit format" "$untrusted_log" || fail "untrusted paths did not run rustfmt"
grep -q "Currently running: dprint check" "$untrusted_log" || fail "untrusted paths did not run dprint"
ref_exists "$origin" refs/heads/untrusted-paths || fail "untrusted-paths branch was not pushed"

# A secret on a branch that is not checked out used to be skipped because the
# old hook compared HEAD with origin/main.
make_branch leak-non-head main
write_secret secret-non-head.txt
git -C "$work" add secret-non-head.txt
git -C "$work" commit -q -m "secret on non-HEAD branch"
git -C "$work" checkout -q main
expect_rejected leak-non-head push origin leak-non-head
grep -q "RuleID:" "$root/leak-non-head.log" || fail "leak-non-head was not rejected by gitleaks"
! ref_exists "$origin" refs/heads/leak-non-head || fail "rejected non-HEAD branch appeared on origin"

# A detached HEAD push carries the commit in Git's pre-push input rather than
# on a named checked-out branch.
git -C "$work" checkout -q --detach main
write_secret secret-detached.txt
git -C "$work" add secret-detached.txt
git -C "$work" commit -q -m "secret on detached HEAD"
expect_rejected leak-detached push origin HEAD:refs/heads/leak-detached
grep -q "RuleID:" "$root/leak-detached.log" || fail "leak-detached was not rejected by gitleaks"
! ref_exists "$origin" refs/heads/leak-detached || fail "rejected detached branch appeared on origin"
git -C "$work" checkout -q main

# One clean ref and one leaking ref in the same push: every ref in the
# pre-push input must be scanned, not just the first.
make_branch multi-clean main
printf '# Multi clean\n\nFormatted.\n' >"$work/multi-clean.md"
git -C "$work" add multi-clean.md
git -C "$work" commit -q -m "clean ref in multi-ref push"
make_branch multi-leak main
write_secret secret-multi.txt
git -C "$work" add secret-multi.txt
git -C "$work" commit -q -m "leaking ref in multi-ref push"
git -C "$work" checkout -q main
expect_rejected multi-ref push origin multi-clean multi-leak
grep -q "RuleID:" "$root/multi-ref.log" || fail "multi-ref push did not report gitleaks finding"
! ref_exists "$origin" refs/heads/multi-clean || fail "rejected multi-ref push created clean ref"
! ref_exists "$origin" refs/heads/multi-leak || fail "rejected multi-ref push created leak ref"

# The same commit is reachable from an origin tracking ref, but the push goes
# to another remote. Local tracking refs are never a safe baseline, so the
# secret is still scanned and the push rejected.
make_branch other-leak main
write_secret secret-other.txt
git -C "$work" add secret-other.txt
git -C "$work" commit -q -m "secret for another remote"
other_sha="$(git -C "$work" rev-parse other-leak)"
main_sha="$(git -C "$work" rev-parse main)"
git -C "$work" update-ref refs/remotes/origin/present "$other_sha"
git -C "$work" update-ref refs/remotes/other/main "$main_sha"
git -C "$work" checkout -q main
expect_rejected other-remote push other other-leak
grep -q "RuleID:" "$root/other-remote.log" || fail "other remote push was not rejected by gitleaks"
! ref_exists "$other" refs/heads/other-leak || fail "rejected other-remote branch appeared on other"
git -C "$work" update-ref -d refs/remotes/origin/present
git -C "$work" update-ref -d refs/remotes/other/main

# Formatting is checked from the pushed commit, not from whichever files happen
# to sit in the current working tree.
make_branch bad-rust main
printf 'fn main(){let x=1;}\n' >"$work/bad.rs"
git -C "$work" add bad.rs
git -C "$work" commit -q -m "unformatted Rust"
git -C "$work" checkout -q main
expect_rejected bad-rust push origin bad-rust
grep -q "Currently running: leptoskit format" "$root/bad-rust.log" || fail "bad-rust did not run rustfmt"
grep -q "Diff in" "$root/bad-rust.log" || fail "bad-rust did not report a formatting diff"
! ref_exists "$origin" refs/heads/bad-rust || fail "rejected bad-rust branch appeared on origin"

make_branch bad-markdown main
printf 'bad  formatting\n' >"$work/bad.md"
git -C "$work" add bad.md
git -C "$work" commit -q -m "unformatted Markdown"
git -C "$work" checkout -q main
expect_rejected bad-markdown push origin bad-markdown
grep -q "Currently running: dprint check" "$root/bad-markdown.log" || fail "bad-markdown did not run dprint"
grep -q "not formatted" "$root/bad-markdown.log" || fail "bad-markdown did not report a formatting diff"
! ref_exists "$origin" refs/heads/bad-markdown || fail "rejected bad-markdown branch appeared on origin"

# The prek hook passes one ref's fields through environment variables.
make_branch env-leak main
write_secret secret-env.txt
git -C "$work" add secret-env.txt
git -C "$work" commit -q -m "secret through prek env"
env_leak_sha="$(git -C "$work" rev-parse env-leak)"
git -C "$work" checkout -q main
if (
	cd "$work"
	PRE_COMMIT_REMOTE_NAME=origin \
		PRE_COMMIT_LOCAL_BRANCH=refs/heads/env-leak \
		PRE_COMMIT_REMOTE_BRANCH=refs/heads/env-leak \
		PRE_COMMIT_SOURCE="$env_leak_sha" \
		PRE_COMMIT_TO_REF="$env_leak_sha" \
		PRE_COMMIT_FROM_REF="$main_sha" \
		PRE_COMMIT_ORIGIN="$main_sha" \
		"$work_hook" </dev/null >"$root/env-leak.log" 2>&1
); then
	fail "prek environment invocation should have been rejected"
fi
grep -q "RuleID:" "$root/env-leak.log" || fail "prek environment invocation did not report gitleaks finding"

# The wrapper installed in this repo captures all raw ref lines for the hook.
# Exercise that file path with two refs, where only the second leaks.
make_branch file-clean main
printf '# File clean\n\nFormatted.\n' >"$work/file-clean.md"
git -C "$work" add file-clean.md
git -C "$work" commit -q -m "clean file ref"
make_branch file-leak main
write_secret secret-file.txt
git -C "$work" add secret-file.txt
git -C "$work" commit -q -m "leaking file ref"
file_clean_sha="$(git -C "$work" rev-parse file-clean)"
file_leak_sha="$(git -C "$work" rev-parse file-leak)"
git -C "$work" checkout -q main
{
	printf 'refs/heads/file-clean %s refs/heads/file-clean %s\n' "$file_clean_sha" "0000000000000000000000000000000000000000"
	printf 'refs/heads/file-leak %s refs/heads/file-leak %s\n' "$file_leak_sha" "0000000000000000000000000000000000000000"
} >"$root/pre-push-input"
if (
	cd "$work"
	LEPTOSKIT_PRE_PUSH_INPUT="$root/pre-push-input" \
		PRE_COMMIT_REMOTE_NAME=origin \
		"$work_hook" </dev/null >"$root/captured-input.log" 2>&1
); then
	fail "captured multi-ref input should have been rejected"
fi
grep -q "RuleID:" "$root/captured-input.log" || fail "captured input did not report gitleaks finding"

# The installed prek shim captures all raw ref lines for the hook. Exercise
# that shim with a fresh disposable repo and confirm temp files are removed.
wrapper_work="$root/wrapper-work"
wrapper_origin="$root/wrapper-origin.git"
wrapper_tmp="$root/wrapper-tmp"
wrapper_shim="$(git -C "$repo_root" rev-parse --path-format=absolute --git-common-dir)/hooks/pre-push"
[ -f "$wrapper_shim" ] || fail "missing installed pre-push shim at $wrapper_shim"
[ -f "$repo_root/.pre-commit-config.yaml" ] || fail "missing .pre-commit-config.yaml for prek shim"
mkdir -p "$wrapper_tmp"
git init --bare -q "$wrapper_origin"
git init -q -b main "$wrapper_work"
git -C "$wrapper_work" remote add origin "$wrapper_origin"
cp -- "$wrapper_shim" "$wrapper_work/.git/hooks/pre-push"
chmod 0755 "$wrapper_work/.git/hooks/pre-push"
cp -- "$repo_root/.pre-commit-config.yaml" "$wrapper_work/.pre-commit-config.yaml"
cp -- "$repo_root/rustfmt.toml" "$repo_root/dprint.json" "$wrapper_work/"
printf '# Wrapper test repository\n\nDisposable.\n' >"$wrapper_work/README.md"
git -C "$wrapper_work" add README.md rustfmt.toml dprint.json
git -C "$wrapper_work" commit -q -m "base"
TMPDIR="$wrapper_tmp" git -C "$wrapper_work" push origin main >"$root/wrapper-root.log" 2>&1 ||
	{
		cat "$root/wrapper-root.log" >&2
		fail "wrapper root push failed"
	}
git -C "$wrapper_work" checkout -q -b wrapper-clean main
printf '# Wrapper clean\n\nFormatted.\n' >"$wrapper_work/wrapper-clean.md"
git -C "$wrapper_work" add wrapper-clean.md
git -C "$wrapper_work" commit -q -m "clean wrapper ref"
git -C "$wrapper_work" checkout -q -b wrapper-leak main
write_secret wrapper-secret.txt "$wrapper_work"
git -C "$wrapper_work" add wrapper-secret.txt
git -C "$wrapper_work" commit -q -m "leaking wrapper ref"
git -C "$wrapper_work" checkout -q main
if TMPDIR="$wrapper_tmp" git -C "$wrapper_work" push origin wrapper-clean wrapper-leak \
	>"$root/wrapper-multi-ref.log" 2>&1; then
	fail "prek shim multi-ref push should have been rejected"
fi
grep -q "RuleID:" "$root/wrapper-multi-ref.log" || fail "prek shim did not report gitleaks finding"
! ref_exists "$wrapper_origin" refs/heads/wrapper-clean || fail "rejected wrapper push created clean ref"
! ref_exists "$wrapper_origin" refs/heads/wrapper-leak || fail "rejected wrapper push created leak ref"
if find "$wrapper_tmp" -maxdepth 1 -name 'leptoskit-pre-push*' -print -quit | grep -q .; then
	fail "pre-push temp files were not cleaned up"
fi

# The installed prek shim must query the actual push URL for new refs. The
# same commit exists on the fetch remote and in a local tracking ref, but the
# empty push remote must still reject it and receive no ref; a clean push to
# that push remote succeeds.
split_fetch="$root/split-fetch.git"
split_push="$root/split-push.git"
split_work="$root/split-work"
split_tmp="$root/split-tmp"
mkdir -p "$split_tmp"
git init --bare -q "$split_fetch"
git init --bare -q "$split_push"
git init -q -b main "$split_work"
git -C "$split_work" remote add origin "$split_fetch"
git -C "$split_work" remote set-url --push origin "$split_push"
cp -- "$wrapper_shim" "$split_work/.git/hooks/pre-push"
chmod 0755 "$split_work/.git/hooks/pre-push"
cp -- "$repo_root/.pre-commit-config.yaml" "$split_work/.pre-commit-config.yaml"
cp -- "$repo_root/rustfmt.toml" "$repo_root/dprint.json" "$split_work/"
printf '# Split URL test repository\n\nDisposable.\n' >"$split_work/README.md"
git -C "$split_work" add README.md rustfmt.toml dprint.json
git -C "$split_work" commit -q -m "base"
git -C "$split_work" checkout -q -b split-secret main
write_secret split-secret.txt "$split_work"
git -C "$split_work" add split-secret.txt
git -C "$split_work" commit -q -m "fake credential already on fetch side"
split_secret_sha="$(git -C "$split_work" rev-parse split-secret)"
git --git-dir="$split_fetch" fetch -q "$split_work" refs/heads/split-secret:refs/heads/fetched
git -C "$split_work" fetch -q origin refs/heads/fetched:refs/remotes/origin/fetched
ref_exists "$split_fetch" refs/heads/fetched || fail "fetch remote is missing the marker commit"
[ "$(git -C "$split_work" rev-parse refs/remotes/origin/fetched)" = "$split_secret_sha" ] ||
	fail "fetch-side tracking ref was not created"
if TMPDIR="$split_tmp" git -C "$split_work" push origin split-secret \
	>"$root/split-secret.log" 2>&1; then
	fail "split fetch/push URL secret push should have been rejected"
fi
grep -q "RuleID:" "$root/split-secret.log" || fail "split URL push did not report gitleaks finding"
! ref_exists "$split_push" refs/heads/split-secret || fail "rejected split URL push created a ref on the push remote"
[ -z "$(git --git-dir="$split_push" for-each-ref --format='%(refname)')" ] ||
	fail "rejected split URL push wrote to the empty push remote"
git -C "$split_work" checkout -q main
git -C "$split_work" checkout -q -b split-clean main
printf '# Split clean\n\nFormatted.\n' >"$split_work/split-clean.md"
git -C "$split_work" add split-clean.md
git -C "$split_work" commit -q -m "clean split URL branch"
TMPDIR="$split_tmp" git -C "$split_work" push origin split-clean \
	>"$root/split-clean.log" 2>&1 ||
	{
		cat "$root/split-clean.log" >&2
		fail "clean split URL push failed"
	}
ref_exists "$split_push" refs/heads/split-clean || fail "clean split URL branch was not pushed"
if (
	cd "$split_work"
	TMPDIR="$split_tmp" ./.git/hooks/pre-push origin "$split_push" \
		</dev/null >"$root/split-empty.log" 2>&1
); then
	fail "shim with empty pre-push input should fail closed"
fi
grep -q "no pushed refs" "$root/split-empty.log" || fail "shim empty input did not explain failure"
if find "$split_tmp" -maxdepth 1 -name 'leptoskit-pre-push*' -print -quit | grep -q .; then
	fail "split URL pre-push temp files were not cleaned up"
fi

# A new branch push must scan only its new commit even when the push
# destination advertises more than 1024 mixed refs, including missing objects,
# trees, and duplicate OIDs. The installed shim must prioritize HEAD/main,
# fully drain ls-remote output, and filter advertised OIDs locally.
many_origin="$root/many-origin.git"
many_work="$root/many-work"
many_tmp="$root/many-tmp"
mkdir -p "$many_tmp"
git init --bare -q -b main "$many_origin"
git --git-dir="$many_origin" fetch -q "$work" refs/heads/file-clean
printf 'create refs/heads/main %s\n' "$file_clean_sha" |
	git --git-dir="$many_origin" update-ref --stdin
unseen_sha="$(git -C "$work" rev-parse untrusted-paths)"
git clone -q "$many_origin" "$many_work"
cp -- "$wrapper_shim" "$many_work/.git/hooks/pre-push"
chmod 0755 "$many_work/.git/hooks/pre-push"
cp -- "$repo_root/.pre-commit-config.yaml" "$many_work/.pre-commit-config.yaml"
cp -- "$repo_root/rustfmt.toml" "$repo_root/dprint.json" "$many_work/"
main_tree="$(git -C "$many_work" rev-parse main^{tree})"
! git -C "$many_work" cat-file -e "$unseen_sha" || fail "unseen fixture commit was already local"
git --git-dir="$many_origin" fetch -q "$work" refs/heads/untrusted-paths
{
	printf 'create refs/aaa-tree %s\n' "$main_tree"
	printf 'create refs/aaa-tree-duplicate %s\n' "$main_tree"
	printf 'create refs/heads/aaa-000-missing %s\n' "$unseen_sha"
	printf 'create refs/heads/aaa-001-missing %s\n' "$unseen_sha"
	for ((i = 1; i <= 1100; i++)); do
		printf 'create refs/heads/aaa-duplicate-%04d %s\n' "$i" "$main_sha"
	done
} | git --git-dir="$many_origin" update-ref --stdin
git -C "$many_work" checkout -q -b many-clean main
printf '# Many clean\n\nFormatted.\n' >"$many_work/many-clean.md"
git -C "$many_work" add many-clean.md
git -C "$many_work" commit -q -m "clean commit with many destination refs"
TMPDIR="$many_tmp" git -C "$many_work" push origin many-clean \
	>"$root/many-clean.log" 2>&1 ||
	{
		cat "$root/many-clean.log" >&2
		fail "clean many-ref push failed"
	}
grep -q "Currently running: gitleaks" "$root/many-clean.log" || fail "clean many-ref push did not run gitleaks"
grep -q "1 commits scanned." "$root/many-clean.log" || fail "clean many-ref push scanned more than the new commit"
grep -q "Currently running: dprint check" "$root/many-clean.log" || fail "clean many-ref push did not run dprint"
ref_exists "$many_origin" refs/heads/many-clean || fail "clean many-ref branch was not pushed"
git -C "$many_work" checkout -q main
git -C "$many_work" checkout -q -b many-leak main
write_secret many-secret.txt "$many_work"
git -C "$many_work" add many-secret.txt
git -C "$many_work" commit -q -m "leak commit with many destination refs"
if TMPDIR="$many_tmp" git -C "$many_work" push origin many-leak \
	>"$root/many-leak.log" 2>&1; then
	fail "new marker on many-ref push should have been rejected"
fi
grep -q "RuleID:" "$root/many-leak.log" || fail "many-ref leak push did not report gitleaks finding"
grep -q "1 commits scanned." "$root/many-leak.log" || fail "many-ref leak push did not scan one commit"
! ref_exists "$many_origin" refs/heads/many-leak || fail "rejected many-ref leak branch appeared on origin"
if find "$many_tmp" -maxdepth 1 -name 'leptoskit-pre-push*' -print -quit | grep -q .; then
	fail "many-ref pre-push temp files were not cleaned up"
fi

# A readability drop on a pushed branch that is not checked out blocks the push,
# and a deletion-only push skips the monostyle scan.
mono_origin="$root/mono-origin.git"
mono_work="$root/mono-work"
mono_tmp="$root/mono-tmp"
mono_log="$root/mono-stub.log"
mkdir -p "$mono_tmp"

git init --bare -q "$mono_origin"
git init -q -b main "$mono_work"
git -C "$mono_work" remote add origin "$mono_origin"
mkdir -p "$mono_work/setup/scripts"

cat >"$mono_work/setup/scripts/monostyle_check.sh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"${MONOSTYLE_STUB_LOG:?}"
if [ "${1:-}" != "compare" ] || [ "$#" -ne 3 ]; then
	echo "stub monostyle: unexpected arguments: $*" >&2
	exit 2
fi
head="$2"
base="$3"
if git cat-file -e "$head:readability-drop" 2>/dev/null; then
	echo "monostyle: base=90 head=85 delta=-5"
	echo "error: head $head readability dropped relative to base (base=90 head=85 delta=-5)" >&2
	exit 1
fi
echo "monostyle: base=90 head=90 delta=0"
STUB
chmod +x "$mono_work/setup/scripts/monostyle_check.sh"

cp -- "$repo_root/rustfmt.toml" "$repo_root/dprint.json" "$mono_work/"
printf '# Monostyle hook test repository\n\nDisposable and formatted.\n' >"$mono_work/README.md"
git -C "$mono_work" add .
git -C "$mono_work" commit -q -m "base"
git -C "$mono_work" push origin main >"$root/mono-root.log" 2>&1 ||
	{
		cat "$root/mono-root.log" >&2
		fail "monostyle test root push failed"
	}

cp -- "$hook_source" "$mono_work/.git/hooks/pre-push"
chmod +x "$mono_work/.git/hooks/pre-push"
mono_main_sha="$(git -C "$mono_work" rev-parse main)"
git -C "$mono_work" update-ref refs/remotes/origin/main "$mono_main_sha"

git -C "$mono_work" checkout -q -b mono-clean main
printf '# Monostyle clean branch\n\nFormatted.\n' >"$mono_work/clean.md"
git -C "$mono_work" add clean.md
git -C "$mono_work" commit -q -m "clean branch"
export MONOSTYLE_STUB_LOG="$mono_log"
TMPDIR="$mono_tmp" git -C "$mono_work" push origin mono-clean >"$root/mono-clean.log" 2>&1 ||
	{
		cat "$root/mono-clean.log" >&2
		fail "clean monostyle branch push failed"
	}
grep -q "Currently running: monostyle" "$root/mono-clean.log" || fail "clean push did not run monostyle"
[ -f "$mono_log" ] || fail "clean push did not invoke the monostyle stub"

git -C "$mono_work" checkout -q -b mono-drop main
printf 'drop\n' >"$mono_work/readability-drop"
git -C "$mono_work" add readability-drop
git -C "$mono_work" commit -q -m "lower readability"
mono_drop_sha="$(git -C "$mono_work" rev-parse mono-drop)"
git -C "$mono_work" checkout -q main
: >"$mono_log"

if TMPDIR="$mono_tmp" git -C "$mono_work" push origin mono-drop >"$root/mono-drop.log" 2>&1; then
	fail "mono-drop push should have been rejected"
fi
echo "rejected: mono-drop"
grep -q "readability dropped relative to base" "$root/mono-drop.log" || fail "mono-drop did not report the readability drop"
grep -q "compare $mono_drop_sha $mono_main_sha" "$mono_log" || fail "mono-drop compared against the wrong commit"
! ref_exists "$mono_origin" refs/heads/mono-drop || fail "rejected mono-drop branch appeared on origin"

: >"$mono_log"

if ! TMPDIR="$mono_tmp" git -C "$mono_work" push origin :mono-clean >"$root/mono-delete.log" 2>&1; then
	cat "$root/mono-delete.log" >&2
	fail "deletion-only push failed"
fi
[ ! -s "$mono_log" ] || fail "deletion-only push invoked monostyle"
! grep -q "Currently running:" "$root/mono-delete.log" || fail "deletion-only push ran a scan"
! ref_exists "$mono_origin" refs/heads/mono-clean || fail "deletion-only push did not remove the branch"
unset MONOSTYLE_STUB_LOG

# Malformed input is refused rather than silently passing the push.
printf 'refs/heads/main not-a-sha refs/heads/main 0000000000000000000000000000000000000000\n' >"$root/malformed-input"
if (
	cd "$work"
	LEPTOSKIT_PRE_PUSH_INPUT="$root/malformed-input" \
		"$work_hook" </dev/null >"$root/malformed-input.log" 2>&1
); then
	fail "malformed pre-push input should fail closed"
fi
grep -q "invalid object name" "$root/malformed-input.log" || fail "malformed input did not explain failure"

# No inputs is refused rather than silently passing the push.
if (
	cd "$work"
	"$work_hook" </dev/null >"$root/no-input.log" 2>&1
); then
	fail "hook without pushed refs should fail closed"
fi
grep -q "no pushed refs" "$root/no-input.log" || fail "hook without pushed refs did not explain failure"

echo "PASS: pre-push hook tests"
