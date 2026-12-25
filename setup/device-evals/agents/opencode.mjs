// Runs one task with OpenCode and reads its JSON events.
import { spawnSync } from "node:child_process";
import { createWriteStream, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { shellWith } from "./shell.mjs";

/**
 * Stops before the agent starts unless OpenCode itself says that it read the
 * limits: an agent without them has the whole machine.
 */
function refuseWithoutLimits(environment, work, surface) {
	const shown = spawnSync("opencode", ["debug", "config"], {
		cwd: work,
		env: environment,
		encoding: "utf8",
		timeout: 60_000,
	});
	let permission;
	try {
		permission =
			JSON.parse(shown.stdout.slice(shown.stdout.indexOf("{"))).permission;
	} catch {
		permission = undefined;
	}
	const shell = surface === "mcp"
		? (permission?.bash ?? "deny")
		: permission?.bash?.["*"];
	if (permission?.["*"] !== "deny" || shell !== "deny") {
		throw new Error(
			`OpenCode didn't take the tool limits; it reports ${
				JSON.stringify(permission)
			} ${shown.stderr ?? ""}`,
		);
	}
}

export function opencode(
	{ surface, model, effort, minutes, lk, prompt, work, directory, spawn },
) {
	const shell = Object.fromEntries(
		[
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
		].flatMap((name) => [
			[name, "allow"],
			[`${name} *`, "allow"],
		]),
	);
	const config = {
		$schema: "https://opencode.ai/config.json",
		permission: {
			"*": "deny",
			bash: { "*": "deny", ...shell },
			read: "allow",
			edit: "allow",
			skill: "allow",
		},
	};

	if (surface === "mcp") {
		config.mcp = {
			leptoskit: {
				type: "local",
				command: [lk, "mcp", "serve"],
				enabled: true,
			},
		};
		config.permission = { "*": "deny", "leptoskit_*": "allow" };
	} else {
		spawnSync(lk, ["skill", "install"], { cwd: work });
	}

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
	const args = [
		"run",
		"--format",
		"json",
		"--model",
		model,
		"--variant",
		effort,
		prompt,
	];
	const programs = shellWith(lk, directory);
	const environment = {
		...process.env,
		...programs.environment,
		XDG_CONFIG_HOME: settings,
		OPENCODE_CONFIG: join(work, "opencode.json"),
		// OpenCode takes its project from here, not from the working directory.
		PWD: work,
	};
	refuseWithoutLimits(environment, work, surface);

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
			if (surface === "cli" && ranLk && !programs.used()) {
				metrics.escaped = "another lk";
			}
			done({ answer: texts.at(-1) ?? "", metrics });
		});
	});
}
