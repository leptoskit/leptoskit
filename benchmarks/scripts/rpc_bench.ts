// The RPC & Wire benchmark harness: builds `leptoskit_rpc`'s `rpc_wire_bench`
// example binary, runs it for N samples (or side by side against a base
// checkout in alternating rounds), and writes BenchmarkRun schema v1 JSON.
//
// Usage (one build):
//   deno run -A benchmarks/scripts/rpc_bench.ts --out head.json \
//     [--subject head] [--runs 3] [--target-dir <dir>]
//
// Comparing two checkouts in alternating rounds on one runner:
//   deno run -A benchmarks/scripts/rpc_bench.ts --out head.json --subject head \
//     --base-repo <base checkout> --base-out base.json \
//     [--target-dir <dir>] [--base-target-dir <dir>] [--runs 3]
//
// If the base checkout predates `crates/leptoskit_rpc/examples/rpc_wire_bench.rs`,
// the harness logs a note and skips writing `--base-out` so `perf_section.sh`
// falls back to `--single` mode and still enforces every `gate` metric == 0.

import {
	aggregate,
	type BenchmarkRun,
	type CliArguments,
	fail,
	log,
	type MetricClass,
	type MetricUnit,
	optionalNumber,
	optionalString,
	parseArguments,
	REPO_ROOT,
	requireString,
} from "./common.ts";

const PACKAGE = "leptoskit_rpc";
const EXAMPLE_NAME = "rpc_wire_bench";
const EXAMPLE_FEATURES = "live,sqlite";
const EXAMPLE_REL_PATH = `crates/${PACKAGE}/examples/${EXAMPLE_NAME}.rs`;

const VALID_UNITS: ReadonlySet<string> = new Set<MetricUnit>([
	"ms",
	"bytes",
	"per-sec",
	"count",
]);

const VALID_CLASSES: ReadonlySet<string> = new Set<MetricClass>([
	"duration",
	"startup",
	"bytes",
	"memory",
	"throughput",
	"count",
	"build",
	"latency",
	"tail",
	"instructions",
	"gate",
]);

export interface RpcBenchMetricSample {
	unit: MetricUnit;
	class: MetricClass;
	label: string;
	value: number;
}

export interface RpcBenchSample {
	metrics: Record<string, RpcBenchMetricSample>;
}

export interface BuildBenchmarkRunOptions {
	subject: string;
	samples: RpcBenchSample[];
	environment?: BenchmarkRun["environment"];
	notes?: string[];
}

interface Side {
	binary: string;
	repo: string;
	subject: string;
	out: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Parses one `rpc_wire_bench` invocation's JSON stdout. */
export function parseRpcBenchOutput(stdout: string): RpcBenchSample {
	const trimmed = stdout.trim();
	if (trimmed.length === 0) {
		throw new Error("rpc_wire_bench produced empty stdout");
	}

	let parsed: unknown;
	try {
		parsed = JSON.parse(trimmed);
	} catch (error) {
		throw new Error(
			`failed to parse rpc_wire_bench JSON output: ${(error as Error).message}`,
		);
	}

	if (!isRecord(parsed) || !isRecord(parsed.metrics)) {
		throw new Error(
			"rpc_wire_bench output must be a JSON object with a metrics map",
		);
	}

	const metrics: Record<string, RpcBenchMetricSample> = {};

	for (const [id, raw] of Object.entries(parsed.metrics)) {
		if (!isRecord(raw)) {
			throw new Error(`metric "${id}" must be an object`);
		}
		if (typeof raw.unit !== "string" || !VALID_UNITS.has(raw.unit)) {
			throw new Error(`metric "${id}" has invalid unit "${String(raw.unit)}"`);
		}
		if (typeof raw.class !== "string" || !VALID_CLASSES.has(raw.class)) {
			throw new Error(
				`metric "${id}" has invalid class "${String(raw.class)}"`,
			);
		}
		if (typeof raw.label !== "string" || raw.label.trim().length === 0) {
			throw new Error(`metric "${id}" must have a non-empty string label`);
		}
		if (typeof raw.value !== "number" || !Number.isFinite(raw.value)) {
			throw new Error(`metric "${id}" must have a finite numeric value`);
		}

		metrics[id] = {
			unit: raw.unit as MetricUnit,
			class: raw.class as MetricClass,
			label: raw.label,
			value: raw.value,
		};
	}

	if (Object.keys(metrics).length === 0) {
		throw new Error("rpc_wire_bench output contained no metrics");
	}

	return { metrics };
}

/** Aggregates one or more `rpc_wire_bench` samples into BenchmarkRun v1. */
export function buildBenchmarkRun(
	options: BuildBenchmarkRunOptions,
): BenchmarkRun {
	if (options.samples.length === 0) {
		throw new Error("cannot build BenchmarkRun from zero samples");
	}

	const metrics: Parameters<typeof aggregate>[0]["metrics"] = {};

	for (const sample of options.samples) {
		for (const [id, metric] of Object.entries(sample.metrics)) {
			const existing = metrics[id];
			if (existing) {
				if (existing.unit !== metric.unit || existing.class !== metric.class) {
					throw new Error(
						`metric "${id}" changed unit/class across samples (${existing.unit}/${existing.class} vs ${metric.unit}/${metric.class})`,
					);
				}
				existing.values.push(metric.value);
			} else {
				metrics[id] = {
					unit: metric.unit,
					class: metric.class,
					label: metric.label,
					values: [metric.value],
				};
			}
		}
	}

	const run = aggregate({
		subject: options.subject,
		environment: options.environment ?? {
			browser: "n/a",
			platform: Deno.build.os,
			cpus: navigator.hardwareConcurrency ?? null,
		},
		runs: options.samples.length,
		metrics,
	});

	if (options.notes && options.notes.length > 0) {
		return { ...run, notes: options.notes };
	}

	return run;
}

function fileExists(path: string): boolean {
	try {
		return Deno.statSync(path).isFile;
	} catch {
		return false;
	}
}

function resolvePath(path: string): string {
	const isAbsolute = path.startsWith("/") || /^[A-Za-z]:[\\/]/.test(path);
	const combined = isAbsolute ? path : `${Deno.cwd()}/${path}`;
	const normalized = combined.replaceAll("\\", "/");
	const prefixMatch = normalized.match(/^([A-Za-z]:|\/)/);
	const prefix = prefixMatch ? prefixMatch[0] : "";
	const rest = normalized.slice(prefix.length);
	const parts: string[] = [];

	for (const segment of rest.split("/")) {
		if (!segment || segment === ".") continue;
		if (segment === "..") {
			if (parts.length > 0) parts.pop();
		} else {
			parts.push(segment);
		}
	}

	if (prefix === "/") return `/${parts.join("/")}`;
	return prefix ? `${prefix}/${parts.join("/")}` : parts.join("/");
}

function extractExampleExecutable(
	cargoStdout: string,
	exampleName: string,
): string | undefined {
	let found: string | undefined;

	for (const line of cargoStdout.split("\n")) {
		const trimmed = line.trim();
		if (!trimmed.startsWith("{")) continue;
		try {
			const message = JSON.parse(trimmed) as {
				reason?: string;
				executable?: unknown;
				target?: { name?: unknown; kind?: unknown };
			};
			if (
				message.reason === "compiler-artifact" &&
				typeof message.executable === "string" &&
				message.executable.length > 0 &&
				message.target?.name === exampleName &&
				Array.isArray(message.target.kind) &&
				message.target.kind.includes("example")
			) {
				found = message.executable;
			}
		} catch {
			// ignore non-JSON lines
		}
	}

	return found;
}

function buildBinary(repo: string, targetDir: string | undefined): string {
	const resolvedTargetDir = targetDir ? resolvePath(targetDir) : undefined;
	const env = resolvedTargetDir
		? { ...Deno.env.toObject(), CARGO_TARGET_DIR: resolvedTargetDir }
		: undefined;
	const buildArgs = [
		"build",
		"--release",
		"-p",
		PACKAGE,
		"--example",
		EXAMPLE_NAME,
		"--features",
		EXAMPLE_FEATURES,
	];
	log(
		`cargo ${buildArgs.join(" ")} (in ${repo}${
			resolvedTargetDir ? `, target=${resolvedTargetDir}` : ""
		})`,
	);

	const output = new Deno.Command("cargo", {
		args: [...buildArgs, "--message-format=json-render-diagnostics"],
		cwd: repo,
		env,
		stdout: "piped",
		stderr: "inherit",
	}).outputSync();

	if (!output.success) {
		fail(`command failed: cargo ${buildArgs.join(" ")}`);
	}

	const cargoStdout = new TextDecoder().decode(output.stdout);
	const artifactPath = extractExampleExecutable(cargoStdout, EXAMPLE_NAME);
	if (artifactPath && fileExists(artifactPath)) {
		return artifactPath;
	}

	const ambientTargetDir = Deno.env.get("CARGO_TARGET_DIR");
	const effectiveTargetDir = resolvedTargetDir ??
		(ambientTargetDir ? resolvePath(ambientTargetDir) : `${repo}/target`);
	const suffix = Deno.build.os === "windows" ? ".exe" : "";
	const fallback =
		`${effectiveTargetDir}/release/examples/${EXAMPLE_NAME}${suffix}`;
	if (!fileExists(fallback)) {
		fail(`built ${EXAMPLE_NAME} binary not found at ${fallback}`);
	}

	return fallback;
}

function runBinary(binary: string, cwd: string): string {
	log(binary);
	const output = new Deno.Command(binary, {
		cwd,
		stdout: "piped",
		stderr: "inherit",
	}).outputSync();

	if (!output.success) {
		fail(`benchmark binary failed (exit ${output.code}): ${binary}`);
	}

	return new TextDecoder().decode(output.stdout);
}

async function writeJsonFile(path: string, data: unknown): Promise<void> {
	const normalized = path.replaceAll("\\", "/");
	const lastSlash = normalized.lastIndexOf("/");
	if (lastSlash > 0) {
		await Deno.mkdir(normalized.slice(0, lastSlash), { recursive: true });
	}
	await Deno.writeTextFile(path, JSON.stringify(data, null, "\t") + "\n");
}

async function main(): Promise<void> {
	const args: CliArguments = parseArguments(Deno.args);
	const out = requireString(args, "out");
	const subject = optionalString(args, "subject") ?? "head";
	const runs = optionalNumber(args, "runs") ?? 3;
	const repo = resolvePath(optionalString(args, "repo") ?? REPO_ROOT);
	const targetDir = optionalString(args, "target-dir");
	const baseRepoArgument = optionalString(args, "base-repo");
	const baseOut = optionalString(args, "base-out");
	const baseTargetDir = optionalString(args, "base-target-dir");
	const baseSubject = optionalString(args, "base-subject") ?? "base";

	if (!Number.isInteger(runs) || runs < 1) {
		fail(`--runs must be a positive integer, got: ${runs}`);
	}

	if (baseRepoArgument && !baseOut) {
		fail("missing required flag --base-out when --base-repo is provided");
	}

	if (!baseRepoArgument && baseOut) {
		fail("missing required flag --base-repo when --base-out is provided");
	}

	if (!fileExists(`${repo}/${EXAMPLE_REL_PATH}`)) {
		fail(`${repo} does not contain ${EXAMPLE_REL_PATH}`);
	}

	const headBinary = buildBinary(repo, targetDir);
	const sides: Side[] = [{ binary: headBinary, repo, subject, out }];

	if (baseRepoArgument && baseOut) {
		const baseRepo = resolvePath(baseRepoArgument);
		if (!fileExists(`${baseRepo}/${EXAMPLE_REL_PATH}`)) {
			log(
				`${baseRepo} predates ${EXAMPLE_REL_PATH}; measuring ${subject} alone and skipping ${baseOut}`,
			);
		} else {
			const baseBinary = buildBinary(baseRepo, baseTargetDir);
			if (baseBinary === headBinary) {
				fail(
					"head and base builds resolved to the same binary; pass distinct --target-dir and --base-target-dir",
				);
			}
			sides.push({
				binary: baseBinary,
				repo: baseRepo,
				subject: baseSubject,
				out: baseOut,
			});
		}
	}

	const samplesBySide: RpcBenchSample[][] = sides.map(() => []);

	for (let round = 0; round < runs; round += 1) {
		const order = sides.map((_, index) => index);
		if (round % 2 === 1) order.reverse();

		for (const index of order) {
			const side = sides[index];
			log(`round ${round + 1}/${runs}: measuring ${side.subject}`);
			const stdout = runBinary(side.binary, side.repo);
			try {
				samplesBySide[index].push(parseRpcBenchOutput(stdout));
			} catch (error) {
				fail(`${side.subject} round ${round + 1}: ${(error as Error).message}`);
			}
		}
	}

	for (const [index, side] of sides.entries()) {
		const run = buildBenchmarkRun({
			subject: side.subject,
			samples: samplesBySide[index],
		});
		await writeJsonFile(side.out, run);
		log(
			`wrote ${side.out} (${runs} ${runs === 1 ? "run" : "runs"}${
				sides.length > 1 ? ", alternating rounds" : ""
			})`,
		);
	}
}

if (import.meta.main) await main();
