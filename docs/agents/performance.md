# Performance benchmarks and PR regression tracking

How `.github/workflows/performance.yml` tracks latency, throughput, and bandwidth budgets on pull requests, how to read the sticky PR report, and how to reproduce any suite locally.

## How pull request tracking works

Every pull request that touches performance-sensitive crates runs `.github/workflows/performance.yml`. Every suite measures **base and head side by side on the same runner in alternating rounds**, eliminating machine drift and day-to-day noise.

Suites are split into two speed lanes so PR feedback arrives within minutes:

### Fast lane (~1–3 min after push)

Posts the sticky **`Leptoskit Performance Report`** comment immediately (with `⏳ Running…` rows for any slower suites still in flight):

| Suite                                   | Binary / harness                                                                                  | What it locks in                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| --------------------------------------- | ------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Verification** (`verify`)             | `leptoskit_axum --example verify_bench` via `benchmarks/scripts/verify_bench.ts`                  | Workspace static audit latency & files/sec throughput, `syn` parity gate, O(log N) `MerkleLog` append/inclusion/consistency proofs, Ed25519 `SignedCheckpoint` verify, canonical manifest SHA-256, RFC 9421 HTTP receipt sign/verify, Axum well-known & signed-receipt middleware latency, and wire header + `/.well-known/leptoskit/` bundle byte budgets.                                                                                                                                           |
| **RPC & Wire** (`rpc`)                  | `leptoskit_rpc --example rpc_wire_bench` via `benchmarks/scripts/rpc_bench.ts`                    | LKW v1 wire payload, patch/delta, and compression byte budgets, plus outbox/retry/replay resilience gates.                                                                                                                                                                                                                                                                                                                                                                                            |
| **Reactive & Query** (`reactive-query`) | `leptoskit_query --example reactive_query_bench` via `benchmarks/scripts/reactive_query_bench.ts` | Signal fan-out, glitch-free diamond memo propagation, stable effect edge reuse, O(1) query cache lookup & scope invalidation, and LKW v1 + LZ4 persisted cache roundtrip latency & compressed byte budget (~18× smaller than JSON).                                                                                                                                                                                                                                                                   |
| **CMS** (`cms`)                         | `leptoskit_cms --example cms_bench` via `benchmarks/scripts/cms_bench.ts`                         | Sub-microsecond L0 slot lookup latency & throughput, instant (< 5 ms) SWR Time-To-First-Visible under a simulated 2,000 ms terrible network, L1 LKW v1 + LZ4 cold-start hydration & compressed byte budget, 50-slot + Canvist `RichTextView` page assembly, 64-way singleflight coalescing, Canvist CRDT 3-peer merge + `DecodeLimits`, TF-IDF search over 200 entries, atomic 20-entry Content Release publish/rollback, Canvist `1200×630` OpenGraph PNG/SVG rendering, and hard correctness gates. |

### Rendering & device lane (updates the same sticky comment when finished)

| Suite                      | Harness                                                 | What it locks in                                                                                       |
| -------------------------- | ------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| **Linux Native** (`linux`) | `benchmarks/scripts/native_bench.ts`                    | Native, Wasm interpreter (`wasmi`), Yoga layout, reactive, and 10,000-item feed layers.                |
| **Web Chromium** (`web`)   | `benchmarks/scripts/screen_web.ts`                      | Release browser bundle transfer size, cards, ticker frame, and feed scroll/fling in headless Chromium. |
| **Android** (`android`)    | `benchmarks/scripts/native_bench.ts --platform android` | x86_64 emulator native, Wasm, and screen layers.                                                       |
| **iOS (optional)** (`ios`) | `benchmarks/scripts/native_bench.ts --platform ios`     | iOS simulator native, Wasm, and screen layers (`continue-on-error`).                                   |

### Why CI stays fast

1. **Zero-checkout PR path classification:** `changes` reads the PR file list directly via `gh api` (~3–5 s) instead of cloning git history.
2. **Shallow base worktrees:** jobs fetch only `--depth=1` for head and base instead of `fetch-depth: 0`.
3. **Single-compile shared target dir (`--shared-target-dir`):** fast suites compile base first into `target/perf-<suite>`, stage the binary to a temp directory, and then compile head in the **same** Cargo target directory so crates.io dependencies compile once instead of twice.
4. **Warm `main` caches:** pushes to `main` touching fast-suite crates warm `Swatinem/rust-cache` caches so PR runs hit warm dependencies immediately.
5. **Minimal pinned toolchain:** fast suites install only the pinned `rustc`/`cargo` channel via `dtolnay/rust-toolchain` without `rust-analyzer`, `rust-src`, or Wasm targets.
6. **Progressive sticky reporting:** `report-fast` posts immediately without checking out the repo; `report` updates the exact same sticky comment (`header: rendering-performance`) once rendering/device suites finish.

## Regression policy (advisory vs blocking)

Thresholds live in [`benchmarks/policy.json`](../../benchmarks/policy.json). A metric regresses only when **both** the relative percent **and** the absolute floor are crossed, and when both the median and the fastest sample move past the threshold.

- **Performance regressions (`status=2`) are advisory by default:** PRs can still be merged, while CI surfaces an unmistakable red `> [!CAUTION]` banner at the top of the sticky PR comment, auto-expands regressed `<details open>` tables, lists `📦 Bandwidth & Payload Changes`, and emits GitHub Actions `::warning::` annotations. Set repository variable `LEPTOSKIT_FAIL_ON_BENCH_REGRESSIONS=true` to make performance regressions hard-fail CI.
- **Correctness gates (`status=3`, `class: "gate"`) fail the job:** non-zero blank scroll frames, static audit parity mismatches, crypto/receipt verification failures, reactive glitches, or RPC outbox/resilience failures block CI unless `LEPTOSKIT_ALLOW_BENCH_REGRESSIONS=true` is set.

## Rules for coding agents

Before merging any pull request that triggers the `performance` workflow:

1. **Inspect the sticky `Leptoskit Performance Report` PR comment** (or parse its trailing `<!-- leptoskit-perf-summary {...} -->` JSON line via `gh pr view <num> --comments`).
2. **Never ignore a `🔴 REGRESSION` or `🟡 Warning` silently.** Even though performance regressions do not block merge, investigate every flagged latency, throughput, memory, or `📦` byte-budget increase:
   - Fix unintended regressions before merging, **or**
   - Explicitly explain and justify an intentional tradeoff in the PR description/comment.
3. **Always fix `🚨 GATE FAILED` errors** before merging.
4. **Reproduce locally against `origin/main`** when optimizing hot paths or investigating a flagged metric.

## Running fast benchmarks locally

Single-run check (fastest smoke test, <1 s after build):

```bash
cargo run --quiet --release -p leptoskit_axum --example verify_bench -- --audit-root .
cargo run --quiet --release -p leptoskit_query --example reactive_query_bench
cargo run --quiet --release -p leptoskit_rpc --example rpc_wire_bench --features live,sqlite
cargo run --quiet --release -p leptoskit_cms --example cms_bench
```

Side-by-side base-vs-head comparison (matching CI, reusing one Cargo target directory):

```bash
git worktree add --detach .perf-base origin/main
mkdir -p target/perf

# Verification suite
deno run -A benchmarks/scripts/verify_bench.ts \
  --out target/perf/head.json --subject head \
  --base-repo .perf-base --base-out target/perf/base.json \
  --shared-target-dir target/perf-verify --runs 3
bash benchmarks/scripts/perf_section.sh "Verification" "verify"
cat target/perf/section.md

# Reactive & Query suite
deno run -A benchmarks/scripts/reactive_query_bench.ts \
  --out target/perf/head.json --subject head \
  --base-repo .perf-base --base-out target/perf/base.json \
  --shared-target-dir target/perf-rq --runs 3
bash benchmarks/scripts/perf_section.sh "Reactive & Query" "reactive-query"
cat target/perf/section.md

# RPC & Wire suite
deno run -A benchmarks/scripts/rpc_bench.ts \
  --out target/perf/head.json --subject head \
  --base-repo .perf-base --base-out target/perf/base.json \
  --shared-target-dir target/perf-rpc --runs 3
bash benchmarks/scripts/perf_section.sh "RPC & Wire" "rpc"
cat target/perf/section.md

# CMS suite
deno run -A benchmarks/scripts/cms_bench.ts \
  --out target/perf/head.json --subject head \
  --base-repo .perf-base --base-out target/perf/base.json \
  --shared-target-dir target/perf-cms --runs 3
bash benchmarks/scripts/perf_section.sh "CMS" "cms"
cat target/perf/section.md

git worktree remove --force .perf-base
```

Run the benchmark harness unit tests:

```bash
deno test -A benchmarks/tests/
```
