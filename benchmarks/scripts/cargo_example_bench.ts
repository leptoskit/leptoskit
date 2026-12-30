// Shared harness for Cargo `--example` benchmark binaries emitting BenchmarkRun
// schema v1 JSON metrics (`{ "metrics": { "<id>": { unit, class, label, value } } }`).
//
// Speed optimization for CI: when `--target-dir` and `--base-target-dir` point
// to the same directory (or `--shared-target-dir` is supplied), base and head
// share one Cargo target directory so crates.io dependencies compile ONCE
// instead of twice; each side's built executable is staged to a temp directory
// before the other side compiles.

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

const DEFAULT_RUNS = 3;
const EXECUTABLE_MODE = 0o755;

export interface ExampleBenchMetricSample {
	unit: MetricUnit;
	class: MetricClass;
	label: string;
	value: number;
}

export interface ExampleBenchSample {
	metrics: Record<string, ExampleBenchMetricSample>;
}

export interface BuildExampleBenchmarkRunOptions {
	subject: string;
	samples: ExampleBenchSample[];
	environment?: BenchmarkRun["environment"];
	notes?: string[];
}

export interface CargoExampleSpec {
	/** Cargo package name (`-p <package>`). */
	packageName: string;
	/** Cargo example target name (`--example <exampleName>`). */
	exampleName: string;
	/** Optional comma-separated Cargo features (`--features <features>`). */
	features?: string;
	/** Relative path inside the repo to detect whether a base checkout supports this example. */
	exampleRelPath: string;
	/** Default number of alternating measurement rounds. */
	defaultRuns?: number;
	/** Extra CLI arguments passed to BOTH head and base binaries. */
	extraArgs?: (headRepo: string, baseRepo: string | undefined) => string[];
}

interface Side {
	binary: string;
	repo: string;
	subject: string;
	out: string;
}

interface RunnerConfig {
	out: string;
	subject: string;
	runs: number;
	repo: string;
	targetDir: string | undefined;
	baseRepo: string | undefined;
	baseOut: string | undefined;
	baseTargetDir: string | undefined;
	baseSubject: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === "object" && value !== null && !Array.isArray(value);
}

function parseMetricEntry(id: string, raw: unknown): ExampleBenchMetricSample {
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

	return {
		unit: raw.unit as MetricUnit,
		class: raw.class as MetricClass,
		label: raw.label,
		value: raw.value,
	};
}

/** Parses one Cargo benchmark example invocation's JSON stdout. */
export function parseExampleBenchOutput(
	stdout: string,
	exampleName = "benchmark",
): ExampleBenchSample {
	const trimmed = stdout.trim();

	if (trimmed.length === 0) {
		throw new Error(`${exampleName} produced empty stdout`);
	}

	let parsed: unknown;

	try {
		parsed = JSON.parse(trimmed);
	} catch (error) {
		throw new Error(
			`failed to parse ${exampleName} JSON output: ${(error as Error).message}`,
		);
	}

	if (!isRecord(parsed) || !isRecord(parsed.metrics)) {
		throw new Error(
			`${exampleName} output must be a JSON object with a metrics map`,
		);
	}

	const metrics: Record<string, ExampleBenchMetricSample> = {};

	for (const [id, raw] of Object.entries(parsed.metrics)) {
		metrics[id] = parseMetricEntry(id, raw);
	}

	if (Object.keys(metrics).length === 0) {
		throw new Error(`${exampleName} output contained no metrics`);
	}

	return { metrics };
}

/** Aggregates one or more example benchmark samples into BenchmarkRun v1. */
export function buildExampleBenchmarkRun(
	options: BuildExampleBenchmarkRunOptions,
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

function normalizePathSegments(rest: string): string[] {
	const parts: string[] = [];

	for (const segment of rest.split("/")) {
		if (!segment || segment === ".") continue;

		if (segment === "..") {
			parts.pop();
		} else {
			parts.push(segment);
		}
	}

	return parts;
}

/** Normalizes relative or POSIX/Windows paths against the current working directory. */
export function resolvePath(path: string): string {
	const isAbsolute = path.startsWith("/") || /^[A-Za-z]:[\\/]/.test(path);
	const combined = isAbsolute ? path : `${Deno.cwd()}/${path}`;
	const normalized = combined.replaceAll("\\", "/");
	const prefixMatch = normalized.match(/^([A-Za-z]:|\/)/);
	const prefix = prefixMatch ? prefixMatch[0] : "";
	const parts = normalizePathSegments(normalized.slice(prefix.length));

	if (prefix === "/") return `/${parts.join("/")}`;

	return prefix ? `${prefix}/${parts.join("/")}` : parts.join("/");
}

function parseArtifactExecutableLine(
	line: string,
	exampleName: string,
): string | undefined {
	const trimmed = line.trim();

	if (!trimmed.startsWith("{")) return undefined;

	let message: {
		reason?: string;
		executable?: unknown;
		target?: { name?: unknown; kind?: unknown };
	};

	try {
		message = JSON.parse(trimmed);
	} catch {
		return undefined;
	}

	const isMatchingExample = message.reason === "compiler-artifact" &&
		typeof message.executable === "string" &&
		message.executable.length > 0 &&
		message.target?.name === exampleName &&
		Array.isArray(message.target.kind) &&
		message.target.kind.includes("example");

	return isMatchingExample ? (message.executable as string) : undefined;
}

function extractExampleExecutable(
	cargoStdout: string,
	exampleName: string,
): string | undefined {
	let found: string | undefined;

	for (const line of cargoStdout.split("\n")) {
		const candidate = parseArtifactExecutableLine(line, exampleName);

		if (candidate) found = candidate;
	}

	return found;
}

function buildBinary(
	spec: CargoExampleSpec,
	repo: string,
	targetDir: string | undefined,
): string {
	const resolvedTargetDir = targetDir ? resolvePath(targetDir) : undefined;
	const env = resolvedTargetDir
		? { ...Deno.env.toObject(), CARGO_TARGET_DIR: resolvedTargetDir }
		: undefined;
	const buildArgs = [
		"build",
		"--release",
		"-p",
		spec.packageName,
		"--example",
		spec.exampleName,
	];

	if (spec.features) {
		buildArgs.push("--features", spec.features);
	}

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
	const artifactPath = extractExampleExecutable(cargoStdout, spec.exampleName);

	if (artifactPath && fileExists(artifactPath)) {
		return artifactPath;
	}

	const ambientTargetDir = Deno.env.get("CARGO_TARGET_DIR");
	const effectiveTargetDir = resolvedTargetDir ??
		(ambientTargetDir ? resolvePath(ambientTargetDir) : `${repo}/target`);
	const suffix = Deno.build.os === "windows" ? ".exe" : "";
	const fallback =
		`${effectiveTargetDir}/release/examples/${spec.exampleName}${suffix}`;

	if (!fileExists(fallback)) {
		fail(`built ${spec.exampleName} binary not found at ${fallback}`);
	}

	return fallback;
}

function stageBinary(
	sourceBinary: string,
	stageDir: string,
	label: string,
): string {
	Deno.mkdirSync(stageDir, { recursive: true });
	const suffix = Deno.build.os === "windows" ? ".exe" : "";
	const destination = `${stageDir}/${label}${suffix}`;
	Deno.copyFileSync(sourceBinary, destination);

	if (Deno.build.os !== "windows") {
		Deno.chmodSync(destination, EXECUTABLE_MODE);
	}

	return destination;
}

function runBinary(binary: string, cwd: string, extraArgs: string[]): string {
	log(`${binary}${extraArgs.length > 0 ? ` ${extraArgs.join(" ")}` : ""}`);
	const output = new Deno.Command(binary, {
		args: extraArgs,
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

function parseRunnerConfig(
	spec: CargoExampleSpec,
	argv: string[],
): RunnerConfig {
	const args: CliArguments = parseArguments(argv);
	const out = requireString(args, "out");
	const subject = optionalString(args, "subject") ?? "head";
	const runs = optionalNumber(args, "runs") ?? spec.defaultRuns ?? DEFAULT_RUNS;
	const repo = resolvePath(optionalString(args, "repo") ?? REPO_ROOT);
	const sharedTargetDir = optionalString(args, "shared-target-dir");

	const targetDir = sharedTargetDir ?? optionalString(args, "target-dir");
	const baseRepoArgument = optionalString(args, "base-repo");
	const baseOut = optionalString(args, "base-out");
	const baseTargetDir = sharedTargetDir ??
		optionalString(args, "base-target-dir");
	const baseSubject = optionalString(args, "base-subject") ?? "base";

	if (!Number.isInteger(runs) || runs < 1) {
		fail(`--runs must be a positive integer, got: ${runs}`);
	}

	if (Boolean(baseRepoArgument) !== Boolean(baseOut)) {
		fail("--base-repo and --base-out must be provided together");
	}

	if (!fileExists(`${repo}/${spec.exampleRelPath}`)) {
		fail(`${repo} does not contain ${spec.exampleRelPath}`);
	}

	return {
		out,
		subject,
		runs,
		repo,
		targetDir,
		baseRepo: baseRepoArgument ? resolvePath(baseRepoArgument) : undefined,
		baseOut,
		baseTargetDir,
		baseSubject,
	};
}

function prepareSides(
	spec: CargoExampleSpec,
	config: RunnerConfig,
	stageDir: string,
): Side[] {
	const sides: Side[] = [];

	// Build base FIRST when sharing a target dir so both sides reuse crates.io
	// artifacts while keeping distinct staged binaries on disk.
	if (config.baseRepo && config.baseOut) {
		const hasBase = fileExists(`${config.baseRepo}/${spec.exampleRelPath}`);

		if (!hasBase) {
			log(
				`${config.baseRepo} predates ${spec.exampleRelPath}; measuring ${config.subject} alone and skipping ${config.baseOut}`,
			);
		} else {
			const builtBase = buildBinary(
				spec,
				config.baseRepo,
				config.baseTargetDir,
			);
			const baseBinary = stageBinary(
				builtBase,
				stageDir,
				`${spec.exampleName}-base`,
			);
			sides.push({
				binary: baseBinary,
				repo: config.baseRepo,
				subject: config.baseSubject,
				out: config.baseOut,
			});
		}
	}

	const builtHead = buildBinary(spec, config.repo, config.targetDir);
	const headBinary = stageBinary(
		builtHead,
		stageDir,
		`${spec.exampleName}-head`,
	);
	sides.unshift({
		binary: headBinary,
		repo: config.repo,
		subject: config.subject,
		out: config.out,
	});

	return sides;
}

function measureOneSide(
	side: Side,
	exampleName: string,
	extraArgs: string[],
	round: number,
	totalRuns: number,
): ExampleBenchSample {
	log(`round ${round + 1}/${totalRuns}: measuring ${side.subject}`);
	const stdout = runBinary(side.binary, side.repo, extraArgs);

	try {
		return parseExampleBenchOutput(stdout, exampleName);
	} catch (error) {
		fail(`${side.subject} round ${round + 1}: ${(error as Error).message}`);
	}
}

function runAlternatingRounds(
	sides: Side[],
	spec: CargoExampleSpec,
	runs: number,
	extraArgs: string[],
): ExampleBenchSample[][] {
	const samplesBySide: ExampleBenchSample[][] = sides.map(() => []);

	for (let round = 0; round < runs; round += 1) {
		const order = sides.map((_, index) => index);

		if (round % 2 === 1) order.reverse();

		for (const index of order) {
			const sample = measureOneSide(
				sides[index],
				spec.exampleName,
				extraArgs,
				round,
				runs,
			);
			samplesBySide[index].push(sample);
		}
	}

	return samplesBySide;
}

function removeStageDir(stageDir: string): void {
	try {
		Deno.removeSync(stageDir, { recursive: true });
	} catch (error) {
		log(`warning: could not remove temp stage dir ${stageDir}: ${error}`);
	}
}

/** Runs a Cargo example benchmark (head alone, or base vs head in alternating rounds). */
export async function runCargoExampleBenchmark(
	spec: CargoExampleSpec,
	argv: string[] = Deno.args,
): Promise<void> {
	const config = parseRunnerConfig(spec, argv);
	const stageDir = Deno.makeTempDirSync({
		prefix: `leptoskit-bench-${spec.exampleName}-`,
	});

	try {
		const sides = prepareSides(spec, config, stageDir);
		const extraArgs = spec.extraArgs
			? spec.extraArgs(config.repo, config.baseRepo)
			: [];
		const samplesBySide = runAlternatingRounds(
			sides,
			spec,
			config.runs,
			extraArgs,
		);

		for (const [index, side] of sides.entries()) {
			const run = buildExampleBenchmarkRun({
				subject: side.subject,
				samples: samplesBySide[index],
			});
			await writeJsonFile(side.out, run);
			log(
				`wrote ${side.out} (${config.runs} ${
					config.runs === 1 ? "run" : "runs"
				}${sides.length > 1 ? ", alternating rounds" : ""})`,
			);
		}
	} finally {
		removeStageDir(stageDir);
	}
}
