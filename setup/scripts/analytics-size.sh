#!/usr/bin/env bash
# What the analytics browser client adds to a real leptoskit web app's first
# load (docs/agents/analytics-service.md §16): builds analytics_app's hydrate
# bundle as it is, then again with the client started, derived capture and
# identity, group, registration, alias and consent operations, runs both through wasm-bindgen, `wasm-opt -Oz` and brotli,
# and prints the difference against the 12 KiB budget.
#
#   setup/scripts/analytics-size.sh [--enforce | --compact | --self-test]
#
# With --enforce it fails over the core budget; --compact measures the
# optional positional codec too. --self-test checks nested JavaScript and
# the dirty-worktree guard, which every run checks first. It edits analytics_app and
# Cargo.lock for the second build and restores both from git, so it refuses
# to start when either has uncommitted changes. Run it in `devenv shell`,
# which has wasm-bindgen, wasm-opt and brotli.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"
# 12 KiB until the automatic views (§14) joined the core, measured at
# 13,584 bytes (docs/agents/analytics-service.md §21); the owner's rule is
# that a budget changes in the open, so this one did.
budget=$((14 * 1024))
app=examples/analytics/analytics_app

build() {
	cargo build "$@" --release --target wasm32-unknown-unknown -p analytics_app --lib --no-default-features --features hydrate
}

# What a browser downloads from wasm-bindgen's output directory $1 whose
# main module is $2, brotli-compressed file by file, as served:
# "<wasm> <main js> <other js> <total>". The other JavaScript is every .js
# file below the directory, at any depth, such as the snippets
# `#[wasm_bindgen(inline_js)]` writes to snippets/<crate>/inline0.js, which
# the main module imports. Only opt.wasm counts as the wasm: it replaces the
# unoptimised one.
served() {
	local dir="$1" main="$2" wasm js=0 other=0 file size
	wasm=$(brotli -c -q 11 "$dir/opt.wasm" | wc -c)
	while IFS= read -r -d '' file; do
		size=$(brotli -c -q 11 "$file" | wc -c)
		if [ "$file" = "$dir/$main" ]; then
			js=$((js + size))
		else
			other=$((other + size))
		fi
	done < <(find "$dir" -type f -name '*.js' -print0)
	echo "$((wasm)) $((js)) $((other)) $((wasm + js + other))"
}

# Whether any of the paths has changes in the working tree or in the index.
# Both: a staged edit that an unstaged one undoes leaves no difference from
# HEAD, but the exit trap's checkout restores from the index and would
# overwrite the working tree.
dirty() {
	! git diff --quiet -- "$@" || ! git diff --cached --quiet -- "$@"
}

# A JavaScript file nested below the output, as an inline_js snippet is,
# must count: without this, the client could move code into a snippet and
# seem to shrink.
self_test() {
	local dir
	dir="$(mktemp -d)"
	head -c 4096 /dev/urandom >"$dir/opt.wasm"
	echo 'import { f } from "./snippets/probe/inline0.js"; f();' >"$dir/app.js"
	read -r _ _ before total_before < <(served "$dir" app.js)
	mkdir -p "$dir/snippets/probe"
	head -c 2048 /dev/urandom | base64 >"$dir/snippets/probe/inline0.js"
	read -r _ _ after total_after < <(served "$dir" app.js)
	rm -rf "$dir"

	# The guard, in a throwaway repository that borrows this one's objects
	# (read-only, through alternates) and points HEAD at this commit, so no
	# commit or configuration is made: a staged edit that the working tree
	# undoes, which is no difference from HEAD, and an unstaged edit.
	local repo objects head staged unstaged
	repo="$(mktemp -d)"
	objects="$(cd "$(git rev-parse --git-common-dir)" && pwd)/objects"
	head="$(git rev-parse HEAD)"
	(
		cd "$repo"
		git init -q .
		echo "$objects" >.git/objects/info/alternates
		git update-ref HEAD "$head"
		git read-tree HEAD
		git show HEAD:Cargo.lock >Cargo.lock
		echo "# staged" >>Cargo.lock
		git add Cargo.lock
		git show HEAD:Cargo.lock >Cargo.lock
		git diff --quiet HEAD -- Cargo.lock
		dirty Cargo.lock
	) && staged=1 || staged=0
	(
		cd "$repo"
		git reset -q -- Cargo.lock
		echo "# unstaged" >>Cargo.lock
		dirty Cargo.lock
	) && unstaged=1 || unstaged=0
	rm -rf "$repo"
	if [ "$staged" -ne 1 ] || [ "$unstaged" -ne 1 ]; then
		echo "analytics-size: the guard misses a change (staged $staged, unstaged $unstaged)" >&2
		exit 1
	fi

	if [ "$before" -ne 0 ] || [ "$after" -le 0 ] || [ "$total_after" -ne $((total_before + after)) ]; then
		echo "analytics-size: a nested .js sidecar isn't counted ($before, $after, $total_before, $total_after)" >&2
		exit 1
	fi
}
self_test
if [ "${1:-}" = "--self-test" ]; then
	echo "analytics-size: nested .js sidecars are counted, and the guard sees staged and unstaged changes"
	exit 0
fi

# The second build edits these and the exit trap restores them from git, so
# uncommitted changes there would be lost: refuse before touching anything.
if dirty "$app" Cargo.lock; then
	echo "analytics-size: $app or Cargo.lock has uncommitted changes; commit or stash them first" >&2
	exit 1
fi

out="$(mktemp -d)"
trap 'git checkout -- "$app" Cargo.lock; rm -rf "$out"' EXIT

target="$(cargo metadata --format-version 1 --no-deps | jq -er '.target_directory')"

# Builds wasm-bindgen's output for the last analytics_app build in
# $out/$1, and prints what's served from it.
measure() {
	local name="$1"
	wasm-bindgen --target web --out-dir "$out/$name" "$target/wasm32-unknown-unknown/release/analytics_app.wasm"
	wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
		--enable-mutable-globals "$out/$name/analytics_app_bg.wasm" -o "$out/$name/opt.wasm"
	served "$out/$name" analytics_app.js
}

build --locked
read -r base_wasm base_js base_other base < <(measure base)

ANCHOR='analytics_service = { path = "../analytics_service" }' \
	ADD='leptoskit_analytics = { workspace = true, features = ["web", "derive"] }' \
	awk '
		!done && $0 == ENVIRON["ANCHOR"] {
			print
			print ENVIRON["ADD"]
			done = 1
			next
		}
		{ print }
		END { if (!done) exit 1 }
	' "$app/Cargo.toml" >"$app/Cargo.toml.tmp"
mv "$app/Cargo.toml.tmp" "$app/Cargo.toml"

analytics_calls=$'\t{\n\t\tuse leptoskit_analytics::client::web;\n\t\tuse leptoskit_analytics::props;\n\t\tweb::init(web::Options::default());\n\t\tweb::capture_pageview(props! {});\n\t\t#[derive(leptoskit_analytics::Event)]\n\t\tstruct SignedUp { plan: String, seats: u32 }\n\t\tweb::capture_event(SignedUp { plan: "pro".into(), seats: 3 });\n\t\tweb::identify("user-1", props! { "email" => "ada@example.com" });\n\t\tweb::group("company", "acme", props! {});\n\t\tweb::register(props! { "flavour" => "beta" });\n\t\tweb::alias("ada");\n\t\tweb::set(props! { "plan" => "pro" }, props! {});\n\t\tweb::opt_out();\n\t\tweb::opt_in();\n\t\tweb::reset();\n\t}\n'
ANCHOR=$'\tleptos::mount::hydrate_body(app::App);' \
	CALLS="$analytics_calls" \
	awk '
		!done && index($0, ENVIRON["ANCHOR"]) > 0 {
			idx = index($0, ENVIRON["ANCHOR"])
			printf "%s%s%s\n", substr($0, 1, idx - 1), ENVIRON["CALLS"], substr($0, idx)
			done = 1
			next
		}
		{ print }
		END { if (!done) exit 1 }
	' "$app/src/lib.rs" >"$app/src/lib.rs.tmp"
mv "$app/src/lib.rs.tmp" "$app/src/lib.rs"

if [ "${1:-}" = "--compact" ]; then
	OLD='features = ["web", "derive"]' \
		NEW='features = ["web", "derive", "typed"]' \
		awk '
			BEGIN { old = ENVIRON["OLD"]; new = ENVIRON["NEW"]; nlen = length(old) }
			{
				out = ""
				rest = $0
				while ((idx = index(rest, old)) > 0) {
					found = 1
					out = out substr(rest, 1, idx - 1) new
					rest = substr(rest, idx + nlen)
				}
				print out rest
			}
			END { if (!found) exit 1 }
		' "$app/Cargo.toml" >"$app/Cargo.toml.tmp"
	mv "$app/Cargo.toml.tmp" "$app/Cargo.toml"
fi
build
read -r with_wasm with_js with_other with < <(measure with)

added=$((with - base))
echo "analytics_app without the client: wasm $base_wasm + main js $base_js + other js $base_other = $base (brotli, per file)"
echo "analytics_app with the client:    wasm $with_wasm + main js $with_js + other js $with_other = $with"
if [ "${1:-}" = "--compact" ]; then
	echo "the client with the optional compact codec adds $added bytes (informational; the core budget is $budget)"
else
	echo "the client adds $added bytes; the budget is $budget"
fi
if [ "${1:-}" = "--enforce" ] && [ "$added" -gt "$budget" ]; then
	echo "over the budget by $((added - budget)) bytes" >&2
	exit 1
fi
