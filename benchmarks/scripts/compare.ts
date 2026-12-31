// Compares base and head benchmark runs and renders a markdown section plus
// optional structured JSON summary for the unified PR comment.
//
// Exit codes:
// - 0 — clean (or advisory-only performance regressions when `--advisory` or
//       `LEPTOSKIT_ALLOW_BENCH_REGRESSIONS=true` is set);
// - 1 — a measurement problem: missing runs, missing metrics, or page errors;
// - 2 — at least one performance metric crossed its fail threshold in
//       `benchmarks/policy.json` (only in strict mode);
// - 3 — at least one correctness `gate` metric reported a non-zero failure.
//
// Usage:
//   deno run -A benchmarks/scripts/compare.ts --heading "Verification" \
//     --suite verify --advisory --summary-json target/perf/summary.json \
//     --pair "Base against head|base.json|head.json" --output section.md

import {
	type BenchmarkRun,
	type CliArguments,
	fail,
	formatMetric,
	log,
	type Metric,
	type MetricClass,
	optionalString,
	parseArguments,
} from "./common.ts";
import {
	classify,
	type Comparison,
	directionEmoji,
	loadPolicy,
	type Policy,
	type Spread,
	statusEmoji,
} from "./policy.ts";

const SHA_DISPLAY_LENGTH = 7;
const EXIT_INCOMPLETE = 1;
const EXIT_PERF_REGRESSION = 2;
const EXIT_GATE_FAILURE = 3;

export interface SummaryHighlight {
	id: string;
	label: string;
	unit: Metric["unit"];
	metricClass: MetricClass;
	base: string;
	head: string;
	delta: string;
	percent: string;
}

export interface SectionSummary {
	suite: string;
	title: string;
	status:
		| "gate_failure"
		| "regression"
		| "warn"
		| "improved"
		| "clean"
		| "incomplete";
	totalMetrics: number;
	missing: string[];
	gateFailures: SummaryHighlight[];
	regressions: SummaryHighlight[];
	warnings: SummaryHighlight[];
	improvements: SummaryHighlight[];
	bandwidthHighlights: SummaryHighlight[];
}

interface ClassifiedEntry {
	comparison: Comparison;
	metricClass: MetricClass;
}

interface CompareContext {
	policy: Policy;
	sections: string[];
	allEntries: ClassifiedEntry[];
	missing: string[];
	singleMetricCount: number;
}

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
	policy: Policy,
): ClassifiedEntry[] {
	const ids = new Set([
		...Object.keys(base.metrics),
		...Object.keys(head.metrics),
	]);
	const results: ClassifiedEntry[] = [];

	for (const id of ids) {
		const baseMetric = base.metrics[id];
		const headMetric = head.metrics[id];
		const metricClass = (baseMetric ?? headMetric).class;
		results.push({
			metricClass,
			comparison: classify(
				id,
				headMetric?.label ?? baseMetric?.label ?? id,
				(baseMetric ?? headMetric).unit,
				metricClass,
				baseMetric?.median,
				headMetric?.median,
				policy,
				spread(baseMetric, headMetric),
			),
		});
	}

	return results;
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

function formatComparisonFields(comparison: Comparison): {
	base: string;
	head: string;
	delta: string;
	percent: string;
} {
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
		: `${comparison.percent >= 0 ? "+" : ""}${comparison.percent.toFixed(1)}%`;

	return { base, head, delta, percent };
}

function toHighlight(entry: ClassifiedEntry): SummaryHighlight {
	const { comparison, metricClass } = entry;
	const formatted = formatComparisonFields(comparison);

	return {
		id: comparison.id,
		label: comparison.label,
		unit: comparison.unit,
		metricClass,
		...formatted,
	};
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
		const { base, head, delta, percent } = formatComparisonFields(comparison);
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

function emitGithubAnnotations(suite: string, summary: SectionSummary): void {
	if (Deno.env.get("GITHUB_ACTIONS") !== "true") return;

	for (const item of summary.gateFailures) {
		console.log(
			`::error title=Correctness Gate Failure (${suite})::${item.label} (${item.id}): head=${item.head} (expected 0)`,
		);
	}

	for (const item of summary.regressions) {
		console.log(
			`::warning title=Performance Regression (${suite})::${item.label}: ${item.base} -> ${item.head} (${item.percent}, delta ${item.delta})`,
		);
	}
}

function repeatedFlagStrings(args: CliArguments, flag: string): string[] {
	const raw = args.flags.get(flag);

	if (raw === undefined) return [];

	return Array.isArray(raw) ? raw : [String(raw)];
}

function appendRuntimeAndBuildSections(
	args: CliArguments,
	ctx: CompareContext,
): void {
	const baseRuntimePath = optionalString(args, "base-runtime");
	const headRuntimePath = optionalString(args, "head-runtime");

	if (baseRuntimePath && headRuntimePath) {
		const baseRuntime = readRunSync(baseRuntimePath);
		const headRuntime = readRunSync(headRuntimePath);

		if (Object.keys(headRuntime.metrics).length === 0) {
			ctx.missing.push("head runtime");
		}

		if (Object.keys(baseRuntime.metrics).length === 0) {
			ctx.missing.push("base runtime");
		}

		const entries = compareRuns(baseRuntime, headRuntime, ctx.policy);
		ctx.allEntries.push(...entries);
		ctx.sections.push(
			section(
				`Runtime (browser, median of ${headRuntime.runs} runs)`,
				"base",
				"head",
				entries.map((entry) => entry.comparison),
			),
			"",
		);
	}

	const baseBuildPath = optionalString(args, "base-build");
	const headBuildPath = optionalString(args, "head-build");

	if (baseBuildPath && headBuildPath) {
		const baseBuild = readRunSync(baseBuildPath);
		const headBuild = readRunSync(headBuildPath);
		const entries = compareRuns(baseBuild, headBuild, ctx.policy);
		ctx.allEntries.push(...entries);
		ctx.sections.push(
			section(
				"Build speed (fixture app)",
				"base",
				"head",
				entries.map((entry) => entry.comparison),
			),
			"",
		);
	}
}

function appendPairSections(args: CliArguments, ctx: CompareContext): void {
	for (const specifier of repeatedFlagStrings(args, "pair")) {
		const [title, basePath, headPath] = specifier.split("|");

		if (!title || !basePath || !headPath) {
			fail(`--pair expects "title|base.json|head.json", got: ${specifier}`);
		}

		const base = readRunSync(basePath);
		const head = readRunSync(headPath);
		const entries = compareRuns(base, head, ctx.policy);
		ctx.allEntries.push(...entries);
		ctx.sections.push(
			section(
				title,
				"base",
				"head",
				entries.map((entry) => entry.comparison),
			),
			"",
			`> ${environmentLine(head)}`,
			"",
		);

		for (const note of head.notes ?? []) {
			ctx.sections.push(`> ℹ️ ${note}`, "");
		}
	}
}

function appendSingleSections(args: CliArguments, ctx: CompareContext): void {
	for (const specifier of repeatedFlagStrings(args, "single")) {
		const [title, headPath] = specifier.split("|");

		if (!title || !headPath) {
			fail(`--single expects "title|head.json", got: ${specifier}`);
		}

		const head = readRunSync(headPath);
		ctx.singleMetricCount += Object.keys(head.metrics).length;

		for (const [id, metric] of Object.entries(head.metrics)) {
			if (metric.class !== "gate") continue;

			ctx.allEntries.push({
				metricClass: "gate",
				comparison: classify(
					id,
					metric.label,
					metric.unit,
					"gate",
					0,
					metric.median,
					ctx.policy,
				),
			});
		}

		ctx.sections.push(
			`### ${title}`,
			"",
			"| metric | head |",
			"| --- | ---: |",
			...Object.values(head.metrics).map((metric) =>
				`| ${metric.label} | ${formatMetric(metric.median, metric.unit)} |`
			),
			"",
			"> ℹ️ no base run for this section: the base commit predates this benchmark, so these numbers establish the baseline.",
			"",
		);
	}
}

function deriveSummaryStatus(
	missingCount: number,
	gateCount: number,
	regressionCount: number,
	warnCount: number,
	improvementCount: number,
): SectionSummary["status"] {
	if (missingCount > 0) return "incomplete";

	if (gateCount > 0) return "gate_failure";

	if (regressionCount > 0) return "regression";

	if (warnCount > 0) return "warn";

	if (improvementCount > 0) return "improved";

	return "clean";
}

function appendStatusFooters(
	ctx: CompareContext,
	summary: SectionSummary,
	newMetricIds: string[],
): void {
	if (summary.missing.length > 0) {
		ctx.sections.push(
			`> ⚠️ incomplete comparison: ${summary.missing.join(", ")}`,
			"",
		);
	}

	if (newMetricIds.length > 0) {
		ctx.sections.push(
			`> 🆕 measured for the first time: ${
				newMetricIds.map((id) => `\`${id}\``).join(", ")
			}`,
			"",
		);
	}

	if (summary.gateFailures.length > 0) {
		const count = summary.gateFailures.length;
		ctx.sections.push(
			`> 🔴 **${count} correctness gate failure${count === 1 ? "" : "s"}:** ${
				summary.gateFailures.map((item) => `\`${item.id}\``).join(", ")
			}`,
			"",
		);
		return;
	}

	if (summary.regressions.length > 0) {
		const count = summary.regressions.length;
		ctx.sections.push(
			`> 🔴 **${count} regression${
				count === 1 ? "" : "s"
			} over the fail threshold:** ${
				summary.regressions.map((item) => `\`${item.id}\``).join(", ")
			}`,
			"",
		);
		return;
	}

	if (summary.warnings.length > 0) {
		const count = summary.warnings.length;
		ctx.sections.push(
			`> 🟡 ${count} warning${count === 1 ? "" : "s"}: ${
				summary.warnings.map((item) => `\`${item.id}\``).join(", ")
			}`,
			"",
		);
		return;
	}

	if (summary.improvements.length > 0) {
		const count = summary.improvements.length;
		ctx.sections.push(
			`> 🟢 **${count} improvement${count === 1 ? "" : "s"}, 0 regressions**`,
			"",
		);
		return;
	}

	ctx.sections.push("> 🟢 no performance regressions", "");
}

function buildSectionSummary(
	suite: string,
	title: string,
	ctx: CompareContext,
): { summary: SectionSummary; newMetricIds: string[] } {
	const gateFailures = ctx.allEntries.filter(
		(entry) =>
			entry.metricClass === "gate" && entry.comparison.status === "fail",
	);
	const perfRegressions = ctx.allEntries.filter(
		(entry) =>
			entry.metricClass !== "gate" && entry.comparison.status === "fail",
	);
	const warns = ctx.allEntries.filter(
		(entry) => entry.comparison.status === "warn",
	);
	const improvements = ctx.allEntries.filter(
		(entry) => entry.comparison.status === "improved",
	);
	const newMetricIds = ctx.allEntries
		.filter(
			(entry) =>
				entry.comparison.status === "missing" && entry.comparison.base === null,
		)
		.map((entry) => entry.comparison.id);
	const lostMetricIds = ctx.allEntries
		.filter(
			(entry) =>
				entry.comparison.status === "missing" && entry.comparison.head === null,
		)
		.map((entry) => entry.comparison.id);
	const bandwidthHighlights = ctx.allEntries
		.filter(
			(entry) =>
				entry.metricClass === "bytes" &&
				(entry.comparison.status === "fail" ||
					entry.comparison.status === "warn" ||
					entry.comparison.status === "improved"),
		)
		.map(toHighlight);

	const summary: SectionSummary = {
		suite,
		title,
		status: deriveSummaryStatus(
			ctx.missing.length,
			gateFailures.length,
			perfRegressions.length,
			warns.length,
			improvements.length,
		),
		totalMetrics: Math.max(ctx.allEntries.length, ctx.singleMetricCount),
		missing: [...ctx.missing, ...lostMetricIds],
		gateFailures: gateFailures.map(toHighlight),
		regressions: perfRegressions.map(toHighlight),
		warnings: warns.map(toHighlight),
		improvements: improvements.map(toHighlight),
		bandwidthHighlights,
	};

	return { summary, newMetricIds };
}

function exitForSummary(
	summary: SectionSummary,
	missingRunCount: number,
	advisory: boolean,
): void {
	const allowRegressions =
		Deno.env.get("LEPTOSKIT_ALLOW_BENCH_REGRESSIONS") === "true";

	if (missingRunCount > 0) {
		Deno.exit(EXIT_INCOMPLETE);
	}

	if (summary.gateFailures.length > 0 && !allowRegressions) {
		Deno.exit(EXIT_GATE_FAILURE);
	}

	if (summary.regressions.length > 0 && !advisory && !allowRegressions) {
		Deno.exit(EXIT_PERF_REGRESSION);
	}
}

async function main(): Promise<void> {
	const args: CliArguments = parseArguments(Deno.args);
	const baseShaShort = (optionalString(args, "base-sha") ?? "base").slice(
		0,
		SHA_DISPLAY_LENGTH,
	);
	const headShaShort = (optionalString(args, "head-sha") ?? "head").slice(
		0,
		SHA_DISPLAY_LENGTH,
	);
	const heading = optionalString(args, "heading");
	const suite = optionalString(args, "suite") ?? heading ?? "benchmarks";
	const advisory = args.flags.get("advisory") === true;

	const policy = await loadPolicy(
		new URL("../policy.json", import.meta.url).pathname,
	);
	const initialSections = heading ? [`## ${heading}`, ""] : [
		"## 📊 leptoskit benchmarks",
		"",
		`base \`${baseShaShort}\` → head \`${headShaShort}\` · thresholds: \`benchmarks/policy.json\``,
		"",
		"🟢 next to a change marks the good direction for that metric, 🟠 the bad one — throughput improves as it rises; timings, bytes, and memory as they fall.",
		"",
	];

	const ctx: CompareContext = {
		policy,
		sections: initialSections,
		allEntries: [],
		missing: [],
		singleMetricCount: 0,
	};

	appendRuntimeAndBuildSections(args, ctx);
	appendPairSections(args, ctx);
	appendSingleSections(args, ctx);

	const { summary, newMetricIds } = buildSectionSummary(
		suite,
		heading ?? suite,
		ctx,
	);
	appendStatusFooters(ctx, summary, newMetricIds);

	const markdown = ctx.sections.join("\n");
	const output = optionalString(args, "output");

	if (output) {
		await Deno.writeTextFile(output, markdown);
		log(`wrote ${output}`);
	} else {
		console.log(markdown);
	}

	const summaryJsonPath = optionalString(args, "summary-json");

	if (summaryJsonPath) {
		await Deno.writeTextFile(
			summaryJsonPath,
			JSON.stringify(summary, null, "\t") + "\n",
		);
		log(`wrote ${summaryJsonPath}`);
	}

	emitGithubAnnotations(suite, summary);
	exitForSummary(summary, ctx.missing.length, advisory);
}

if (import.meta.main) await main();
