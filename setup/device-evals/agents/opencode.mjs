// Runs one task with OpenCode and reads its JSON events.
import { spawnSync } from "node:child_process";
import {
	cpSync,
	createWriteStream,
	existsSync,
	mkdirSync,
	writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { command, shellWith } from "./shell.mjs";

/** Shell commands an agent may use beside `lk` to read and shape its output. */
const SHELL = [
	"lk",
	"leptoskit",
	"cat",
	"head",
	"tail",
	"grep",
	"jq",
	"sed",
	"sort",
	"wc",
	"ls",
	"sleep",
	"echo",
	"printf",
	"mkdir",
	"cd",
	"pwd",
	"which",
];

/** OpenCode 2 has other names for its settings and a server in the background. */
const isSecond = (environment) =>
	/^2\./.test(
		spawnSync("opencode", ["--version"], { env: environment, encoding: "utf8" })
			.stdout.trim().replace(/^\D*/, ""),
	);

/** What the agent may do, as OpenCode 1 and OpenCode 2 want it written. */
function settingsFor(surface, lk, second, guard) {
	const server = {
		type: "local",
		command: [...command(lk, guard), "mcp", "serve"],
	};
	const isMcp = surface === "mcp";
	const $schema = "https://opencode.ai/config.json";

	if (second) {
		const rule = (action, resource, effect) => ({ action, resource, effect });
		const allowed = isMcp ? [rule("leptoskit_*", "*", "allow")] : [
			// Matches the command without arguments too.
			...SHELL.map((name) => rule("shell", `${name} *`, "allow")),
			...["read", "edit", "skill"].map((action) => rule(action, "*", "allow")),
		];
		return {
			$schema,
			permissions: [rule("*", "*", "deny"), ...allowed],
			...(isMcp ? { mcp: { servers: { leptoskit: server } } } : {}),
		};
	}

	if (isMcp) {
		return {
			$schema,
			permission: { "*": "deny", "leptoskit_*": "allow" },
			mcp: { leptoskit: { ...server, enabled: true } },
		};
	}
	const bash = Object.fromEntries(
		SHELL.flatMap((name) => [[name, "allow"], [`${name} *`, "allow"]]),
	);
	return {
		$schema,
		permission: {
			"*": "deny",
			bash: { "*": "deny", ...bash },
			read: "allow",
			edit: "allow",
			skill: "allow",
		},
	};
}

/**
 * Stops before the agent starts unless OpenCode itself says that it read the
 * limits: an agent without them has the whole machine.
 */
function refuseWithoutLimits(environment, work, settings) {
	const ask = (...args) => {
		const shown = spawnSync("opencode", args, {
			cwd: work,
			env: environment,
			encoding: "utf8",
			timeout: 60_000,
		});
		try {
			return JSON.parse(shown.stdout.slice(shown.stdout.search(/[{[]/)));
		} catch {
			return undefined;
		}
	};
	let reported;
	let limited;

	if (settings.permissions) {
		const same = (one) => (other) =>
			["action", "resource", "effect"].every((key) => one[key] === other[key]);
		const [everything] = settings.permissions;
		reported = ask("debug", "agents", "--standalone")?.find((agent) =>
			agent.id === "build"
		)?.permissions;
		// The last rule that fits counts, so nothing but the limits themselves may
		// follow the one that denies everything.
		const last = reported?.findLastIndex(same(everything)) ?? -1;
		limited = last >= 0 &&
			reported.slice(last + 1).every((one) =>
				one.effect === "deny" || settings.permissions.some(same(one))
			);
	} else {
		reported = ask("debug", "config")?.permission;
		const shell = settings.permission.bash
			? reported?.bash?.["*"]
			: (reported?.bash ?? "deny");
		limited = reported?.["*"] === "deny" && shell === "deny";
	}

	if (!limited) {
		throw new Error(
			`OpenCode didn't take the tool limits; it reports ${
				JSON.stringify(reported)
			}`,
		);
	}
}

export function opencode(
	{
		surface,
		model,
		effort,
		minutes,
		lk,
		guard,
		prompt,
		work,
		directory,
		spawn,
	},
) {
	const programs = shellWith(lk, directory, guard);
	const environment = { ...process.env, ...programs.environment };
	const second = isSecond(environment);
	const config = settingsFor(surface, lk, second, guard);

	if (surface !== "mcp") spawnSync(lk, ["skill", "install"], { cwd: work });

	// A project of its own, so OpenCode doesn't look for one further up.
	spawnSync("git", ["init", "-q"], { cwd: work });
	writeFileSync(
		join(work, "opencode.json"),
		JSON.stringify(config, null, "\t"),
	);
	// The person's own instructions and plugins stay out of the run; their
	// sign-in is in OpenCode's data directory and is still found.
	const settings = join(directory, "config");
	mkdirSync(settings, { recursive: true });
	// `lk` keeps its remotes in the same place.
	const remotes = join(
		environment.XDG_CONFIG_HOME || join(homedir(), ".config"),
		"leptoskit",
	);
	if (existsSync(remotes)) {
		cpSync(remotes, join(settings, "leptoskit"), { recursive: true });
	}
	const args = [
		"run",
		"--format",
		"json",
		...(second
			? ["--standalone", "--model", `${model}#${effort}`]
			: ["--model", model, "--variant", effort]),
		prompt,
	];
	Object.assign(environment, {
		XDG_CONFIG_HOME: settings,
		OPENCODE_CONFIG: join(work, "opencode.json"),
		// OpenCode takes its project from here, not from the working directory.
		PWD: work,
		// The one shell that reads `BASH_ENV`, and so finds the `lk` under test.
		SHELL: "/bin/bash",
	});
	refuseWithoutLimits(environment, work, config);

	return new Promise((done) => {
		const child = spawn("opencode", args, {
			cwd: work,
			env: environment,
			stdio: ["ignore", "pipe", "pipe"],
		});
		const log = createWriteStream(join(directory, "transcript.jsonl"));
		const metrics = {
			calls: 0,
			errors: 0,
			turns: 0,
			cost: 0,
			tokens: 0,
			denied: 0,
			timeout: false,
		};
		const texts = [];
		let ranLk = false;
		let rest = "";
		const read = (line) => {
			if (!line.trim()) return;
			let event;
			try {
				event = JSON.parse(line);
			} catch {
				return;
			}
			if (event.type === "tool_use") {
				metrics.calls += 1;
				ranLk ||= /\blk\b/.test(event.part?.state?.input?.command ?? "");
				if (
					surface === "mcp" && !event.part?.tool?.startsWith("leptoskit_") &&
					event.part?.state?.status !== "error"
				) {
					metrics.escaped = event.part?.tool ?? "unknown";
					child.kill("SIGTERM");
				}
				if (event.part?.state?.status === "error") metrics.errors += 1;
			}
			if (event.type === "text" && event.part?.text) {
				texts.push(event.part.text);
			}
			if (event.type === "step_finish") {
				metrics.turns += 1;
				metrics.cost += event.part?.cost ?? 0;
				metrics.tokens += event.part?.tokens?.output ?? 0;
			}
		};
		child.stdout.on("data", (chunk) => {
			log.write(chunk);
			rest += chunk;
			const lines = rest.split("\n");
			rest = lines.pop();
			lines.forEach(read);
		});
		child.stderr.on("data", (chunk) => log.write(chunk));
		const timer = setTimeout(() => {
			metrics.timeout = true;
			child.kill("SIGTERM");
		}, Number(minutes) * 60_000);
		child.on("close", () => {
			clearTimeout(timer);
			read(rest);
			log.end();
			if (surface !== "mcp" && ranLk && !programs.used()) {
				metrics.escaped = "another lk";
			}
			if (surface === "unaided") metrics.found = programs.controlled();
			done({ answer: texts.at(-1) ?? "", metrics });
		});
	});
}
