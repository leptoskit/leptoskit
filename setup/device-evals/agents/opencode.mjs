// Runs one task with OpenCode and reads its JSON events.
import { spawnSync } from "node:child_process";
import { createWriteStream, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export function opencode({ surface, model, effort, minutes, lk, prompt, work, directory, spawn }) {
	const shell = Object.fromEntries(
		["lk", "leptoskit", "cat", "head", "tail", "grep", "jq", "sed", "sort", "wc", "ls", "sleep", "echo", "printf", "mkdir", "cd", "pwd", "which"].flatMap((name) => [
			[name, "allow"],
			[`${name} *`, "allow"],
		]),
	);
	const config = {
		$schema: "https://opencode.ai/config.json",
		permission: { "*": "deny", bash: { "*": "deny", ...shell }, read: "allow", edit: "allow", skill: "allow" },
	};

	if (surface === "mcp") {
		config.mcp = { leptoskit: { type: "local", command: [lk, "mcp", "serve"], enabled: true } };
		config.permission = { "*": "deny", "leptoskit_*": "allow" };
	} else {
		spawnSync(lk, ["skill", "install"], { cwd: work });
	}

	// A project of its own, so OpenCode doesn't look for one further up.
	spawnSync("git", ["init", "-q"], { cwd: work });
	writeFileSync(join(work, "opencode.json"), JSON.stringify(config, null, "\t"));
	// The person's own instructions and plugins stay out of the run; their
	// sign-in is in OpenCode's data directory and is still found.
	const settings = join(directory, "config");
	mkdirSync(settings, { recursive: true });
	const args = ["run", "--format", "json", "--model", model, "--variant", effort, prompt];

	return new Promise((done) => {
		const child = spawn("opencode", args, {
			cwd: work,
			env: { ...process.env, PATH: `${join(lk, "..")}:${process.env.PATH}`, XDG_CONFIG_HOME: settings },
			stdio: ["ignore", "pipe", "pipe"],
		});
		const log = createWriteStream(join(directory, "transcript.jsonl"));
		const metrics = { calls: 0, errors: 0, turns: 0, cost: 0, tokens: 0, denied: 0, timeout: false };
		const texts = [];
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
				if (event.part?.state?.status === "error") metrics.errors += 1;
			}
			if (event.type === "text" && event.part?.text) texts.push(event.part.text);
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
			done({ answer: texts.at(-1) ?? "", metrics });
		});
	});
}
