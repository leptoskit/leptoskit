// The screen benchmark in the browser: the native guest's screens (ticker,
// 1,000 cards, and a 10,000-item virtual list) built for the web with the
// leptos DOM renderer, and measured in headless Chromium.
//
// It answers the browser half of "did this change make leptoskit's own
// components slower": the same `Element` builders, Tailwind resolution, and
// virtual list as on a device, rendered through `leptoskit_native::web`.
// Every scenario checks the DOM it expects, and the feed checks that every
// step and every frame of a fling shows an item wherever one belongs.
//
// Usage (one build):
//   deno run -A benchmarks/scripts/screen_web.ts --out head.json [--subject head]
//
// Comparing two checkouts, measured in alternating rounds on one browser:
//   deno run -A benchmarks/scripts/screen_web.ts --out head.json --subject head \
//     --base-repo <base checkout> --base-out base.json [--runs 7]
//
// Builds need the wasm32 target, `wasm-bindgen` 0.2.129 (`--wasm-bindgen` or
// `WASM_BINDGEN`), and binaryen's `wasm-opt` on PATH. Both sides load this
// checkout's page glue, so a change to the glue cannot read as a change in
// the framework.

import { existsSync } from "node:fs";
import { resolve } from "node:path";
import { brotliCompressSync } from "node:zlib";

import { launchBrowser, type Page } from "./cdp.ts";
import {
	aggregate,
	type BenchmarkRun,
	type CliArguments,
	emptyMetric,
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
import { serveStatic } from "./serve.ts";

const PACKAGE = "leptoskit_bench_screen";
const GLUE_DIR = `${REPO_ROOT}/benchmarks/native/screen/web`;
/** The viewport the native bench lays the screens out in. */
const VIEWPORT = { width: 390, height: 844 };
/** Ticker frames per sample. */
const TICKS = 30;
/** Scroll steps per motion per sample. */
const STEPS = 60;
/** Frames per fling sample. */
const FLING_FRAMES = 120;

/** The release settings `leptoskit build --release` gives a web client. */
const RELEASE_PROFILE = {
	CARGO_PROFILE_RELEASE_OPT_LEVEL: "z",
	CARGO_PROFILE_RELEASE_LTO: "true",
	CARGO_PROFILE_RELEASE_CODEGEN_UNITS: "1",
	CARGO_PROFILE_RELEASE_DEBUG: "0",
};

/** The flags `leptoskit build --release` passes `wasm-opt`. */
const WASM_OPT = [
	"-Oz",
	"--enable-bulk-memory",
	"--enable-nontrapping-float-to-int",
	"--enable-sign-ext",
	"--enable-mutable-globals",
	"--enable-reference-types",
	"--enable-multivalue",
	"--strip-producers",
	"--low-memory-unused",
];

function run(
	command: string[],
	options: { cwd?: string; env?: Record<string, string> } = {},
): void {
	log(command.join(" "));
	const output = new Deno.Command(command[0], {
		args: command.slice(1),
		cwd: options.cwd,
		env: options.env,
		stdout: "inherit",
		stderr: "inherit",
	}).outputSync();

	if (!output.success) fail(`command failed: ${command.join(" ")}`);
}

/** Builds the web screens in `repo` into `dist`; returns false when `repo` has none. */
function build(
	repo: string,
	targetDir: string,
	dist: string,
	wasmBindgen: string,
): boolean {
	const manifest = `${repo}/benchmarks/native/screen/Cargo.toml`;

	if (
		!existsSync(manifest) ||
		!Deno.readTextFileSync(manifest).includes("web =")
	) {
		return false;
	}

	const manifestText = Deno.readTextFileSync(manifest);
	const staticTailwind = manifestText.includes("static-tailwind =");
	const features = staticTailwind ? "web,static-tailwind" : "web";

	run(
		[
			"cargo",
			"build",
			"--release",
			"--locked",
			"--target",
			"wasm32-unknown-unknown",
			"--package",
			PACKAGE,
			"--no-default-features",
			"--features",
			features,
		],
		{
			cwd: repo,
			env: {
				...Deno.env.toObject(),
				...RELEASE_PROFILE,
				CARGO_TARGET_DIR: targetDir,
			},
		},
	);
	Deno.mkdirSync(`${dist}/pkg`, { recursive: true });
	run([
		wasmBindgen,
		"--target",
		"web",
		"--no-typescript",
		"--out-dir",
		`${dist}/pkg`,
		`${targetDir}/wasm32-unknown-unknown/release/${PACKAGE}.wasm`,
	]);
	const wasm = `${dist}/pkg/${PACKAGE}_bg.wasm`;
	run(["wasm-opt", ...WASM_OPT, wasm, "-o", wasm]);

	for (const file of ["index.html", "screen.js"]) {
		Deno.copyFileSync(`${GLUE_DIR}/${file}`, `${dist}/${file}`);
	}

	if (staticTailwind) {
		const extract = new Deno.Command("cargo", {
			args: [
				"run",
				"--locked",
				"-p",
				"leptoskit_native",
				"--example",
				"extract_tailwind",
				"--",
				`${repo}/benchmarks/native/screen/src`,
			],
			cwd: repo,
			env: {
				...Deno.env.toObject(),
				CARGO_TARGET_DIR: targetDir,
			},
			stdout: "piped",
			stderr: "inherit",
		}).outputSync();
		if (!extract.success) {
			fail("failed to extract static tailwind stylesheet for screen_web");
		}
		Deno.writeFileSync(`${dist}/pkg/leptoskit-tailwind.css`, extract.stdout);
		const indexPath = `${dist}/index.html`;
		const html = Deno.readTextFileSync(indexPath).replace(
			"</head>",
			'\t\t<link rel="stylesheet" href="./pkg/leptoskit-tailwind.css" />\n\t</head>',
		);
		Deno.writeTextFileSync(indexPath, html);
	}

	return true;
}

type Metrics = Record<
	string,
	{ unit: MetricUnit; class: MetricClass; label: string; values: number[] }
>;

function metric(
	metrics: Metrics,
	id: string,
	unit: MetricUnit,
	metricClass: MetricClass,
	label: string,
	value: number,
): void {
	metrics[id] ??= emptyMetric(unit, metricClass, label);
	metrics[id].values.push(value);
}

interface Steps {
	mean: number;
	worst: number;
	blanks: number;
	firstBlank: string | null;
}

interface Fling {
	blanks: number;
	firstBlank: string | null;
	p50: number;
	p95: number;
}

const MOTIONS: [string, string][] = [
	["drag", "dragged at 1.5 px/ms"],
	["fling", "flung at 8,000 px/s"],
	["jump", "jumped to unrelated offsets"],
];

/** One fresh page load of one build, every scenario in order. */
async function sample(
	page: Page,
	url: string,
	metrics: Metrics,
	notes: Set<string>,
): Promise<void> {
	await page.setViewport(VIEWPORT.width, VIEWPORT.height);
	await page.navigate(`${url}/index.html`);
	await page.evaluate("window.__screen.ready");
	metric(
		metrics,
		"web.transfer",
		"bytes",
		"bytes",
		"bytes transferred for the screens, compressed as served",
		page.networkBytes(),
	);

	const cards = await page.evaluate<
		{ create: number; mark: number; clear: number }
	>("window.__screen.cards()");
	metric(
		metrics,
		"web.cards-create-1000",
		"ms",
		"duration",
		"create 1,000 cards (2,000 labels)",
		cards.create,
	);
	metric(
		metrics,
		"web.cards-mark-1000",
		"ms",
		"duration",
		"mark every tenth of 1,000 cards",
		cards.mark,
	);
	metric(
		metrics,
		"web.cards-clear-1000",
		"ms",
		"duration",
		"clear 1,000 cards",
		cards.clear,
	);

	const tick = await page.evaluate<number>(`window.__screen.ticker(${TICKS})`);
	metric(
		metrics,
		"web.ticker-frame",
		"ms",
		"latency",
		"one ticker frame: 300 labels rewritten",
		tick,
	);

	const mount = await page.evaluate<number>("window.__screen.showFeed()");
	metric(
		metrics,
		"web.feed-mount",
		"ms",
		"duration",
		"show a 10,000-item virtual list",
		mount,
	);

	for (const [motion, label] of MOTIONS) {
		const steps = await page.evaluate<Steps>(
			`window.__screen.scrollSteps(${JSON.stringify(motion)}, ${STEPS})`,
		);
		metric(
			metrics,
			`web.feed-${motion}-step`,
			"ms",
			"latency",
			`one scroll step of the 10,000-item feed, ${label}`,
			steps.mean,
		);
		metric(
			metrics,
			`web.feed-${motion}-worst-step`,
			"ms",
			"tail",
			`the slowest of ${STEPS} scroll steps, ${label}`,
			steps.worst,
		);
		metric(
			metrics,
			`web.feed-${motion}-blank-steps`,
			"count",
			"gate",
			`scroll steps that left blank space in the viewport, ${label}`,
			steps.blanks,
		);

		if (steps.firstBlank) notes.add(`feed ${motion}: ${steps.firstBlank}`);
	}

	// A fling the overscan must absorb (8,000 px/s at 60 Hz) gates; a flick
	// three times faster records how far past it the list holds up.
	for (
		const [name, perFrame, metricClass, label] of [
			["fling", 133, "gate", "flung at 8,000 px/s"],
			["flick", 333, "count", "flicked at 20,000 px/s"],
		] as const
	) {
		const fling = await page.evaluate<Fling>(
			`window.__screen.fling(${perFrame}, ${FLING_FRAMES})`,
		);
		metric(
			metrics,
			`web.feed-${name}-blank-frames`,
			"count",
			metricClass,
			`frames with blank space in the viewport, ${label}, the app a frame behind`,
			fling.blanks,
		);

		if (fling.firstBlank) {
			notes.add(`feed ${name} frames: ${fling.firstBlank}`);
		}
	}

	const errors = page.pageErrors();

	if (errors.length > 0) {
		fail(`the page reported errors:\n${errors.join("\n")}`);
	}
}

interface Side {
	subject: string;
	dist: string;
	out: string;
}

async function measure(sides: Side[], runs: number): Promise<void> {
	const browser = await launchBrowser();
	const servers = sides.map((side) => serveStatic(side.dist));
	const collected = sides.map(() => ({
		metrics: {} as Metrics,
		notes: new Set<string>(),
	}));

	try {
		// One unrecorded load per build absorbs the browser's own warm-up.
		for (let round = -1; round < runs; round += 1) {
			const order = round % 2 === 0
				? sides.map((_, index) => index)
				: sides.map((_, index) => index).reverse();

			for (const index of order) {
				const page = await browser.newPage();
				const scratch = { metrics: {} as Metrics, notes: new Set<string>() };

				try {
					await sample(
						page,
						servers[index].url,
						scratch.metrics,
						scratch.notes,
					);
				} finally {
					await page.close();
				}

				if (round < 0) continue;

				for (const [id, value] of Object.entries(scratch.metrics)) {
					collected[index].metrics[id] ??= { ...value, values: [] };
					collected[index].metrics[id].values.push(...value.values);
				}

				for (const note of scratch.notes) collected[index].notes.add(note);
			}

			log(`round ${round + 1}/${runs} done`);
		}
	} finally {
		await Promise.all(servers.map((server) => server.close()));
		await browser.close();
	}

	for (const [index, side] of sides.entries()) {
		recordArtifactSizes(side.dist, collected[index].metrics);
		const run: BenchmarkRun = {
			...aggregate({
				subject: side.subject,
				environment: {
					browser: "headless Chromium",
					platform: `${Deno.build.os} ${Deno.build.arch}`,
					cpus: navigator.hardwareConcurrency ?? null,
				},
				runs,
				metrics: collected[index].metrics,
			}),
			notes: [...collected[index].notes],
		};
		await Deno.writeTextFile(side.out, JSON.stringify(run, null, "\t") + "\n");
		log(`wrote ${side.out}`);
	}
}

/** Records exact raw and brotli sizes of the built wasm and JS glue artifacts. */
function recordArtifactSizes(dist: string, metrics: Metrics): void {
	const wasmBytes = Deno.readFileSync(`${dist}/pkg/${PACKAGE}_bg.wasm`);
	const jsBytes = Deno.readFileSync(`${dist}/pkg/${PACKAGE}.js`);
	metric(
		metrics,
		"web.wasm.raw",
		"bytes",
		"bytes",
		"web screen wasm, raw",
		wasmBytes.byteLength,
	);
	metric(
		metrics,
		"web.wasm.brotli",
		"bytes",
		"bytes",
		"web screen wasm, brotli",
		brotliCompressSync(wasmBytes).byteLength,
	);
	metric(
		metrics,
		"web.js.raw",
		"bytes",
		"bytes",
		"web screen js glue, raw",
		jsBytes.byteLength,
	);
	metric(
		metrics,
		"web.js.brotli",
		"bytes",
		"bytes",
		"web screen js glue, brotli",
		brotliCompressSync(jsBytes).byteLength,
	);
	const cssPath = `${dist}/pkg/leptoskit-tailwind.css`;
	if (existsSync(cssPath)) {
		const cssBytes = Deno.readFileSync(cssPath);
		metric(
			metrics,
			"web.css.raw",
			"bytes",
			"bytes",
			"web screen static tailwind css, raw",
			cssBytes.byteLength,
		);
		metric(
			metrics,
			"web.css.brotli",
			"bytes",
			"bytes",
			"web screen static tailwind css, brotli",
			brotliCompressSync(cssBytes).byteLength,
		);
	}
}

async function main(): Promise<void> {
	const args: CliArguments = parseArguments(Deno.args);
	const out = requireString(args, "out");
	const subject = optionalString(args, "subject") ?? "web";
	const runs = optionalNumber(args, "runs") ?? 7;
	const wasmBindgen = optionalString(args, "wasm-bindgen") ??
		Deno.env.get("WASM_BINDGEN") ?? "wasm-bindgen";
	const scratch = optionalString(args, "work-dir") ??
		await Deno.makeTempDir({ prefix: "leptoskit-screen-web-" });
	const repo = resolve(optionalString(args, "repo") ?? REPO_ROOT);
	const sides: Side[] = [];

	const headDist = `${scratch}/head`;

	if (
		!build(
			repo,
			resolve(
				optionalString(args, "target-dir") ?? `${REPO_ROOT}/target/screen-web`,
			),
			headDist,
			wasmBindgen,
		)
	) {
		fail(`${repo} has no web build of the screen benchmark`);
	}

	sides.push({ subject, dist: headDist, out });
	const baseRepoArgument = optionalString(args, "base-repo");
	const baseRepo = baseRepoArgument ? resolve(baseRepoArgument) : undefined;

	if (baseRepo) {
		const baseDist = `${scratch}/base`;
		const baseOut = requireString(args, "base-out");

		if (
			build(
				baseRepo,
				resolve(
					optionalString(args, "base-target-dir") ??
						`${REPO_ROOT}/target/screen-web-base`,
				),
				baseDist,
				wasmBindgen,
			)
		) {
			sides.push({
				subject: optionalString(args, "base-subject") ?? "base",
				dist: baseDist,
				out: baseOut,
			});
		} else {
			log(`${baseRepo} predates the web screens; measuring head alone`);
		}
	}

	await measure(sides, runs);
}

await main();
