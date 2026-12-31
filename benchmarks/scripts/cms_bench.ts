// CMS benchmark harness: builds `leptoskit_cms`'s `cms_bench` example binary,
// runs it in alternating rounds against base and head sharing one Cargo target
// directory, and writes BenchmarkRun v1.
//
// Usage:
//   deno run -A benchmarks/scripts/cms_bench.ts --out head.json \
//     [--subject head] [--runs 3] [--shared-target-dir target/perf-cms]
//     [--base-repo .perf-base --base-out base.json]

import {
	buildExampleBenchmarkRun,
	type BuildExampleBenchmarkRunOptions,
	type ExampleBenchMetricSample,
	type ExampleBenchSample,
	parseExampleBenchOutput,
	runCargoExampleBenchmark,
} from "./cargo_example_bench.ts";

export type CmsBenchMetricSample = ExampleBenchMetricSample;
export type CmsBenchSample = ExampleBenchSample;
export type BuildCmsBenchmarkRunOptions = BuildExampleBenchmarkRunOptions;

export function parseCmsBenchOutput(stdout: string): CmsBenchSample {
	return parseExampleBenchOutput(stdout, "cms_bench");
}

export const buildCmsBenchmarkRun = buildExampleBenchmarkRun;

async function main(): Promise<void> {
	await runCargoExampleBenchmark({
		packageName: "leptoskit_cms",
		exampleName: "cms_bench",
		exampleRelPath: "crates/leptoskit_cms/examples/cms_bench.rs",
		defaultRuns: 3,
	});
}

if (import.meta.main) await main();
