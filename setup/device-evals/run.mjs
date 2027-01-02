// Runs small agents against `lk device` and `lk mcp`, and checks on the
// device itself whether each one did what it was asked.
//
//   node setup/device-evals/run.mjs --suite ios --device <udid> --surface cli
//
// `readme.md` beside this file explains the suites, the surfaces, and what a
// machine needs.
import { spawn, spawnSync } from "node:child_process";
import {
	appendFileSync,
	cpSync,
	existsSync,
	mkdirSync,
	readdirSync,
	readFileSync,
	renameSync,
	writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { dirname, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import { agy } from "./agents/agy.mjs";
import { claude } from "./agents/claude.mjs";
import { opencode } from "./agents/opencode.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const AGENTS = { agy, claude, opencode };

const options = {
	suite: "ios",
	surface: "cli",
	agent: "claude",
	model: "claude-haiku-5-5",
	effort: "low",
	device: "",
	remote: "",
	filter: "",
	repeat: "1",
	turns: "60",
	minutes: "10",
	lk: "lk",
	out: "target/device-evals",
	label: "",
	port: "8790",
	host: "",
	app: "",
	browser: "",
	without: "",
};

for (let index = 2; index < process.argv.length; index += 2) {
	const name = process.argv[index].replace(/^--/, "");

	if (!(name in options) || process.argv[index + 1] === undefined) {
		console.error(`unknown or empty option ${process.argv[index]}`);
		console.error(
			`options: ${Object.keys(options).map((key) => `--${key}`).join(" ")}`,
		);
		process.exit(2);
	}

	options[name] = process.argv[index + 1];
}

/** Runs one program and returns its output, without throwing. */
function sh(program, args = [], extra = {}) {
	const done = spawnSync(program, args, {
		encoding: "utf8",
		timeout: 120_000,
		maxBuffer: 64 * 1024 * 1024,
		...extra,
	});

	return {
		ok: done.status === 0,
		out: (done.stdout ?? "").trim(),
		err: (done.stderr ?? done.error?.message ?? "").trim(),
	};
}

/**
 * The page and event server the tasks use. Pages come from `pages/`; whatever
 * a page or an app sends to `/event` is kept, so a check can ask what really
 * happened rather than what the agent said.
 */
function startSite(port) {
	const events = [];
	const types = {
		".html": "text/html",
		".js": "text/javascript",
		".css": "text/css",
	};
	const server = createServer((request, response) => {
		const url = new URL(request.url, `http://127.0.0.1:${port}`);
		response.setHeader("access-control-allow-origin", "*");
		response.setHeader("access-control-allow-headers", "*");
		if (request.method === "OPTIONS") return response.writeHead(204).end();
		if (url.pathname === "/event") {
			let body = "";
			request.on("data", (part) => (body += part));
			request.on("end", () => {
				let data = Object.fromEntries(url.searchParams);
				try {
					if (body) data = { ...data, ...JSON.parse(body) };
				} catch {
					data.body = body;
				}
				events.push({ at: Date.now(), ...data });
				response.writeHead(200, { "content-type": "application/json" }).end(
					"{}",
				);
			});
			return;
		}

		events.push({ at: Date.now(), event: "visit", path: url.pathname });
		const name = url.pathname === "/" ? "/index.html" : url.pathname;
		const file = join(here, "pages", name.replaceAll("..", ""));
		if (!existsSync(file)) return response.writeHead(404).end("not found");
		const type = types[file.slice(file.lastIndexOf("."))] ??
			"application/octet-stream";
		response.writeHead(200, { "content-type": `${type}; charset=utf-8` });
		response.end(readFileSync(file));
	});
	return new Promise((done) => {
		server.listen(
			Number(port),
			"0.0.0.0",
			() => done({ events, stop: () => server.close() }),
		);
	});
}

const loaded = await import(
	pathToFileURL(join(here, "tasks", `${options.suite}.mjs`))
);
const suite = loaded.default;
const site = await startSite(options.port);
const lk = existsSync(options.lk) ? resolve(options.lk) : options.lk;
const stamp = new Date().toISOString().replaceAll(/[:.]/g, "-").slice(0, 19);
const label = options.label ||
	`${options.suite}-${options.surface}-${options.agent}`;
const out = resolve(options.out, `${stamp}-${label}`);
mkdirSync(out, { recursive: true });

/** `sh` for the machine that `lk device remote` knows as `name`. */
function shOn(name) {
	const { out } = sh(lk, ["device", "remote", "list", "--json"]);
	const remote = JSON.parse(out || "[]").find((one) => one.name === name);
	const url = remote && new URL(remote.url);

	if (url?.protocol !== "ssh:") {
		console.error(`lk device remote has no machine ${name} reached with ssh`);
		process.exit(2);
	}

	const destination = url.username
		? `${url.username}@${url.hostname}`
		: url.hostname;
	const port = url.port ? ["-p", url.port] : [];
	const path = remote.path?.length
		? `export PATH='${remote.path.join(":")}':"$PATH"\n`
		: "";
	const quoted = (word) => `'${`${word}`.replaceAll("'", "'\\''")}'`;

	return (program, args = []) =>
		sh("ssh", ["-o", "BatchMode=yes", ...port, destination, "sh", "-s"], {
			input: `${path}exec ${
				[program, ...args].map(quoted).join(" ")
			} < /dev/null\n`,
		});
}

const context = {
	options,
	device: options.device,
	remote: options.remote,
	site: `http://${options.host || suite.host || "127.0.0.1"}:${options.port}`,
	events: site.events,
	sh: options.remote ? shOn(options.remote) : sh,
	sleep,
	/** Apps to leave alone, because someone has their own things open there. */
	without: options.without.split(",").map((app) => app.trim()).filter(Boolean),
	lk: (args) =>
		sh(
			lk,
			options.remote
				? [...args, "--remote", options.remote]
				: [...args, "--local"],
		),
	here,
	/** Where the records of this run go. */
	out,
};

if (options.app && !context.sh("ls", ["-d", options.app]).ok) {
	console.error(`--app takes the path of a built .app or .apk: ${options.app}`);
	process.exit(2);
}

const wanted = options.filter ? new RegExp(options.filter) : undefined;
const tasks = suite.tasks(context).filter((task) =>
	(!wanted || wanted.test(task.id)) && !context.without.includes(task.app)
);
const results = [];

if (suite.before) await suite.before(context);

/** Minutes to wait before a task runs again that the account's limit cut off. */
const PAUSES = [2, 5, 10, 20];
let unfinished = 0;

/**
 * Prepares the device and runs one agent on one task. Returns only `skipped`
 * where the suite can't prepare it, such as an app with someone's own windows.
 */
async function attempt(task, directory) {
	const work = join(directory, "work");
	mkdirSync(work, { recursive: true });
	context.work = work;
	site.events.length = 0;

	if (suite.reset) await suite.reset(context, task);
	try {
		if (task.setup) await task.setup(context);
	} catch (error) {
		return { skipped: error.message };
	}

	const prompt = [suite.preamble(context, task), task.prompt].filter(Boolean)
		.join("\n\n");
	writeFileSync(join(directory, "prompt.txt"), prompt);
	const started = Date.now();
	const run = await AGENTS[options.agent]({
		...options,
		lk,
		guard: suite.guard?.(context),
		prompt,
		work,
		directory,
		spawn,
	});

	return { run, seconds: Math.round((Date.now() - started) / 1000) };
}

rounds: for (const task of tasks) {
	for (let round = 1; round <= Number(options.repeat); round += 1) {
		const name = Number(options.repeat) > 1 ? `${task.id}.${round}` : task.id;
		const directory = join(out, name);
		let { run, seconds, skipped } = await attempt(task, directory);

		if (skipped) {
			unfinished += 1;
			console.log(`SKIP ${name.padEnd(34)} ${skipped}`);

			continue;
		}

		// An agent that its account cut off says nothing about LeptosKit. Too
		// many sessions at once passes; a spent allowance doesn't.
		for (const pause of PAUSES) {
			if (run.metrics.limited !== "concurrents") break;
			console.log(
				`WAIT ${name.padEnd(34)} ${pause} minutes: too many sessions at once`,
			);
			await sleep(pause * 60_000);
			renameSync(directory, `${directory}.cut-off-${Date.now()}`);
			({ run, seconds } = await attempt(task, directory));
		}

		if (run.metrics.limited) {
			unfinished = tasks.length * Number(options.repeat) - results.length;

			console.log(
				`STOP ${name}: the account's limit (${run.metrics.limited}); ${unfinished} runs left out`,
			);
			break rounds;
		}

		if (run.metrics.escaped) {
			console.log(
				`STOP ${name}: the agent used ${run.metrics.escaped}, which it wasn't given`,
			);
			unfinished = tasks.length * Number(options.repeat) - results.length;
			break rounds;
		}

		// Emulators crash at times. What an agent does without one says nothing.
		if (!suite.attached(context)) {
			console.log(`STOP ${name}: ${context.device} is gone`);
			unfinished = tasks.length * Number(options.repeat) - results.length;
			break rounds;
		}

		let verdict;
		try {
			verdict = await task.check(context, run.answer ?? "");
		} catch (error) {
			verdict = { pass: false, why: `check failed: ${error.message}` };
		}
		const result = {
			task: name,
			app: task.app,
			skill: task.skill,
			pass: verdict.pass === true,
			why: verdict.why ?? "",
			seconds,
			...run.metrics,
			answer: (run.answer ?? "").slice(0, 600),
		};
		results.push(result);
		appendFileSync(join(out, "results.jsonl"), `${JSON.stringify(result)}\n`);

		console.log(
			`${result.pass ? "PASS" : "FAIL"} ${name.padEnd(34)} ${
				String(seconds).padStart(4)
			}s ` +
				`${String(result.calls ?? 0).padStart(3)} calls ${
					String(result.errors ?? 0).padStart(3)
				} errors` +
				`${result.pass ? "" : `  ${result.why}`}`,
		);
	}
}

if (suite.after) await suite.after(context);
site.stop();

const passed = results.filter((result) => result.pass).length;
const total = (key) =>
	results.reduce((sum, result) => sum + (result[key] ?? 0), 0);
const summary = {
	label,
	suite: options.suite,
	surface: options.surface,
	agent: options.agent,
	model: options.model,
	effort: options.effort,
	passed,
	of: results.length,
	unfinished,
	calls: total("calls"),
	errors: total("errors"),
	...(options.surface === "unaided" ? { found: total("found") } : {}),
	seconds: total("seconds"),
	cost: Number(total("cost").toFixed(4)),
};
writeFileSync(join(out, "summary.json"), JSON.stringify(summary, null, "\t"));
console.log(JSON.stringify(summary));
console.log(out);
process.exit(0);
