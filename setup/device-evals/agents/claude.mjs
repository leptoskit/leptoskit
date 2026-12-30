// Runs one task with Claude Code in print mode and reads its event stream.
import { spawnSync } from "node:child_process";
import { createWriteStream, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { command, shellWith } from "./shell.mjs";

/** Shell commands an agent may use beside `lk` to read and shape its output. */
const SHELL = [
	"cat",
	"head",
	"tail",
	"grep",
	"rg",
	"jq",
	"sed",
	"awk",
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
	"true",
];
/** The ones that only read, for a computer that a person uses too. */
const READING = SHELL.filter((name) =>
	!["awk", "cd", "mkdir", "rg", "sed", "sort"].includes(name)
);

export function claude(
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
	const args = [
		"-p",
		prompt,
		"--model",
		model,
		"--effort",
		effort,
		"--output-format",
		"stream-json",
		"--verbose",
		"--no-session-persistence",
		"--strict-mcp-config",
	];

	if (surface === "mcp") {
		const config = join(directory, "mcp.json");
		const [program, ...before] = command(lk, guard);
		writeFileSync(
			config,
			JSON.stringify({
				mcpServers: {
					leptoskit: { command: program, args: [...before, "mcp", "serve"] },
				},
			}),
		);
		// Images returned by the screenshot tool arrive inline, so no file tool
		// is needed.
		args.push(
			"--mcp-config",
			config,
			"--tools",
			"",
			"--allowedTools",
			"mcp__leptoskit",
			"--setting-sources",
			"",
		);
	} else {
		// The agent meets the CLI the way it does in a project: through the
		// skill `lk skill install` writes, and `lk --help`.
		mkdirSync(join(work, ".claude"), { recursive: true });
		spawnSync(lk, ["skill", "install"], { cwd: work });

		args.push(
			"--tools",
			"Bash,Read,Write,Skill",
			"--allowedTools",
			[
				"Bash(lk *)",
				"Bash(leptoskit *)",
				...(guard ? ["Read(./**)", "Write(./**)"] : ["Read", "Write"]),
				"Skill",
				...(guard ? READING : SHELL).map((name) => `Bash(${name} *)`),
				"Bash(pwd)",
				"Bash(ls)",
			].join(","),
			"--setting-sources",
			"project",
		);
	}

	const shell = shellWith(lk, directory, guard);
	const environment = { ...process.env, ...shell.environment };

	for (const name of Object.keys(environment)) {
		if (name.startsWith("CLAUDE_CODE_") || name === "CLAUDECODE") {
			delete environment[name];
		}
	}

	return new Promise((done) => {
		const child = spawn("claude", args, {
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
		let answer = "";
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
			if (
				event.type === "rate_limit_event" &&
				event.rate_limit_info?.status === "rejected"
			) {
				metrics.limited = event.rate_limit_info.rateLimitType ?? "unknown";
			}
			if (event.error === "rate_limit") metrics.limited ??= "unknown";
			for (const part of event.message?.content ?? []) {
				if (part.type === "tool_use") {
					metrics.calls += 1;
					ranLk ||= /\blk\b/.test(part.input?.command ?? "");
				}
				if (part.type === "tool_result" && part.is_error) metrics.errors += 1;
			}
			if (event.type === "result") {
				answer = event.result ?? "";
				metrics.turns = event.num_turns ?? 0;
				metrics.cost = event.total_cost_usd ?? 0;
				metrics.denied = event.permission_denials?.length ?? 0;
				metrics.tokens = event.usage?.output_tokens ?? 0;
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
			if (surface !== "mcp" && ranLk && !shell.used()) {
				metrics.escaped = "another lk";
			}
			if (surface === "unaided") metrics.found = shell.controlled();
			done({ answer, metrics });
		});
	});
}
