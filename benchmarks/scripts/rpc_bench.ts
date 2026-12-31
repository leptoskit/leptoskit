// The RPC & Wire benchmark harness: builds `leptoskit_rpc`'s `rpc_wire_bench`
// example binary, runs it for N samples (or side by side against a base
// checkout in alternating rounds), and writes BenchmarkRun schema v1 JSON.
//
// Usage (one build):
//   deno run -A benchmarks/scripts/rpc_bench.ts --out head.json \
//     [--subject head] [--runs 3] [--shared-target-dir <dir>]
//
// Comparing two checkouts in alternating rounds on one runner:
//   deno run -A benchmarks/scripts/rpc_bench.ts --out head.json --subject head \
//     --base-repo <base checkout> --base-out base.json \
//     [--shared-target-dir <dir>] [--runs 3]
//
// If the base checkout predates `crates/leptoskit_rpc/examples/rpc_wire_bench.rs`,
// the harness logs a note and skips writing `--base-out` so `perf_section.sh`
// falls back to `--single` mode and still enforces every `gate` metric == 0.

import {
	buildExampleBenchmarkRun,
	type BuildExampleBenchmarkRunOptions,
	type ExampleBenchMetricSample,
	type ExampleBenchSample,
	parseExampleBenchOutput,
	runCargoExampleBenchmark,
} from "./cargo_example_bench.ts";

export type RpcBenchMetricSample = ExampleBenchMetricSample;
export type RpcBenchSample = ExampleBenchSample;
export type BuildBenchmarkRunOptions = BuildExampleBenchmarkRunOptions;

/** Parses one `rpc_wire_bench` invocation's JSON stdout. */
export function parseRpcBenchOutput(stdout: string): RpcBenchSample {
	return parseExampleBenchOutput(stdout, "rpc_wire_bench");
}

/** Aggregates one or more `rpc_wire_bench` samples into BenchmarkRun v1. */
export const buildBenchmarkRun = buildExampleBenchmarkRun;

async function main(): Promise<void> {
	await runCargoExampleBenchmark({
		packageName: "leptoskit_rpc",
		exampleName: "rpc_wire_bench",
		features: "live,sqlite",
		exampleRelPath: "crates/leptoskit_rpc/examples/rpc_wire_bench.rs",
		defaultRuns: 3,
	});
}

if (import.meta.main) await main();
