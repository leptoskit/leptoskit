// Compares base and head benchmark runs and renders the PR comment.
//
// Inputs are the JSON files `runtime_bench.ts` and `build_bench.ts` produce;
// the output is one markdown document plus an exit status:
//
// - 0 — no fail-level regression (warnings are listed but do not fail);
// - 1 — a measurement problem: missing runs, missing metrics, page errors;
// - 2 — at least one fail-level regression under `benchmarks/policy.json`.
//
// Set `LEPTOSKIT_ALLOW_BENCH_REGRESSIONS=true` to record regressions in the
// comment without failing the job, for deliberate performance trade-offs.
//
// Usage:
//   deno run -A benchmarks/scripts/compare.ts \
//     --base-runtime base-runtime.json --head-runtime head-runtime.json \
//     [--base-build base-build.json --head-build head-build.json] \
//     [--pair "Native layers (host)|base-native.json|head-native.json"]... \
//     --base-sha <sha> --head-sha <sha> --output comment.md
//
// One platform's section of the performance check, with neither runtime:
//   deno run -A benchmarks/scripts/compare.ts --heading "Linux" \
//     --pair "Base against head|base.json|head.json" --output section.md
//
// `--single "Title|head.json"` reports a run with nothing to compare it to
// (a base that predates the benchmark); its gate metrics still fail.

import {
	type BenchmarkRun,
	type CliArguments,
	fail,
	formatMetric,
	log,
	type Metric,
	optionalString,
	parseArguments,
	requireString,
} from "./common.ts";
import {
	classify,
	type Comparison,
	directionEmoji,
	loadPolicy,
	type Spread,
	statusEmoji,
} from "./policy.ts";

function readRunSync(path: string): BenchmarkRun {
	try {
		return JSON.parse(Deno.readTextFileSync(path)) as BenchmarkRun;
	} catch (error) {
		fail(`could not read benchmark run ${path}: ${(error as Error).message}`);
	}
}

/** Both sides' fastest and slowest samples, when both runs recorded them. */
function spread(
	base: Metric | undefined,
	head: Metric | undefined,
): { base: Spread; head: Spread } | undefined {
	const known = (metric: Metric | undefined): metric is Metric =>
		Number.isFinite(metric?.min) && Number.isFinite(metric?.max);

	return known(base) && known(head)
		? {
			base: { min: base.min, max: base.max },
			head: { min: head.min, max: head.max },
		}
		: undefined;
}

function compareRuns(
	base: BenchmarkRun,
	head: BenchmarkRun,
	policy: Awaited<ReturnType<typeof loadPolicy>>,
): Comparison[] {
	const ids = new Set([
		...Object.keys(base.metrics),
		...Object.keys(head.metrics),
	]);
	const comparisons: Comparison[] = [];

	for (const id of ids) {
		const baseMetric = base.metrics[id];
		const headMetric = head.metrics[id];
		comparisons.push(
			classify(
				id,
				headMetric?.label ?? baseMetric?.label ?? id,
				(baseMetric ?? headMetric).unit,
				(baseMetric ?? headMetric).class,
				baseMetric?.median,
				headMetric?.median,
				policy,
				spread(baseMetric, headMetric),
			),
		);
	}

	return comparisons;
}

/** Where and how a run was measured, for the note under its table. */
function environmentLine(run: BenchmarkRun): string {
	const environment = run.environment;
	const parts = [environment.platform];

	if (environment.cpus) parts.push(`${environment.cpus} CPUs`);

	if (environment.browser && environment.browser !== "n/a") {
		parts.push(environment.browser);
	}

	parts.push(`${run.runs} samples per side`);
	return `measured on ${parts.join(", ")}`;
}

/** Renders one comparison table: values, the direction-marked change, status. */
export function section(
	title: string,
	baseSubject: string,
	headSubject: string,
	comparisons: Comparison[],
): string {
	const lines = [
		`### ${title}`,
		"",
		`| metric | ${baseSubject} | ${headSubject} | Δ | change | status |`,
		"| --- | ---: | ---: | ---: | ---: | --- |",
	];

	for (const comparison of comparisons) {
		const base = comparison.base === null
			? "—"
			: formatMetric(comparison.base, comparison.unit);
		const head = comparison.head === null
			? "—"
			: formatMetric(comparison.head, comparison.unit);
		const delta = comparison.delta === null
			? "—"
			: formatMetric(Math.abs(comparison.delta), comparison.unit);
		const percent = comparison.percent === null
			? "—"
			: `${comparison.percent >= 0 ? "+" : ""}${
				comparison.percent.toFixed(1)
			}%`;
		const change = comparison.direction === null
			? percent
			: `${directionEmoji(comparison.direction)} ${percent}`;
		// A metric the base never measured is new, not missing: the head is the
		// first run to report it, and there is nothing to compare against.
		const status = comparison.status === "missing" && comparison.base === null
			? "🆕 new"
			: `${statusEmoji(comparison.status)} ${comparison.status}`;
		lines.push(
			`| ${comparison.label} | ${base} | ${head} | ${delta} | ${change} | ${status} |`,
		);
	}

	return lines.join("\n");
}

async function main(): Promise<void> {
	const args: CliArguments = parseArguments(Deno.args);
	const baseRuntimePath = optionalString(args, "base-runtime");
	const headRuntimePath = optionalString(args, "head-runtime");
	const baseBuildPath = optionalString(args, "base-build");
	const headBuildPath = optionalString(args, "head-build");
	const baseSha = optionalString(args, "base-sha") ?? "base";
	const headSha = optionalString(args, "head-sha") ?? "head";
	const output = optionalString(args, "output");
	// A heading of its own makes the report one section of a larger
	// comment, such as one platform's part of the performance check.
	const heading = optionalString(args, "heading");

	const policy = await loadPolicy(
		new URL("../policy.json", import.meta.url).pathname,
	);

	const baseShaShort = baseSha.slice(0, 7);
	const headShaShort = headSha.slice(0, 7);

	const missing = [];
	const sections: string[] = heading ? [`## ${heading}`, ""] : [
		"## 📊 leptoskit benchmarks",
		"",
		`base \`${baseShaShort}\` → head \`${headShaShort}\` · thresholds: \`benchmarks/policy.json\``,
		"",
		"🟢 next to a change marks the good direction for that metric, 🟠 the bad one — throughput improves as it rises; timings, bytes, and memory as they fall.",
		"",
	];
	let runtimeComparisons: Comparison[] = [];

	if (baseRuntimePath && headRuntimePath) {
		const baseRuntime = readRunSync(baseRuntimePath);
		const headRuntime = readRunSync(headRuntimePath);

		if (Object.keys(headRuntime.metrics).length === 0) {
			missing.push("head runtime");
		}

		if (Object.keys(baseRuntime.metrics).length === 0) {
			missing.push("base runtime");
		}

		runtimeComparisons = compareRuns(baseRuntime, headRuntime, policy);
		sections.push(
			section(
				`Runtime (browser, median of ${headRuntime.runs} runs)`,
				"base",
				"head",
				runtimeComparisons,
			),
			"",
		);
	}

	let buildComparisons: Comparison[] = [];

	if (baseBuildPath && headBuildPath) {
		const baseBuild = readRunSync(baseBuildPath);
		const headBuild = readRunSync(headBuildPath);
		buildComparisons = compareRuns(baseBuild, headBuild, policy);
		sections.push(
			section("Build speed (fixture app)", "base", "head", buildComparisons),
			"",
		);
	}

	// Further sections, `--pair "Title|base.json|head.json"`, repeatable: the
	// native-layer runs use this so one comment covers every layer.
	const pairComparisons: Comparison[] = [];
	const rawPairs = args.flags.get("pair");
	const pairSpecifiers = rawPairs === undefined
		? []
		: Array.isArray(rawPairs)
		? rawPairs
		: [String(rawPairs)];

	for (const specifier of pairSpecifiers) {
		const [title, basePath, headPath] = specifier.split("|");

		if (!title || !basePath || !headPath) {
			fail(`--pair expects "title|base.json|head.json", got: ${specifier}`);
		}

		const base = readRunSync(basePath);

		const head = readRunSync(headPath);
		const comparisons = compareRuns(base, head, policy);
		pairComparisons.push(...comparisons);
		sections.push(
			section(title, "base", "head", comparisons),
			"",
			`> ${environmentLine(head)}`,
			"",
		);

		for (const note of head.notes ?? []) {
			sections.push(`> ℹ️ ${note}`, "");
		}
	}

	// Head-only sections, `--single "Title|head.json"`: for a layer whose base
	// run does not exist yet (the base commit predates its benchmark), the
	// numbers still land in the comment, without a verdict.
	const rawSingles = args.flags.get("single");
	const singleSpecifiers = rawSingles === undefined
		? []
		: Array.isArray(rawSingles)
		? rawSingles
		: [String(rawSingles)];

	for (const specifier of singleSpecifiers) {
		const [title, headPath] = specifier.split("|");

		if (!title || !headPath) {
			fail(`--single expects "title|head.json", got: ${specifier}`);
		}

		const head = readRunSync(headPath);

		// With nothing to compare against, a gate still has to hold.
		for (const [id, metric] of Object.entries(head.metrics)) {
			if (metric.class === "gate") {
				pairComparisons.push(
					classify(
						id,
						metric.label,
						metric.unit,
						"gate",
						0,
						metric.median,
						policy,
					),
				);
			}
		}

		const lines = [
			`### ${title}`,
			"",
			"| metric | head |",
			"| --- | ---: |",
			...Object.values(head.metrics).map((metric) =>
				`| ${metric.label} | ${formatMetric(metric.median, metric.unit)} |`
			),
			"",
			"> ℹ️ no base run for this section: the base commit predates its benchmark, so there is nothing to compare against yet.",
			"",
		];

		sections.push(...lines);
	}

	const all = [...runtimeComparisons, ...buildComparisons, ...pairComparisons];
	const fails = all.filter((comparison) => comparison.status === "fail");
	const warns = all.filter((comparison) => comparison.status === "warn");
	// A metric only the head measured is new coverage; one only the base
	// measured is coverage the head lost, and that is worth warning about.
	const newMetrics = all.filter((comparison) =>
		comparison.status === "missing" && comparison.base === null
	);
	const lostMetrics = all.filter((comparison) =>
		comparison.status === "missing" && comparison.head === null
	);

	if (missing.length > 0 || lostMetrics.length > 0) {
		sections.push(
			`> ⚠️ incomplete comparison: ${
				[...missing, ...lostMetrics.map((metric) => metric.id)].join(", ")
			}`,
			"",
		);
	}

	if (newMetrics.length > 0) {
		sections.push(
			`> 🆕 measured for the first time: ${
				newMetrics.map((metric) => `\`${metric.id}\``).join(", ")
			}`,
			"",
		);
	}

	if (fails.length > 0) {
		sections.push(
			`> 🔴 **${fails.length} regression${
				fails.length === 1 ? "" : "s"
			} over the fail threshold:** ${
				fails.map((metric) => `\`${metric.id}\``).join(", ")
			}`,
			"",
		);
	} else if (warns.length > 0) {
		sections.push(
			`> 🟡 ${warns.length} warning${warns.length === 1 ? "" : "s"}: ${
				warns.map((metric) => `\`${metric.id}\``).join(", ")
			}`,
			"",
		);
	} else {
		sections.push("> 🟢 no performance regressions", "");
	}

	const markdown = sections.join("\n");

	if (output) {
		await Deno.writeTextFile(output, markdown);
		log(`wrote ${output}`);
	} else {
		console.log(markdown);
	}

	const allowRegressions =
		Deno.env.get("LEPTOSKIT_ALLOW_BENCH_REGRESSIONS") === "true";

	if (missing.length > 0) {
		Deno.exit(1);
	}

	if (fails.length > 0 && !allowRegressions) {
		Deno.exit(2);
	}
}

if (import.meta.main) await main();
