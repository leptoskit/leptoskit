// Assembles the unified, visually unmistakable sticky PR performance comment
// from completed suite artifacts (`perf-<suite>/section.md` and
// `perf-<suite>/summary.json`) plus optional `--pending` suite ids for
// two-phase progressive reporting (fast suites post immediately, slower
// rendering/device suites update the same sticky comment when finished).
//
// Usage:
//   deno run -A benchmarks/scripts/perf_comment.ts \
//     --perf-dir perf --base <sha> --head <sha> --run-url <url> \
//     [--pending web,linux,android,ios] --output comment.md

import {
	type CliArguments,
	log,
	optionalString,
	parseArguments,
	requireString,
} from "./common.ts";
import type { SectionSummary, SummaryHighlight } from "./compare.ts";

const SHA_DISPLAY_LENGTH = 7;
const MAX_GATE_CALLOUTS = 12;
const MAX_REGRESSION_CALLOUTS = 15;
const MAX_WARNING_CALLOUTS = 10;
const MAX_IMPROVEMENT_CALLOUTS = 6;
const MAX_BANDWIDTH_CALLOUTS = 8;

interface SuiteMeta {
	id: string;
	name: string;
	focus: string;
	fast: boolean;
}

interface TaggedHighlight {
	suite: string;
	item: SummaryHighlight;
}

export const SUITE_ORDER: readonly SuiteMeta[] = [
	{
		id: "verify",
		name: "Verification",
		focus: "Audit, Merkle, receipts, well-known bytes",
		fast: true,
	},
	{
		id: "rpc",
		name: "RPC & Wire",
		focus: "Wire/delta bytes, compression, resilience",
		fast: true,
	},
	{
		id: "reactive-query",
		name: "Reactive & Query",
		focus: "Signals, memos, O(1) cache, persist bytes",
		fast: true,
	},
	{
		id: "cms",
		name: "CMS",
		focus: "Instant SWR, L0/L1 cache, live-only gate, snapshot bytes",
		fast: true,
	},
	{
		id: "linux",
		name: "Linux Native",
		focus: "Native, Wasm, Yoga, and screen layers",
		fast: false,
	},
	{
		id: "web",
		name: "Web Chromium",
		focus: "Browser screens and scroll/fling frames",
		fast: false,
	},
	{
		id: "android",
		name: "Android",
		focus: "x86_64 emulator native/wasm/screen",
		fast: false,
	},
	{
		id: "ios",
		name: "iOS (optional)",
		focus: "iOS simulator native/wasm/screen",
		fast: false,
	},
];

export interface SuiteArtifact {
	meta: SuiteMeta;
	sectionMarkdown: string;
	summary: SectionSummary;
}

export interface AssembleCommentOptions {
	baseSha: string;
	headSha: string;
	runUrl: string;
	suites: SuiteArtifact[];
	pendingSuites: string[];
}

function statusBadge(status: SectionSummary["status"]): string {
	switch (status) {
		case "gate_failure":
			return "🚨 **GATE FAILED**";
		case "regression":
			return "🔴 **REGRESSION**";
		case "warn":
			return "🟡 **Warning**";
		case "improved":
			return "🚀 **Improved**";
		case "clean":
			return "✅ Clean";
		case "incomplete":
			return "⚠️ Incomplete";
	}
}

function metricCategoryIcon(item: SummaryHighlight): string {
	return item.metricClass === "bytes" || item.metricClass === "memory"
		? "📦"
		: "⚡";
}

function formatCalloutLine(suiteName: string, item: SummaryHighlight): string {
	return `- ${
		metricCategoryIcon(item)
	} **${suiteName} · ${item.label}** (\`${item.id}\`): \`${item.base}\` → \`${item.head}\` (**${item.percent}** / Δ \`${item.delta}\`)`;
}

function formatGateCalloutLine(
	suiteName: string,
	item: SummaryHighlight,
): string {
	return `- **${suiteName} · ${item.label}** (\`${item.id}\`): head \`${item.head}\` (expected \`0\`)`;
}

function collectHighlights(
	suites: SuiteArtifact[],
	selector: (summary: SectionSummary) => SummaryHighlight[],
): TaggedHighlight[] {
	return suites.flatMap((suite) =>
		selector(suite.summary).map((item) => ({ suite: suite.meta.name, item }))
	);
}

function renderGateBanner(gateFailures: TaggedHighlight[]): string[] {
	if (gateFailures.length === 0) return [];

	const suffix = gateFailures.length === 1 ? "" : "S";

	return [
		"> [!CAUTION]",
		`> ### 🚨 ${gateFailures.length} CORRECTNESS GATE FAILURE${suffix}`,
		"> One or more correctness gates failed (blank frames, audit/crypto parity, reactive glitches, or RPC resilience). Fix before merging.",
		">",
		...gateFailures.slice(0, MAX_GATE_CALLOUTS).map(({ suite, item }) =>
			`> ${formatGateCalloutLine(suite, item)}`
		),
		"",
	];
}

function renderPerformanceStatusBanner(
	regressions: TaggedHighlight[],
	warnings: TaggedHighlight[],
	improvements: TaggedHighlight[],
	incompleteNames: string[],
	hasGateFailures: boolean,
): string[] {
	if (regressions.length > 0) {
		const suffix = regressions.length === 1 ? "" : "S";
		const overflow = regressions.length > MAX_REGRESSION_CALLOUTS
			? [
				`> - …and ${
					regressions.length - MAX_REGRESSION_CALLOUTS
				} more (see expanded tables below).`,
			]
			: [];

		return [
			"> [!CAUTION]",
			`> ### 🚨 ${regressions.length} PERFORMANCE REGRESSION${suffix} DETECTED (Advisory — merge is not blocked)`,
			"> **Review before merging.** Coding agents: inspect every regressed metric below per `AGENTS.md` and fix unintended slowdowns or byte growth.",
			">",
			...regressions.slice(0, MAX_REGRESSION_CALLOUTS).map(({ suite, item }) =>
				`> ${formatCalloutLine(suite, item)}`
			),
			...overflow,
			"",
		];
	}

	if (warnings.length > 0) {
		const suffix = warnings.length === 1 ? "" : "s";

		return [
			"> [!WARNING]",
			`> ### 🟡 ${warnings.length} Performance Warning${suffix} (Advisory — merge is not blocked)`,
			"> Metrics moved past the warning threshold in `benchmarks/policy.json` (below fail threshold).",
			">",
			...warnings.slice(0, MAX_WARNING_CALLOUTS).map(({ suite, item }) =>
				`> ${formatCalloutLine(suite, item)}`
			),
			"",
		];
	}

	if (incompleteNames.length > 0) {
		return [
			"> [!WARNING]",
			`> ### ⚠️ Incomplete benchmark data in ${incompleteNames.join(", ")}`,
			"> Check the workflow job logs for details.",
			"",
		];
	}

	if (improvements.length > 0) {
		const suffix = improvements.length === 1 ? "" : "s";

		return [
			"> [!TIP]",
			`> ### 🚀 Performance Improved — ${improvements.length} metric${suffix} faster or smaller, 0 regressions`,
			...improvements.slice(0, MAX_IMPROVEMENT_CALLOUTS).map(
				({ suite, item }) => `> ${formatCalloutLine(suite, item)}`,
			),
			"",
		];
	}

	if (hasGateFailures) return [];

	return [
		"> [!NOTE]",
		"> ### ✅ No Performance Regressions",
		"> Every measured latency, throughput, and bandwidth budget is within threshold.",
		"",
	];
}

function renderBandwidthAndPending(
	bandwidthChanges: TaggedHighlight[],
	pendingSuites: string[],
): string[] {
	const lines: string[] = [];

	if (bandwidthChanges.length > 0) {
		lines.push(
			`**📦 Bandwidth & Payload Changes (${bandwidthChanges.length}):**`,
			...bandwidthChanges.slice(0, MAX_BANDWIDTH_CALLOUTS).map(
				({ suite, item }) => formatCalloutLine(suite, item),
			),
			"",
		);
	}

	if (pendingSuites.length > 0) {
		const pendingNames = pendingSuites.map((id) =>
			SUITE_ORDER.find((suite) => suite.id === id)?.name ?? id
		);
		lines.push(
			`> ⏳ **Fast-lane results posted immediately.** Still running: ${
				pendingNames.join(", ")
			} — this comment will update automatically when they finish.`,
			"",
		);
	}

	return lines;
}

function renderHeadlineBanner(
	suites: SuiteArtifact[],
	pendingSuites: string[],
): string[] {
	const gateFailures = collectHighlights(suites, (item) => item.gateFailures);
	const regressions = collectHighlights(suites, (item) => item.regressions);
	const warnings = collectHighlights(suites, (item) => item.warnings);
	const improvements = collectHighlights(suites, (item) => item.improvements);
	const bandwidthChanges = collectHighlights(
		suites,
		(item) => item.bandwidthHighlights ?? [],
	);
	const incompleteNames = suites
		.filter((suite) => suite.summary.status === "incomplete")
		.map((suite) => suite.meta.name);

	return [
		...renderGateBanner(gateFailures),
		...renderPerformanceStatusBanner(
			regressions,
			warnings,
			improvements,
			incompleteNames,
			gateFailures.length > 0,
		),
		...renderBandwidthAndPending(bandwidthChanges, pendingSuites),
	];
}

function renderScorecard(
	suites: SuiteArtifact[],
	pendingSuites: string[],
): string[] {
	const lines = [
		"| Suite | Focus | Status | 🔴 Regressions | 🟡 Warnings | 🟢 Improved |",
		"| --- | --- | --- | ---: | ---: | ---: |",
	];
	const byId = new Map(suites.map((suite) => [suite.meta.id, suite]));
	const pendingSet = new Set(pendingSuites);

	for (const meta of SUITE_ORDER) {
		const completed = byId.get(meta.id);

		if (completed) {
			const summary = completed.summary;
			const regCell = summary.gateFailures.length > 0
				? `**${summary.regressions.length} (+${summary.gateFailures.length} gate)**`
				: summary.regressions.length > 0
				? `**${summary.regressions.length}**`
				: "0";
			lines.push(
				`| **${meta.name}** | ${meta.focus} | ${
					statusBadge(summary.status)
				} | ${regCell} | ${summary.warnings.length} | ${summary.improvements.length} |`,
			);
		} else if (pendingSet.has(meta.id)) {
			lines.push(
				`| ${meta.name} | ${meta.focus} | ⏳ Running… | — | — | — |`,
			);
		}
	}

	lines.push("");

	return lines;
}

function renderSuiteDetails(
	suites: SuiteArtifact[],
	totalRegressions: number,
): string[] {
	const lines: string[] = [];

	for (const suite of suites) {
		const needsAttention = suite.summary.status === "gate_failure" ||
			suite.summary.status === "regression" ||
			suite.summary.status === "warn" ||
			suite.summary.status === "incomplete";
		const open = needsAttention || (suite.meta.fast && totalRegressions === 0);
		const firstLine = suite.sectionMarkdown.split("\n", 1)[0] ??
			suite.meta.name;
		const summaryTitle = firstLine.replace(/^##\s*/, "");
		const body = suite.sectionMarkdown.split("\n").slice(1).join("\n").trim();

		lines.push(
			`<details${open ? " open" : ""}>`,
			`<summary>${
				statusBadge(suite.summary.status)
			} · ${summaryTitle}</summary>`,
			"",
			body,
			"",
			"</details>",
			"",
		);
	}

	return lines;
}

function resolveTitlePrefix(
	totalGateFailures: number,
	totalRegressions: number,
	totalWarnings: number,
	totalImprovements: number,
): string {
	if (totalGateFailures > 0 || totalRegressions > 0) return "🚨";

	if (totalWarnings > 0) return "🟡";

	if (totalImprovements > 0) return "🚀";

	return "📊";
}

/** Pure markdown assembler for the sticky PR performance comment. */
export function assemblePerformanceComment(
	options: AssembleCommentOptions,
): string {
	const { baseSha, headSha, runUrl, suites, pendingSuites } = options;
	const baseShort = baseSha.slice(0, SHA_DISPLAY_LENGTH);
	const headShort = headSha.slice(0, SHA_DISPLAY_LENGTH);

	const totalRegressions = suites.reduce(
		(acc, suite) => acc + suite.summary.regressions.length,
		0,
	);
	const totalWarnings = suites.reduce(
		(acc, suite) => acc + suite.summary.warnings.length,
		0,
	);
	const totalImprovements = suites.reduce(
		(acc, suite) => acc + suite.summary.improvements.length,
		0,
	);
	const totalGateFailures = suites.reduce(
		(acc, suite) => acc + suite.summary.gateFailures.length,
		0,
	);
	const totalBandwidthChanges = suites.reduce(
		(acc, suite) => acc + (suite.summary.bandwidthHighlights?.length ?? 0),
		0,
	);

	const titlePrefix = resolveTitlePrefix(
		totalGateFailures,
		totalRegressions,
		totalWarnings,
		totalImprovements,
	);
	const machineSummary = {
		base: baseShort,
		head: headShort,
		regressions: totalRegressions,
		warnings: totalWarnings,
		improvements: totalImprovements,
		gateFailures: totalGateFailures,
		bandwidthChanges: totalBandwidthChanges,
		pending: pendingSuites,
		suites: Object.fromEntries(
			suites.map((suite) => [suite.meta.id, suite.summary.status]),
		),
	};

	const lines: string[] = [
		`## ${titlePrefix} Leptoskit Performance Report`,
		"",
		`base \`${baseShort}\` → head \`${headShort}\` · measured side by side in alternating rounds · thresholds in \`benchmarks/policy.json\` · [workflow run](${runUrl})`,
		"",
		...renderHeadlineBanner(suites, pendingSuites),
		...renderScorecard(suites, pendingSuites),
		"🟢 marks a move in the good direction (lower latency/bytes, higher throughput) and 🟠 marks a move in the bad direction. Performance regressions are **advisory** (merge is not blocked), while correctness *gates* catch blank frames, parity bugs, glitches, or resilience failures.",
		"",
		...renderSuiteDetails(suites, totalRegressions),
		`<!-- leptoskit-perf-summary ${JSON.stringify(machineSummary)} -->`,
	];

	return lines.join("\n") + "\n";
}

function readOptionalText(path: string): string | undefined {
	try {
		return Deno.readTextFileSync(path);
	} catch {
		return undefined;
	}
}

function fallbackSummary(meta: SuiteMeta, markdown: string): SectionSummary {
	const hasFail = markdown.includes("🔴 fail");
	const hasWarn = markdown.includes("🟡 warn");
	const hasImproved = markdown.includes("🟢 improved");

	return {
		suite: meta.id,
		title: meta.name,
		status: hasFail
			? "regression"
			: hasWarn
			? "warn"
			: hasImproved
			? "improved"
			: "clean",
		totalMetrics: 0,
		missing: [],
		gateFailures: [],
		regressions: [],
		warnings: [],
		improvements: [],
		bandwidthHighlights: [],
	};
}

async function main(): Promise<void> {
	const args: CliArguments = parseArguments(Deno.args);
	const perfDir = requireString(args, "perf-dir");
	const baseSha = requireString(args, "base");
	const headSha = requireString(args, "head");
	const runUrl = requireString(args, "run-url");
	const output = requireString(args, "output");
	const pendingRaw = optionalString(args, "pending") ?? "";
	const pendingSuites = pendingRaw
		.split(",")
		.map((item) => item.trim())
		.filter((item) => item.length > 0);

	const suites: SuiteArtifact[] = [];

	for (const meta of SUITE_ORDER) {
		const dir = `${perfDir}/perf-${meta.id}`;
		const sectionMarkdown = readOptionalText(`${dir}/section.md`);

		if (!sectionMarkdown) continue;

		const summaryRaw = readOptionalText(`${dir}/summary.json`);
		const summary = summaryRaw
			? (JSON.parse(summaryRaw) as SectionSummary)
			: fallbackSummary(meta, sectionMarkdown);

		suites.push({ meta, sectionMarkdown, summary });
	}

	const completedIds = new Set(suites.map((suite) => suite.meta.id));
	const remainingPending = pendingSuites.filter((id) => !completedIds.has(id));

	const markdown = assemblePerformanceComment({
		baseSha,
		headSha,
		runUrl,
		suites,
		pendingSuites: remainingPending,
	});

	await Deno.writeTextFile(output, markdown);
	log(
		`wrote ${output} (${suites.length} completed, ${remainingPending.length} pending)`,
	);
}

if (import.meta.main) await main();
