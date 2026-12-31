import {
	assertEquals,
	assertStringIncludes,
	assertThrows,
} from "jsr:@std/assert@1";
import {
	buildCmsBenchmarkRun,
	parseCmsBenchOutput,
} from "../scripts/cms_bench.ts";
import type { SectionSummary } from "../scripts/compare.ts";
import {
	assemblePerformanceComment,
	SUITE_ORDER,
	type SuiteArtifact,
} from "../scripts/perf_comment.ts";
import {
	buildReactiveQueryBenchmarkRun,
	parseReactiveQueryBenchOutput,
} from "../scripts/reactive_query_bench.ts";
import {
	buildVerifyBenchmarkRun,
	parseVerifyBenchOutput,
} from "../scripts/verify_bench.ts";

function metaFor(id: string) {
	const found = SUITE_ORDER.find((suite) => suite.id === id);
	if (!found) throw new Error(`unknown suite ${id}`);
	return found;
}

function makeSummary(
	suite: string,
	overrides: Partial<SectionSummary> = {},
): SectionSummary {
	return {
		suite,
		title: suite,
		status: "clean",
		totalMetrics: 4,
		missing: [],
		gateFailures: [],
		regressions: [],
		warnings: [],
		improvements: [],
		bandwidthHighlights: [],
		...overrides,
	};
}

Deno.test("verify_bench parser builds BenchmarkRun v1 with latency, bytes, and gates", () => {
	const stdout = JSON.stringify({
		metrics: {
			"verify.audit_workspace.ms": {
				unit: "ms",
				class: "duration",
				label: "audit_project (full workspace)",
				value: 125.4,
			},
			"verify.receipt_headers_100req.bytes": {
				unit: "bytes",
				class: "bytes",
				label: "signed HTTP receipt headers (100 responses)",
				value: 56_700,
			},
			"verify.audit_parity.gate": {
				unit: "count",
				class: "gate",
				label: "audit parity gate failures",
				value: 0,
			},
		},
	});

	const sample = parseVerifyBenchOutput(stdout);
	assertEquals(sample.metrics["verify.audit_workspace.ms"].value, 125.4);
	assertEquals(
		sample.metrics["verify.receipt_headers_100req.bytes"].class,
		"bytes",
	);

	const run = buildVerifyBenchmarkRun({
		subject: "head",
		samples: [sample],
		environment: { browser: "n/a", platform: "linux", cpus: 4 },
	});
	assertEquals(run.schema, 1);
	assertEquals(run.metrics["verify.audit_workspace.ms"].median, 125.4);
	assertEquals(run.metrics["verify.audit_parity.gate"].median, 0);
	assertThrows(() => parseVerifyBenchOutput(""));
});

Deno.test("reactive_query_bench parser aggregates multiple runs cleanly", () => {
	const makeSample = (fanoutMs: number, bytes: number) =>
		parseReactiveQueryBenchOutput(
			JSON.stringify({
				metrics: {
					"reactive.fanout_512x200.ms": {
						unit: "ms",
						class: "latency",
						label: "signal fan-out (512 effects x 200 updates)",
						value: fanoutMs,
					},
					"query.persist_lkw_lz4.bytes": {
						unit: "bytes",
						class: "bytes",
						label: "compressed offline cache snapshot (LKW v1 + LZ4)",
						value: bytes,
					},
					"reactive_query.correctness.gate": {
						unit: "count",
						class: "gate",
						label: "reactive glitch and query cache gate failures",
						value: 0,
					},
				},
			}),
		);

	const run = buildReactiveQueryBenchmarkRun({
		subject: "head",
		samples: [
			makeSample(48.0, 20_100),
			makeSample(46.2, 20_100),
			makeSample(47.1, 20_100),
		],
		environment: { browser: "n/a", platform: "linux", cpus: 4 },
	});
	assertEquals(run.runs, 3);
	assertEquals(run.metrics["reactive.fanout_512x200.ms"].median, 47.1);
	assertEquals(run.metrics["reactive.fanout_512x200.ms"].min, 46.2);
	assertEquals(run.metrics["query.persist_lkw_lz4.bytes"].median, 20_100);
});

Deno.test("cms_bench parser aggregates multiple runs and gates cleanly", () => {
	const makeSample = (swrTtfvMs: number, snapshotBytes: number) =>
		parseCmsBenchOutput(
			JSON.stringify({
				metrics: {
					"cms.swr_terrible_net_ttfv.ms": {
						unit: "ms",
						class: "latency",
						label: "SWR Time-To-First-Visible under 2,000 ms network",
						value: swrTtfvMs,
					},
					"cms.l1_snapshot_200_lkw_lz4.bytes": {
						unit: "bytes",
						class: "bytes",
						label: "L1 compressed snapshot size (200 slots, LKW v1 + LZ4)",
						value: snapshotBytes,
					},
					"cms.instant_swr_and_live_only.gate": {
						unit: "count",
						class: "gate",
						label: "CMS instant-SWR, live-only, and XSS gate failures",
						value: 0,
					},
				},
			}),
		);

	const run = buildCmsBenchmarkRun({
		subject: "head",
		samples: [
			makeSample(0.08, 4_200),
			makeSample(0.04, 4_200),
			makeSample(0.06, 4_200),
		],
		environment: { browser: "n/a", platform: "linux", cpus: 4 },
	});
	assertEquals(run.runs, 3);
	assertEquals(run.metrics["cms.swr_terrible_net_ttfv.ms"].median, 0.06);
	assertEquals(run.metrics["cms.swr_terrible_net_ttfv.ms"].min, 0.04);
	assertEquals(run.metrics["cms.l1_snapshot_200_lkw_lz4.bytes"].median, 4_200);
	assertEquals(run.metrics["cms.instant_swr_and_live_only.gate"].median, 0);
	assertEquals(metaFor("cms").fast, true);
	assertThrows(() => parseCmsBenchOutput(""));
});

Deno.test("assemblePerformanceComment highlights advisory regressions and bandwidth changes unmistakably", () => {
	const latencyRegression = {
		id: "verify.audit_workspace.ms",
		label: "audit_project (full workspace)",
		unit: "ms" as const,
		metricClass: "duration" as const,
		base: "125.0 ms",
		head: "190.0 ms",
		delta: "65.0 ms",
		percent: "+52.0%",
	};
	const byteRegression = {
		id: "verify.well_known_bundle.bytes",
		label: "/.well-known/leptoskit/ bundle payload",
		unit: "bytes" as const,
		metricClass: "bytes" as const,
		base: "29.6 KB",
		head: "38.2 KB",
		delta: "8.6 KB",
		percent: "+29.1%",
	};

	const suites: SuiteArtifact[] = [
		{
			meta: metaFor("verify"),
			sectionMarkdown:
				"## Verification\n\n| metric | base | head |\n| --- | ---: | ---: |\n| audit | 125 ms | 190 ms |",
			summary: makeSummary("verify", {
				status: "regression",
				regressions: [latencyRegression, byteRegression],
				bandwidthHighlights: [byteRegression],
			}),
		},
		{
			meta: metaFor("rpc"),
			sectionMarkdown:
				"## RPC & Wire\n\n| metric | base | head |\n| --- | ---: | ---: |\n| wire | 10 KB | 10 KB |",
			summary: makeSummary("rpc", { status: "clean" }),
		},
	];

	const md = assemblePerformanceComment({
		baseSha: "a4b674d3111111111111",
		headSha: "deadbeef222222222222",
		runUrl: "https://github.com/leptoskit/leptoskit/actions/runs/123",
		suites,
		pendingSuites: ["linux", "web"],
	});

	assertStringIncludes(md, "## 🚨 Leptoskit Performance Report");
	assertStringIncludes(md, "> [!CAUTION]");
	assertStringIncludes(
		md,
		"2 PERFORMANCE REGRESSIONS DETECTED (Advisory — merge is not blocked)",
	);
	assertStringIncludes(
		md,
		"⚡ **Verification · audit_project (full workspace)**",
	);
	assertStringIncludes(
		md,
		"📦 **Verification · /.well-known/leptoskit/ bundle payload**",
	);
	assertStringIncludes(md, "**📦 Bandwidth & Payload Changes (1):**");
	assertStringIncludes(md, "Fast-lane results posted immediately.");
	assertStringIncludes(
		md,
		"| Linux Native | Native, Wasm, Yoga, and screen layers | ⏳ Running… | — | — | — |",
	);
	// Regressed suite opens automatically; clean suite collapses when regressions exist.
	assertStringIncludes(
		md,
		"<details open>\n<summary>🔴 **REGRESSION** · Verification</summary>",
	);
	assertStringIncludes(
		md,
		"<details>\n<summary>✅ Clean · RPC & Wire</summary>",
	);
	assertStringIncludes(
		md,
		'<!-- leptoskit-perf-summary {"base":"a4b674d","head":"deadbee","regressions":2,"warnings":0,"improvements":0,"gateFailures":0,"bandwidthChanges":1,"pending":["linux","web"],"suites":{"verify":"regression","rpc":"clean"}} -->',
	);
});

Deno.test("assemblePerformanceComment renders gate failure, improvement, and clean banners", () => {
	const gateMd = assemblePerformanceComment({
		baseSha: "1111111",
		headSha: "2222222",
		runUrl: "https://example.test/run/1",
		suites: [
			{
				meta: metaFor("reactive-query"),
				sectionMarkdown: "## Reactive & Query\n\nbody",
				summary: makeSummary("reactive-query", {
					status: "gate_failure",
					gateFailures: [
						{
							id: "reactive_query.correctness.gate",
							label: "reactive glitch and query cache gate failures",
							unit: "count",
							metricClass: "gate",
							base: "0",
							head: "1",
							delta: "1",
							percent: "—",
						},
					],
				}),
			},
		],
		pendingSuites: [],
	});
	assertStringIncludes(gateMd, "1 CORRECTNESS GATE FAILURE");
	assertStringIncludes(gateMd, "**0 (+1 gate)**");

	const improvedMd = assemblePerformanceComment({
		baseSha: "1111111",
		headSha: "2222222",
		runUrl: "https://example.test/run/2",
		suites: [
			{
				meta: metaFor("verify"),
				sectionMarkdown: "## Verification\n\nbody",
				summary: makeSummary("verify", {
					status: "improved",
					improvements: [
						{
							id: "verify.audit_workspace.ms",
							label: "audit_project (full workspace)",
							unit: "ms",
							metricClass: "duration",
							base: "184.0 ms",
							head: "125.7 ms",
							delta: "58.3 ms",
							percent: "-31.7%",
						},
					],
				}),
			},
		],
		pendingSuites: [],
	});
	assertStringIncludes(improvedMd, "## 🚀 Leptoskit Performance Report");
	assertStringIncludes(improvedMd, "> [!TIP]");
	assertStringIncludes(improvedMd, "1 metric faster or smaller, 0 regressions");
	assertStringIncludes(
		improvedMd,
		"<details open>\n<summary>🚀 **Improved** · Verification</summary>",
	);

	const cleanMd = assemblePerformanceComment({
		baseSha: "1111111",
		headSha: "2222222",
		runUrl: "https://example.test/run/3",
		suites: [
			{
				meta: metaFor("rpc"),
				sectionMarkdown: "## RPC & Wire\n\nbody",
				summary: makeSummary("rpc", { status: "clean" }),
			},
		],
		pendingSuites: [],
	});
	assertStringIncludes(cleanMd, "## 📊 Leptoskit Performance Report");
	assertStringIncludes(cleanMd, "> [!NOTE]");
	assertStringIncludes(cleanMd, "No Performance Regressions");
});

Deno.test("compare.ts and perf_section.sh distinguish advisory perf regressions from blocking gate failures", async () => {
	const tmpDir = await Deno.makeTempDir({ prefix: "leptoskit-perf-test-" });
	try {
		const perfDir = `${tmpDir}/target/perf`;
		await Deno.mkdir(perfDir, { recursive: true });

		const baseRun = buildVerifyBenchmarkRun({
			subject: "base",
			environment: { browser: "n/a", platform: "linux", cpus: 4 },
			samples: [
				parseVerifyBenchOutput(
					JSON.stringify({
						metrics: {
							"verify.audit_workspace.ms": {
								unit: "ms",
								class: "duration",
								label: "audit_project (full workspace)",
								value: 100.0,
							},
							"verify.well_known_bundle.bytes": {
								unit: "bytes",
								class: "bytes",
								label: "/.well-known/leptoskit/ bundle payload",
								value: 30_000,
							},
							"verify.audit_parity.gate": {
								unit: "count",
								class: "gate",
								label: "audit parity gate failures",
								value: 0,
							},
						},
					}),
				),
			],
		});

		const regressedRun = buildVerifyBenchmarkRun({
			subject: "head",
			environment: { browser: "n/a", platform: "linux", cpus: 4 },
			samples: [
				parseVerifyBenchOutput(
					JSON.stringify({
						metrics: {
							"verify.audit_workspace.ms": {
								unit: "ms",
								class: "duration",
								label: "audit_project (full workspace)",
								value: 160.0,
							},
							"verify.well_known_bundle.bytes": {
								unit: "bytes",
								class: "bytes",
								label: "/.well-known/leptoskit/ bundle payload",
								value: 38_000,
							},
							"verify.audit_parity.gate": {
								unit: "count",
								class: "gate",
								label: "audit parity gate failures",
								value: 0,
							},
						},
					}),
				),
			],
		});

		const basePath = `${perfDir}/base.json`;
		const headPath = `${perfDir}/head.json`;
		const sectionPath = `${perfDir}/section.md`;
		const summaryPath = `${perfDir}/summary.json`;
		await Deno.writeTextFile(basePath, JSON.stringify(baseRun));
		await Deno.writeTextFile(headPath, JSON.stringify(regressedRun));

		const compareScript =
			new URL("../scripts/compare.ts", import.meta.url).pathname;

		// Strict compare exits 2 on perf regression and emits structured summary.json.
		const strictOut = await new Deno.Command(Deno.execPath(), {
			args: [
				"run",
				"-A",
				compareScript,
				"--heading",
				"Verification",
				"--suite",
				"verify",
				"--summary-json",
				summaryPath,
				"--pair",
				`Base against head|${basePath}|${headPath}`,
				"--output",
				sectionPath,
			],
			stdout: "piped",
			stderr: "piped",
		}).output();
		assertEquals(strictOut.code, 2);

		const summary = JSON.parse(
			await Deno.readTextFile(summaryPath),
		) as SectionSummary;
		assertEquals(summary.status, "regression");
		assertEquals(summary.regressions.length, 2);
		assertEquals(summary.bandwidthHighlights.length, 1);
		assertEquals(summary.gateFailures.length, 0);

		// Advisory mode exits 0 on perf regression.
		const advisoryOut = await new Deno.Command(Deno.execPath(), {
			args: [
				"run",
				"-A",
				compareScript,
				"--heading",
				"Verification",
				"--suite",
				"verify",
				"--advisory",
				"--pair",
				`Base against head|${basePath}|${headPath}`,
				"--output",
				sectionPath,
			],
			stdout: "piped",
			stderr: "piped",
		}).output();
		assertEquals(advisoryOut.code, 0);

		// Correctness gate failure exits 3 even in advisory mode.
		const gateFailRun = buildVerifyBenchmarkRun({
			subject: "head",
			environment: { browser: "n/a", platform: "linux", cpus: 4 },
			samples: [
				parseVerifyBenchOutput(
					JSON.stringify({
						metrics: {
							"verify.audit_workspace.ms": {
								unit: "ms",
								class: "duration",
								label: "audit_project (full workspace)",
								value: 100.0,
							},
							"verify.well_known_bundle.bytes": {
								unit: "bytes",
								class: "bytes",
								label: "/.well-known/leptoskit/ bundle payload",
								value: 30_000,
							},
							"verify.audit_parity.gate": {
								unit: "count",
								class: "gate",
								label: "audit parity gate failures",
								value: 1,
							},
						},
					}),
				),
			],
		});
		await Deno.writeTextFile(headPath, JSON.stringify(gateFailRun));

		const gateOut = await new Deno.Command(Deno.execPath(), {
			args: [
				"run",
				"-A",
				compareScript,
				"--heading",
				"Verification",
				"--suite",
				"verify",
				"--advisory",
				"--summary-json",
				summaryPath,
				"--pair",
				`Base against head|${basePath}|${headPath}`,
				"--output",
				sectionPath,
			],
			stdout: "piped",
			stderr: "piped",
		}).output();
		assertEquals(gateOut.code, 3);

		const gateSummary = JSON.parse(
			await Deno.readTextFile(summaryPath),
		) as SectionSummary;
		assertEquals(gateSummary.status, "gate_failure");
		assertEquals(gateSummary.gateFailures.length, 1);

		// Verify perf_section.sh maps status=2 -> exit_code=0 by default (advisory),
		// exit_code=2 when LEPTOSKIT_FAIL_ON_BENCH_REGRESSIONS=true, and exit_code=3 on gate failure.
		const repoRoot = new URL("../../", import.meta.url).pathname;
		const perfSectionScript = `${repoRoot}benchmarks/scripts/perf_section.sh`;
		const runPerfSection = async (
			headJson: string,
			extraEnv: Record<string, string> = {},
		) => {
			await Deno.writeTextFile(headPath, headJson);
			const ghOut = `${tmpDir}/gh-out.txt`;
			await Deno.writeTextFile(ghOut, "");
			const res = await new Deno.Command("bash", {
				args: [perfSectionScript, "Verification", "verify"],
				cwd: tmpDir,
				env: {
					...Deno.env.toObject(),
					GITHUB_OUTPUT: ghOut,
					GITHUB_STEP_SUMMARY: `${tmpDir}/gh-summary.md`,
					...extraEnv,
				},
				stdout: "piped",
				stderr: "piped",
			}).output();
			assertEquals(res.code, 0);
			const outputs = await Deno.readTextFile(ghOut);
			const map: Record<string, string> = {};
			for (const line of outputs.trim().split("\n")) {
				const [k, v] = line.split("=");
				if (k && v !== undefined) map[k] = v;
			}
			return map;
		};

		// Symlink benchmarks/ into tmpDir so perf_section.sh finds benchmarks/scripts/compare.ts.
		await Deno.symlink(`${repoRoot}benchmarks`, `${tmpDir}/benchmarks`);

		const advisoryMap = await runPerfSection(JSON.stringify(regressedRun), {
			LEPTOSKIT_FAIL_ON_BENCH_REGRESSIONS: "",
			LEPTOSKIT_ALLOW_BENCH_REGRESSIONS: "",
		});
		assertEquals(advisoryMap.status, "2");
		assertEquals(advisoryMap.exit_code, "0");

		const strictMap = await runPerfSection(JSON.stringify(regressedRun), {
			LEPTOSKIT_FAIL_ON_BENCH_REGRESSIONS: "true",
			LEPTOSKIT_ALLOW_BENCH_REGRESSIONS: "",
		});
		assertEquals(strictMap.status, "2");
		assertEquals(strictMap.exit_code, "2");

		const gateMap = await runPerfSection(JSON.stringify(gateFailRun), {
			LEPTOSKIT_FAIL_ON_BENCH_REGRESSIONS: "",
			LEPTOSKIT_ALLOW_BENCH_REGRESSIONS: "",
		});
		assertEquals(gateMap.status, "3");
		assertEquals(gateMap.exit_code, "3");
	} finally {
		await Deno.remove(tmpDir, { recursive: true });
	}
});
