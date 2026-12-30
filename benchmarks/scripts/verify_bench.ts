// Verification pipeline benchmark harness: builds `leptoskit_axum`'s
// `verify_bench` example binary, runs it for N samples (or side by side
// against a base checkout in alternating rounds sharing one Cargo target dir),
// and writes BenchmarkRun schema v1 JSON.
//
// Usage:
//   deno run -A benchmarks/scripts/verify_bench.ts --out head.json \
//     [--subject head] [--runs 3] [--shared-target-dir target/perf-verify]
//     [--base-repo .perf-base --base-out base.json]

import {
	buildExampleBenchmarkRun,
	type BuildExampleBenchmarkRunOptions,
	type ExampleBenchMetricSample,
	type ExampleBenchSample,
	parseExampleBenchOutput,
	runCargoExampleBenchmark,
} from "./cargo_example_bench.ts";

export type VerifyBenchMetricSample = ExampleBenchMetricSample;
export type VerifyBenchSample = ExampleBenchSample;
export type BuildVerifyBenchmarkRunOptions = BuildExampleBenchmarkRunOptions;

export function parseVerifyBenchOutput(stdout: string): VerifyBenchSample {
	return parseExampleBenchOutput(stdout, "verify_bench");
}

export const buildVerifyBenchmarkRun = buildExampleBenchmarkRun;

async function main(): Promise<void> {
	await runCargoExampleBenchmark({
		packageName: "leptoskit_axum",
		exampleName: "verify_bench",
		exampleRelPath: "crates/leptoskit_axum/examples/verify_bench.rs",
		defaultRuns: 3,
		// Audit the exact same head repository tree for both base and head so
		// file counts and OS page cache match apples-to-apples.
		extraArgs: (headRepo) => ["--audit-root", headRepo],
	});
}

if (import.meta.main) await main();
