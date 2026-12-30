# Reviewing changes to `lk`

A renamed command can break a script even if every Rust API stays compatible. The [CLI compatibility check](../../.github/workflows/cli-compatibility.yml) builds `lk` and compares the live command tree with the snapshot committed on the PR's actual base branch, including a stacked PR's parent.

## Capture the baseline

Run these commands at the repository root after changing the CLI, or on the first branch that includes the snapshot emitter and MonoChange registration.

```bash
CARGO_BUILD_JOBS=4 devenv shell -- monochange snapshot --package leptoskit_cli --save
devenv shell -- monochange snapshot --list
git add .monochange/cli-snapshots/lk.json
git diff --cached -- .monochange/cli-snapshots/lk.json
```

Review the JSON and commit it with the CLI changes. Include a changeset and migration instructions for breaking changes. The first PR needs a fresh committed capture even when its base has none. In that case CI explicitly reports `missing_baseline` and cannot claim compatibility. Later PRs fail if the committed capture is missing or differs from the live tree, ignoring only the lockstep release number in `tool.version`. A stale schema, missing classifier output, skipped comparison or failed emitter also fails the check.

## Read the report

MonoChange 0.27.1 reads the baseline from disk even with `--base`. CI restores the base revision's file for classification and compares the fresh capture with the PR's file separately. MonoChange skips packages without changed files, so CI places its temporary capture inside the CLI crate and uses `--head HEAD` to include working tree changes. This also checks changes in dependencies. Updating the PR snapshot cannot erase a removal.

Use the package's `cli.recommendation` and `monochange/cli-surface` findings. The overall package recommendation includes Rust APIs and release history. A break requires review even if the capture is current. The check enforces coverage and freshness, and allows an intentional, reviewed break. Download `classification.json` for all native findings and `lk.json` for the CLI subset. The comment's fenced JSON includes the compared commits, check conclusion, status, severity and up to 20 findings, breaking changes first.

The affected-changeset comment covers release policy. MonoChange's `change-classification` action runs the configured snapshot command in the job that posts its comment. To support forks, only the read-only PR workflow runs the emitter. A [separate reporter](../../.github/workflows/cli-compatibility-comment.yml) on the default branch reads the completed attempt's JSON, verifies the open PR and commits through GitHub, and updates only its own marked bot comment. It never checks out PR code. A failed run replaces previous results and older runs cannot overwrite newer revisions. Comments start after the reporter lands on the default branch. Until then, use the check and artifacts.

## Exercise the comparison locally

This disposable fixture uses MonoChange's own command tree and removes `init`. Run inside `devenv shell` with MonoChange 0.27.1, Git and jq. It leaves the repository's snapshot untouched.

```bash
(
  set -euo pipefail
  tmp=$(mktemp -d)
  monochange snapshot > "$tmp/candidate.json"
  cd "$tmp"
  git init -q -b main
  mkdir -p cli/src
  printf '[package]\nname = "demo"\nversion = "1.0.0"\n' > cli/Cargo.toml
  echo 'fn main() {}' > cli/src/main.rs
  cat > monochange.toml <<'TOML'
[package.demo]
path = "cli"
type = "cargo"
cli = { name = "demo", snapshot = "cat candidate.json" }
TOML
  monochange snapshot --package demo --save
  git add .
  git commit -S -qm 'test: capture CLI fixture'
  cp candidate.json cli/live.json
  classify() {
    monochange change classify --package demo --base main --head HEAD --include-unchanged --format json |
      jq '.packages[] | {cli, findings: [.findings[] | select(.surface == "cli") | {change, impact, bump, summary}]}'
  }
  classify
  jq 'del(.commands[] | select(.path == ["init"]))' cli/live.json > candidate.json
  classify
)
```

Expect `diffed` with `none` and zero findings first, then `command-removed` with `breaking` impact and a `major` bump.
