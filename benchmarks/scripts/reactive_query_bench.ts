// Reactive & Query benchmark harness: builds `leptoskit_query`'s
// `reactive_query_bench` example binary, runs it in alternating rounds against
// base and head sharing one Cargo target directory, and writes BenchmarkRun v1.
//
// Usage:
//   deno run -A benchmarks/scripts/reactive_query_bench.ts --out head.json \
//     [--subject head] [--runs 3] [--shared-target-dir target/perf-rq]
//     [--base-repo .perf-base --base-out base.json]

import {
	buildExampleBenchmarkRun,
	type BuildExampleBenchmarkRunOptions,
	type ExampleBenchMetricSample,
	type ExampleBenchSample,
	parseExampleBenchOutput,
	runCargoExampleBenchmark,
} from "./cargo_example_bench.ts";

export type ReactiveQueryBenchMetricSample = ExampleBenchMetricSample;
export type ReactiveQueryBenchSample = ExampleBenchSample;
export type BuildReactiveQueryBenchmarkRunOptions =
	BuildExampleBenchmarkRunOptions;

export function parseReactiveQueryBenchOutput(
	stdout: string,
): ReactiveQueryBenchSample {
	return parseExampleBenchOutput(stdout, "reactive_query_bench");
}

export const buildReactiveQueryBenchmarkRun = buildExampleBenchmarkRun;

async function main(): Promise<void> {
	await runCargoExampleBenchmark({
		packageName: "leptoskit_query",
		exampleName: "reactive_query_bench",
		exampleRelPath: "crates/leptoskit_query/examples/reactive_query_bench.rs",
		defaultRuns: 3,
	});
}

if (import.meta.main) await main();
