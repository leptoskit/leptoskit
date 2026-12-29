import {
	assertEquals,
	assertStringIncludes,
	assertThrows,
} from "jsr:@std/assert@1";
import { section } from "../scripts/compare.ts";
import { classify, type Policy } from "../scripts/policy.ts";
import {
	buildBenchmarkRun,
	parseRpcBenchOutput,
} from "../scripts/rpc_bench.ts";

const policy: Policy = {
	duration: {
		warn: { percent: 10, absolute: 5 },
		fail: { percent: 25, absolute: 15 },
	},
	startup: {
		warn: { percent: 15, absolute: 10 },
		fail: { percent: 30, absolute: 25 },
	},
	bytes: {
		warn: { percent: 2, absolute: 1024 },
		fail: { percent: 10, absolute: 5120 },
	},
	memory: {
		warn: { percent: 20, absolute: 2_097_152 },
		fail: { percent: 50, absolute: 5_242_880 },
	},
	throughput: {
		warn: { percent: 8, absolute: 500 },
		fail: { percent: 20, absolute: 1500 },
	},
	build: {
		warn: { percent: 10, absolute: 100 },
		fail: { percent: 30, absolute: 500 },
	},
	count: {
		warn: { percent: 10, absolute: 1000 },
		fail: { percent: 25, absolute: 5000 },
	},
	latency: {
		warn: { percent: 10, absolute: 0.05 },
		fail: { percent: 25, absolute: 0.25 },
	},
	tail: {
		warn: { percent: 25, absolute: 0.5 },
		fail: { percent: 60, absolute: 2 },
	},
	instructions: {
		warn: { percent: 2, absolute: 10_000 },
		fail: { percent: 10, absolute: 50_000 },
	},
	gate: {
		warn: { percent: 0, absolute: 1 },
		fail: { percent: 0, absolute: 1 },
	},
};

Deno.test("parses rpc_wire_bench JSON output into BenchmarkRun schema v1", () => {
	const stdout = JSON.stringify(
		{
			metrics: {
				"wire.payload.bytes": {
					unit: "bytes",
					class: "bytes",
					label: "LKW v1 payload size",
					value: 14_336,
				},
				"rpc.resilience.gate": {
					unit: "count",
					class: "gate",
					label: "unrecovered retry/outbox failures",
					value: 0,
				},
				"rpc.roundtrip.ms": {
					unit: "ms",
					class: "duration",
					label: "local RPC roundtrip",
					value: 1.5,
				},
			},
		},
		null,
		2,
	);

	const sample = parseRpcBenchOutput(`\n${stdout}\n`);
	assertEquals(sample.metrics["wire.payload.bytes"].value, 14_336);
	assertEquals(sample.metrics["rpc.resilience.gate"].class, "gate");

	const run = buildBenchmarkRun({
		subject: "head",
		samples: [sample],
		environment: { browser: "n/a", platform: "linux", cpus: 4 },
	});

	assertEquals(run.schema, 1);
	assertEquals(run.subject, "head");
	assertEquals(run.runs, 1);
	assertEquals(run.environment, { browser: "n/a", platform: "linux", cpus: 4 });
	assertEquals(run.metrics["wire.payload.bytes"], {
		unit: "bytes",
		class: "bytes",
		label: "LKW v1 payload size",
		values: [14_336],
		median: 14_336,
		min: 14_336,
		max: 14_336,
	});
	assertEquals(run.metrics["rpc.resilience.gate"], {
		unit: "count",
		class: "gate",
		label: "unrecovered retry/outbox failures",
		values: [0],
		median: 0,
		min: 0,
		max: 0,
	});
	const defaultEnvRun = buildBenchmarkRun({
		subject: "head",
		samples: [sample],
	});
	assertEquals(defaultEnvRun.environment, {
		browser: "n/a",
		platform: Deno.build.os,
		cpus: navigator.hardwareConcurrency ?? null,
	});
});

Deno.test("rejects malformed or invalid rpc_wire_bench stdout", () => {
	assertThrows(() => parseRpcBenchOutput(""));
	assertThrows(() => parseRpcBenchOutput("{broken"));
	assertThrows(() => parseRpcBenchOutput("{}"));
	assertThrows(() => parseRpcBenchOutput('{"metrics":{}}'));
	assertThrows(() =>
		parseRpcBenchOutput(
			JSON.stringify({
				metrics: {
					bad_unit: {
						unit: "seconds",
						class: "duration",
						label: "bad unit",
						value: 1,
					},
				},
			}),
		)
	);
	assertThrows(() =>
		parseRpcBenchOutput(
			JSON.stringify({
				metrics: {
					bad_class: {
						unit: "bytes",
						class: "unknown",
						label: "bad class",
						value: 1,
					},
				},
			}),
		)
	);
	assertThrows(() =>
		parseRpcBenchOutput(
			JSON.stringify({
				metrics: {
					bad_value: {
						unit: "bytes",
						class: "bytes",
						label: "bad value",
						value: "123",
					},
				},
			}),
		)
	);
	assertThrows(() =>
		parseRpcBenchOutput(
			JSON.stringify({
				metrics: {
					empty_label: {
						unit: "count",
						class: "gate",
						label: "   ",
						value: 0,
					},
				},
			}),
		)
	);
	assertThrows(() => buildBenchmarkRun({ subject: "head", samples: [] }));
	assertThrows(() =>
		buildBenchmarkRun({
			subject: "head",
			samples: [
				{
					metrics: {
						x: { unit: "bytes", class: "bytes", label: "x", value: 10 },
					},
				},
				{
					metrics: {
						x: { unit: "count", class: "gate", label: "x", value: 0 },
					},
				},
			],
		})
	);
});

Deno.test("aggregates multiple runs into median, min, and max for bytes and gate metrics", () => {
	const makeSample = (wireBytes: number, gateFailures: number) =>
		parseRpcBenchOutput(
			JSON.stringify({
				metrics: {
					"wire.frame.bytes": {
						unit: "bytes",
						class: "bytes",
						label: "wire frame bytes",
						value: wireBytes,
					},
					"rpc.outbox.gate": {
						unit: "count",
						class: "gate",
						label: "outbox resilience gate",
						value: gateFailures,
					},
				},
			}),
		);

	const run = buildBenchmarkRun({
		subject: "head",
		samples: [
			makeSample(65_000, 0),
			makeSample(64_000, 2),
			makeSample(64_500, 1),
		],
		environment: { browser: "n/a", platform: "linux", cpus: 4 },
	});

	assertEquals(run.runs, 3);
	assertEquals(run.metrics["wire.frame.bytes"], {
		unit: "bytes",
		class: "bytes",
		label: "wire frame bytes",
		values: [65_000, 64_000, 64_500],
		median: 64_500,
		min: 64_000,
		max: 65_000,
	});
	assertEquals(run.metrics["rpc.outbox.gate"], {
		unit: "count",
		class: "gate",
		label: "outbox resilience gate",
		values: [0, 2, 1],
		median: 1,
		min: 0,
		max: 2,
	});

	const evenRun = buildBenchmarkRun({
		subject: "head",
		samples: [makeSample(10_000, 0), makeSample(10_200, 0)],
		environment: { browser: "n/a", platform: "linux", cpus: 4 },
	});
	assertEquals(evenRun.metrics["wire.frame.bytes"].median, 10_100);
	assertEquals(evenRun.metrics["rpc.outbox.gate"].median, 0);
});

Deno.test("aggregated runs integrate with policy.ts and compare.ts", () => {
	const makeRun = (
		subject: string,
		wireBytes: number[],
		gateValues: number[],
	) =>
		buildBenchmarkRun({
			subject,
			samples: wireBytes.map((bytes, index) =>
				parseRpcBenchOutput(
					JSON.stringify({
						metrics: {
							"wire.batch.bytes": {
								unit: "bytes",
								class: "bytes",
								label: "RPC batch wire payload",
								value: bytes,
							},
							"rpc.replay.gate": {
								unit: "count",
								class: "gate",
								label: "duplicate mutation side effects",
								value: gateValues[index],
							},
						},
					}),
				)
			),
			environment: { browser: "n/a", platform: "linux", cpus: 4 },
		});

	const base = makeRun("base", [50_000, 50_000, 50_000], [0, 0, 0]);
	const cleanHead = makeRun("head", [50_100, 50_100, 50_100], [0, 0, 0]);
	// +12% and +6,000 B (> 10% and > 5 KiB = 5,120 B) across all samples.
	const regressedHead = makeRun("head", [56_000, 56_000, 56_000], [1, 1, 1]);

	const cleanGate = classify(
		"rpc.replay.gate",
		cleanHead.metrics["rpc.replay.gate"].label,
		cleanHead.metrics["rpc.replay.gate"].unit,
		cleanHead.metrics["rpc.replay.gate"].class,
		base.metrics["rpc.replay.gate"].median,
		cleanHead.metrics["rpc.replay.gate"].median,
		policy,
	);
	assertEquals(cleanGate.status, "ok");

	// Single-run gate check (base = 0, as compare.ts --single runs).
	const failingSingleGate = classify(
		"rpc.replay.gate",
		regressedHead.metrics["rpc.replay.gate"].label,
		regressedHead.metrics["rpc.replay.gate"].unit,
		regressedHead.metrics["rpc.replay.gate"].class,
		0,
		regressedHead.metrics["rpc.replay.gate"].median,
		policy,
	);
	assertEquals(failingSingleGate.status, "fail");

	const cleanBytes = classify(
		"wire.batch.bytes",
		cleanHead.metrics["wire.batch.bytes"].label,
		cleanHead.metrics["wire.batch.bytes"].unit,
		cleanHead.metrics["wire.batch.bytes"].class,
		base.metrics["wire.batch.bytes"].median,
		cleanHead.metrics["wire.batch.bytes"].median,
		policy,
		{
			base: {
				min: base.metrics["wire.batch.bytes"].min,
				max: base.metrics["wire.batch.bytes"].max,
			},
			head: {
				min: cleanHead.metrics["wire.batch.bytes"].min,
				max: cleanHead.metrics["wire.batch.bytes"].max,
			},
		},
	);
	assertEquals(cleanBytes.status, "ok");

	const regressedBytes = classify(
		"wire.batch.bytes",
		regressedHead.metrics["wire.batch.bytes"].label,
		regressedHead.metrics["wire.batch.bytes"].unit,
		regressedHead.metrics["wire.batch.bytes"].class,
		base.metrics["wire.batch.bytes"].median,
		regressedHead.metrics["wire.batch.bytes"].median,
		policy,
		{
			base: {
				min: base.metrics["wire.batch.bytes"].min,
				max: base.metrics["wire.batch.bytes"].max,
			},
			head: {
				min: regressedHead.metrics["wire.batch.bytes"].min,
				max: regressedHead.metrics["wire.batch.bytes"].max,
			},
		},
	);
	assertEquals(regressedBytes.status, "fail");

	const markdown = section(
		"RPC & Wire: byte budgets and resilience gates",
		"base",
		"head",
		[regressedBytes, failingSingleGate],
	);
	assertStringIncludes(
		markdown,
		"| metric | base | head | Δ | change | status |",
	);
	assertStringIncludes(markdown, "RPC batch wire payload");
	assertStringIncludes(markdown, "🔴 fail");
	assertStringIncludes(markdown, "duplicate mutation side effects");
});
