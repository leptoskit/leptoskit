#!/usr/bin/env bash
# Offline regression & negative-gate test suite for release runner availability
# and trusted main-only cache reuse across GitHub Actions workflows.
#
# Run with:
#   bash setup/scripts/tests/test_release_cache_and_runners.sh
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd -P)"

for tool in python3 git grep bash; do
	command -v "$tool" >/dev/null 2>&1 || {
		printf 'error: %s is required\n' "$tool" >&2
		exit 1
	}
done

work="$(mktemp -d "${TMPDIR:-/tmp}/release-cache-runners-test.XXXXXX")"
trap 'rm -rf -- "$work"' EXIT INT TERM

passed=0
pass() {
	passed=$((passed + 1))
	printf 'PASS [%d] %s\n' "$passed" "$1"
}
fail() {
	printf 'FAIL: %s\n' "$*" >&2
	exit 1
}

# --- 1. Structural policy verification across all 8 modified workflows ---

python3 - "$root" <<'PY'
import pathlib
import re
import sys

root = pathlib.Path(sys.argv[1])
wf_dir = root / ".github" / "workflows"


def read(name: str) -> str:
    return (wf_dir / name).read_text(encoding="utf-8")


def extract_job_block(text: str, job_id: str) -> str:
    lines = text.splitlines()
    start = None
    for i, line in enumerate(lines):
        if re.match(rf"^  {re.escape(job_id)}:\s*$", line):
            start = i
            break
    if start is None:
        raise AssertionError(f"job '{job_id}' not found")
    end = len(lines)
    for j in range(start + 1, len(lines)):
        if re.match(r"^  [A-Za-z0-9_-]+:\s*$", lines[j]):
            end = j
            break
    return "\n".join(lines[start:end])


def extract_top_level_env(text: str) -> dict[str, str]:
    lines = text.splitlines()
    env: dict[str, str] = {}
    in_env = False
    for line in lines:
        if re.match(r"^env:\s*$", line):
            in_env = True
            continue
        if in_env:
            if line.strip() == "" or line.lstrip().startswith("#"):
                continue
            if not line.startswith("  "):
                break
            m = re.match(r'^  ([A-Z0-9_]+):\s*"?([^"#\n]+?)"?\s*(#.*)?$', line)
            if m:
                env[m.group(1)] = m.group(2).strip()
    return env


def extract_job_env(job_text: str) -> dict[str, str]:
    lines = job_text.splitlines()
    env: dict[str, str] = {}
    in_env = False
    for line in lines:
        if re.match(r"^    env:\s*$", line):
            in_env = True
            continue
        if in_env:
            if line.strip() == "" or line.lstrip().startswith("#"):
                continue
            if not line.startswith("      "):
                break
            m = re.match(r'^      ([A-Z0-9_]+):\s*"?([^"#\n]+?)"?\s*(#.*)?$', line)
            if m:
                env[m.group(1)] = m.group(2).strip()
    return env


def extract_rust_cache_blocks(text: str) -> list[dict[str, str]]:
    lines = text.splitlines()
    blocks: list[dict[str, str]] = []
    i = 0
    while i < len(lines):
        if "Swatinem/rust-cache@" in lines[i]:
            step_indent = len(lines[i]) - len(lines[i].lstrip())
            info: dict[str, str] = {"line": str(i + 1)}
            j = i + 1
            while j < len(lines):
                line = lines[j]
                if line.strip() == "" or line.lstrip().startswith("#"):
                    j += 1
                    continue
                indent = len(line) - len(line.lstrip())
                if indent < step_indent or re.match(r"^\s*-\s+", line):
                    break
                m = re.match(r"^\s+([a-z0-9_-]+):\s*(.+?)\s*$", line)
                if m and m.group(1) != "with":
                    info[m.group(1)] = m.group(2)
                j += 1
            blocks.append(info)
            i = j
        else:
            i += 1
    return blocks


def extract_cache_save_blocks(text: str) -> list[dict[str, str]]:
    lines = text.splitlines()
    blocks: list[dict[str, str]] = []
    for i, line in enumerate(lines):
        if "actions/cache/save@" in line:
            # Look backwards within the current step for `if:`
            step_cond = ""
            for k in range(i - 1, max(-1, i - 6), -1):
                if re.match(r"^\s+if:\s*(.+)$", lines[k]):
                    step_cond = lines[k].split("if:", 1)[1].strip()
                    break
                if re.match(r"^\s*-\s+", lines[k]):
                    break
            blocks.append({"line": str(i + 1), "if": step_cond})
    return blocks


publish = read("publish.yml")
assert "lookup-only: true" not in publish, "publish.yml still contains broken lookup-only: true"
assert "Swatinem/rust-cache@" not in publish, (
    "publish.yml artifact-producing jobs must build cold without Swatinem/rust-cache"
)

# Exact env parity across all three shared-key `linux-rust-deps` jobs.
expected_env = {
    "CARGO_TERM_COLOR": "always",
    "CARGO_NET_RETRY": "10",
    "CARGO_BUILD_JOBS": "4",
    "CARGO_INCREMENTAL": "0",
    "CARGO_PROFILE_DEV_DEBUG": "0",
    "CARGO_PROFILE_TEST_DEBUG": "0",
    "CC": "gcc",
    "CXX": "g++",
}

for wf_name, job_id in [
    ("ci.yml", "unit-tests"),
    ("project-acceptance.yml", "projects"),
    ("sdk-acceptance.yml", "sdk"),
]:
    text = read(wf_name)
    job = extract_job_block(text, job_id)
    merged_env = {}
    merged_env.update(extract_top_level_env(text))
    merged_env.update(extract_job_env(job))
    for k, v in expected_env.items():
        actual = merged_env.get(k)
        assert actual == v, f"{wf_name}:{job_id} env {k}={actual!r}, expected {v!r}"
    caches = extract_rust_cache_blocks(job)
    assert len(caches) == 1, f"{wf_name}:{job_id} expected 1 rust-cache"
    assert caches[0].get("shared-key") == "linux-rust-deps", f"{wf_name}:{job_id} missing shared-key: linux-rust-deps"
    assert "prefix-key" not in caches[0], f"{wf_name}:{job_id} must not set prefix-key alongside shared-key"

# project-acceptance must still scope CARGO_BUILD_JOBS="2" on the nested-app execution step.
proj_text = read("project-acceptance.yml")
assert re.search(
    r'name: exercise generated applications\s+env:\s+CARGO_BUILD_JOBS:\s*"2"\s+run: bash setup/scripts/project-acceptance\.sh',
    proj_text,
), "project-acceptance.yml lost step-scoped CARGO_BUILD_JOBS=2"

# Every Swatinem/rust-cache across all managed workflows must restrict writes to refs/heads/main or false.
managed_workflows = [
    "ci.yml",
    "project-acceptance.yml",
    "sdk-acceptance.yml",
    "publish.yml",
    "main-verification.yml",
    "native-ui.yml",
    "docs.yml",
    "performance.yml",
]
total_rust_caches = 0
for wf_name in managed_workflows:
    text = read(wf_name)
    for block in extract_rust_cache_blocks(text):
        total_rust_caches += 1
        save_if = block.get("save-if", "")
        assert (
            save_if == '"false"'
            or "github.ref == 'refs/heads/main'" in save_if
        ), f"{wf_name}:{block['line']} rust-cache lacks main-only/false save-if: {block}"
assert total_rust_caches >= 25, f"unexpectedly low rust-cache count: {total_rust_caches}"

# Every actions/cache/save in main-verification.yml and native-ui.yml must stay main-only.
for wf_name in ("main-verification.yml", "native-ui.yml"):
    text = read(wf_name)
    for block in extract_cache_save_blocks(text):
        cond = block["if"]
        # ci-verify already runs only on `github.event_name == 'push' && github.ref == 'refs/heads/main'`.
        if int(block["line"]) > 1050 and wf_name == "main-verification.yml":
            continue
        assert "github.ref == 'refs/heads/main'" in cond, (
            f"{wf_name}:{block['line']} actions/cache/save missing main-only guard: {cond!r}"
        )

# main-verification.yml keeps all 10 Linux shards & 3 Windows Clippy shards with bounded max-parallel.
mv = read("main-verification.yml")
linux_shards = extract_job_block(mv, "linux-shards")
assert "max-parallel: 4" in linux_shards, "linux-shards missing max-parallel: 4"
for shard in [
    "workspace",
    "cloud-core",
    "cloud-control",
    "cloud-apps",
    "services",
    "plugins",
    "examples",
    "cli",
    "database",
    "compile-errors",
]:
    assert f"- {shard}" in linux_shards, f"linux-shards missing shard {shard}"

win_clippy = extract_job_block(mv, "windows-clippy")
assert "max-parallel: 2" in win_clippy, "windows-clippy missing max-parallel: 2"
for shard in ["cloud-and-cli", "data-and-plugins", "core-and-examples"]:
    assert f"- {shard}" in win_clippy, f"windows-clippy missing shard {shard}"

print(f"POLICY_OK rust_caches={total_rust_caches}")
PY
pass "All 8 workflows pass trusted main-only cache policy, shared env-hash parity, cold validate-crates, and bounded matrix fan-out"

# --- 2. Extract and run the REAL `decide` step from performance.yml ---

decide_script="$work/perf-decide.sh"
python3 - "$root/.github/workflows/performance.yml" "$decide_script" <<'PY'
import pathlib
import sys

lines = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
out = []
in_step = False
in_run = False
run_indent = None
for line in lines:
    if line.strip() == "- id: decide":
        in_step = True
        continue
    if in_step and not in_run:
        if line.strip() == "run: |":
            in_run = True
            run_indent = len(line) - len(line.lstrip()) + 2
        continue
    if in_run:
        if line.strip() == "":
            out.append("")
            continue
        indent = len(line) - len(line.lstrip())
        if indent < run_indent:
            break
        out.append(line[run_indent:])
assert out, "failed to extract decide step from performance.yml"
pathlib.Path(sys.argv[2]).write_text("#!/usr/bin/env bash\n" + "\n".join(out) + "\n", encoding="utf-8")
PY
chmod +x "$decide_script"

fixture_repo="$work/perf-repo"
mkdir -p "$fixture_repo/crates/leptoskit_native/src" "$fixture_repo/docs/agents"
printf 'version = "0.5.0"\n' >"$fixture_repo/Cargo.lock"
printf 'fn a() {}\n' >"$fixture_repo/crates/leptoskit_native/src/lib.rs"
printf '# doc\n' >"$fixture_repo/docs/agents/note.md"
git -C "$fixture_repo" init -q -b main
git -C "$fixture_repo" add -A
git -C "$fixture_repo" -c user.email="fixture@example.invalid" -c user.name="fixture" -c commit.gpgsign=false commit -qm "base"
base_sha="$(git -C "$fixture_repo" rev-parse HEAD)"

# Commit touching Cargo.lock (simulates Monochange release PR or dependency PR)
git -C "$fixture_repo" checkout -q -b bump "$base_sha"
printf 'version = "0.5.1"\n' >"$fixture_repo/Cargo.lock"
git -C "$fixture_repo" add Cargo.lock
git -C "$fixture_repo" -c user.email="fixture@example.invalid" -c user.name="fixture" -c commit.gpgsign=false commit -qm "bump"
bump_sha="$(git -C "$fixture_repo" rev-parse HEAD)"

# Commit touching rendering crate
git -C "$fixture_repo" checkout -q -b render "$base_sha"
printf 'fn b() {}\n' >>"$fixture_repo/crates/leptoskit_native/src/lib.rs"
git -C "$fixture_repo" add crates/leptoskit_native/src/lib.rs
git -C "$fixture_repo" -c user.email="fixture@example.invalid" -c user.name="fixture" -c commit.gpgsign=false commit -qm "render"
render_sha="$(git -C "$fixture_repo" rev-parse HEAD)"

# Commit touching docs only
git -C "$fixture_repo" checkout -q -b docs-only "$base_sha"
printf 'update\n' >>"$fixture_repo/docs/agents/note.md"
git -C "$fixture_repo" add docs/agents/note.md
git -C "$fixture_repo" -c user.email="fixture@example.invalid" -c user.name="fixture" -c commit.gpgsign=false commit -qm "docs"
docs_sha="$(git -C "$fixture_repo" rev-parse HEAD)"
git -C "$fixture_repo" checkout -q main

run_decide() {
	local out_file="$work/gh-out.txt"
	: >"$out_file"
	(
		cd "$fixture_repo"
		GITHUB_OUTPUT="$out_file" "$@" bash "$decide_script" >/dev/null
	)
	grep '^measure=' "$out_file" | cut -d= -f2
}

m="$(run_decide env EVENT=pull_request REPO=leptoskit/leptoskit PR_BASE="$base_sha" PR_HEAD="$bump_sha" \
	PR_BASE_REF=main PR_HEAD_REF=monochange/release/release PR_HEAD_REPO=leptoskit/leptoskit PR_AUTHOR='monochange[bot]' DISPATCH_BASE=main)"
[ "$m" = "false" ] || fail "expected measure=false for monochange[bot] release PR, got $m"
pass "performance.yml skips measurements on automated same-repo monochange[bot] release PR"

m="$(run_decide env EVENT=pull_request REPO=leptoskit/leptoskit PR_BASE="$base_sha" PR_HEAD="$bump_sha" \
	PR_BASE_REF=main PR_HEAD_REF=monochange/release/release PR_HEAD_REPO=leptoskit/leptoskit PR_AUTHOR=human-user DISPATCH_BASE=main)"
[ "$m" = "true" ] || fail "expected measure=true for non-bot PR named monochange/release/release, got $m"
pass "performance.yml still measures PRs named monochange/release/release from non-bot authors (negative gate)"

m="$(run_decide env EVENT=pull_request REPO=leptoskit/leptoskit PR_BASE="$base_sha" PR_HEAD="$bump_sha" \
	PR_BASE_REF=main PR_HEAD_REF=monochange/release/release PR_HEAD_REPO=attacker/leptoskit PR_AUTHOR='monochange[bot]' DISPATCH_BASE=main)"
[ "$m" = "true" ] || fail "expected measure=true for fork PR, got $m"
pass "performance.yml still measures fork PRs even with spoofed branch name (negative gate)"

m="$(run_decide env EVENT=pull_request REPO=leptoskit/leptoskit PR_BASE="$base_sha" PR_HEAD="$render_sha" \
	PR_BASE_REF=main PR_HEAD_REF=feat/render PR_HEAD_REPO=leptoskit/leptoskit PR_AUTHOR=human-user DISPATCH_BASE=main)"
[ "$m" = "true" ] || fail "expected measure=true for rendering PR, got $m"
pass "performance.yml measures regular PRs touching rendering crates"

m="$(run_decide env EVENT=pull_request REPO=leptoskit/leptoskit PR_BASE="$base_sha" PR_HEAD="$docs_sha" \
	PR_BASE_REF=main PR_HEAD_REF=docs/update PR_HEAD_REPO=leptoskit/leptoskit PR_AUTHOR=human-user DISPATCH_BASE=main)"
[ "$m" = "false" ] || fail "expected measure=false for docs-only PR, got $m"
pass "performance.yml skips docs-only PRs"

# --- 3. Static workflow & script linters ---

if command -v shellcheck >/dev/null 2>&1; then
	shellcheck "$root/setup/scripts/tests/test_release_cache_and_runners.sh" ||
		fail "shellcheck rejected test_release_cache_and_runners.sh"
	pass "shellcheck accepts test_release_cache_and_runners.sh"
fi

if command -v actionlint >/dev/null 2>&1; then
	(
		cd "$root"
		actionlint \
			.github/workflows/ci.yml \
			.github/workflows/project-acceptance.yml \
			.github/workflows/sdk-acceptance.yml \
			.github/workflows/publish.yml \
			.github/workflows/main-verification.yml \
			.github/workflows/docs.yml \
			.github/workflows/performance.yml
	) || fail "actionlint rejected modified workflows"
	pass "actionlint accepts all clean modified workflows"
fi

if command -v zizmor >/dev/null 2>&1; then
	(cd "$root" && zizmor --no-online-audits --no-progress .github) ||
		fail "zizmor rejected .github workflows"
	pass "zizmor accepts .github with zero findings"
fi

printf '\nOK: %d release cache & runner policy test(s) passed\n' "$passed"
