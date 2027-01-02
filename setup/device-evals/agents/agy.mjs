// Runs one task with Antigravity (`agy`) in print mode and reads its NDJSON
// event stream. Tool access is enforced through a workspace `PreToolUse` hook.
import { spawnSync } from "node:child_process";
import {
	chmodSync,
	createWriteStream,
	mkdirSync,
	writeFileSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { command, shellWith } from "./shell.mjs";

/** Shell commands an agent may use beside `lk` to read and shape its output. */
const SHELL = [
	"lk",
	"leptoskit",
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

const EFFORT_SUFFIX = /-(none|low|medium|high|xhigh|max)$/;
const HOOK_TIMEOUT_SECONDS = 10;
const MS_PER_MINUTE = 60_000;

const HOOK_BODY = `
const ALLOWED_SHELL = new Set(CONFIG.shell);
const FILE_TOOLS = new Set(["read_file", "write_file", "edit_file", "list_dir"]);

function deny(reason) {
	process.stdout.write(JSON.stringify({ decision: "deny", reason }) + "\\n");
}

function allow() {
	process.stdout.write(JSON.stringify({ decision: "allow" }) + "\\n");
}

function insideWork(target) {
	if (typeof target !== "string" || !target) return false;
	const full = resolve(CONFIG.work, target);
	return full === CONFIG.work || full.startsWith(CONFIG.work + "/");
}

function splitSegments(line) {
	const segments = [];
	let current = "";
	let quote = "";
	for (let i = 0; i < line.length; i += 1) {
		const ch = line[i];
		if (quote) {
			if (ch === "\\\\" && quote === '"' && i + 1 < line.length) {
				current += ch + line[++i];
				continue;
			}
			if (ch === quote) quote = "";
			current += ch;
			continue;
		}
		if (ch === "'" || ch === '"') {
			quote = ch;
			current += ch;
			continue;
		}
		if (ch === ";" || ch === "\\n") {
			segments.push(current);
			current = "";
			continue;
		}
		if (ch === "|" || ch === "&") {
			if (line[i + 1] === ch) i += 1;
			segments.push(current);
			current = "";
			continue;
		}
		current += ch;
	}
	segments.push(current);
	return segments;
}

function allowedCommand(line) {
	if (typeof line !== "string" || !line.trim()) return false;
	if (/[\\\`]/.test(line) || line.includes("$(") || line.includes("<(") || line.includes(">(")) {
		return false;
	}
	return splitSegments(line)
		.map((part) => part.trim())
		.filter(Boolean)
		.every((segment) => {
			const words = segment.split(/\\s+/);
			let index = 0;
			while (index < words.length && /^[A-Za-z_][A-Za-z0-9_]*=/.test(words[index])) {
				index += 1;
			}
			const program = words[index] ?? "";
			const base = program.replace(/^.*\\//, "");
			return ALLOWED_SHELL.has(base);
		});
}

function isLeptoskitMcp(name, args) {
	if (name.startsWith("mcp_leptoskit_") || name.startsWith("leptoskit_")) return true;
	if (name === "call_mcp_tool") {
		const server = args?.ServerName ?? args?.server_name ?? args?.server ?? "";
		return server === "leptoskit" || server === "leptoskit_leptoskit";
	}
	if (name === "read_file") {
		const target = args?.Path ?? args?.path ?? "";
		return typeof target === "string" && /(?:^|\\/)mcp\\/leptoskit(?:_leptoskit)?\\/[^/]+$/.test(target);
	}
	return false;
}

const payload = JSON.parse(readFileSync(0, "utf8"));
const name = payload.toolCall?.name ?? "";
const args = payload.toolCall?.args ?? {};

if (CONFIG.surface === "mcp") {
	if (isLeptoskitMcp(name, args)) allow();
	else deny(\`tool \${name} is not allowed in MCP eval mode\`);
	process.exit(0);
}
if (name === "run_command") {
	if (allowedCommand(args.CommandLine ?? "")) allow();
	else deny(\`command not in allowlist: \${args.CommandLine ?? ""}\`);
	process.exit(0);
}
if (FILE_TOOLS.has(name)) {
	const path = args.Path ?? args.DirectoryPath ?? args.path ?? "";
	if (!CONFIG.guard || insideWork(path)) allow();
	else deny(\`path outside work directory: \${path}\`);
	process.exit(0);
}
deny(\`tool \${name} is not allowed in device eval mode\`);
`;

/** Writes the `PreToolUse` hook script that limits what the agent may run. */
function writeHook(directory, work, surface, guard) {
	const script = join(directory, "agy-hook.mjs");
	const config = JSON.stringify({
		surface,
		work: resolve(work),
		guard: Boolean(guard),
		shell: guard ? READING : SHELL,
	});
	const header = [
		"#!/usr/bin/env node",
		'import { readFileSync } from "node:fs";',
		'import { resolve } from "node:path";',
		`const CONFIG = ${config};`,
	].join("\n");

	writeFileSync(script, `${header}\n${HOOK_BODY}`);
	chmodSync(script, 0o755);

	const agentsDir = join(work, ".agents");
	const hooksConfig = {
		"device-eval-guard": {
			PreToolUse: [
				{
					matcher: ".*",
					hooks: [
						{
							type: "command",
							command: `${process.execPath} ${script}`,
							timeout: HOOK_TIMEOUT_SECONDS,
						},
					],
				},
			],
		},
	};

	mkdirSync(agentsDir, { recursive: true });
	writeFileSync(
		join(agentsDir, "hooks.json"),
		JSON.stringify(hooksConfig, null, "\t"),
	);
}

function isLeptoskitTool(name, params) {
	if (name.startsWith("mcp_leptoskit_") || name.startsWith("leptoskit_")) {
		return true;
	}

	if (name === "call_mcp_tool") {
		const server = params?.ServerName ?? params?.server_name ??
			params?.server ?? "";

		return server === "leptoskit" || server === "leptoskit_leptoskit";
	}

	if (name === "read_file") {
		const target = params?.Path ?? params?.path ?? "";

		return typeof target === "string" &&
			/(?:^|\/)mcp\/leptoskit(?:_leptoskit)?\/[^/]+$/.test(target);
	}

	return false;
}

function configureWorkspace(work, surface, lk, guard) {
	// A git repository of its own keeps Antigravity from walking higher up
	// into the leptoskit repository for rules or skills.
	spawnSync("git", ["init", "-q"], { cwd: work });

	if (surface !== "mcp") {
		spawnSync(lk, ["skill", "install"], { cwd: work });
		return;
	}

	const pluginDir = join(work, ".agents", "plugins", "leptoskit");
	const [program, ...before] = command(lk, guard);
	const mcpConfig = {
		mcpServers: {
			leptoskit: {
				command: program,
				args: [...before, "mcp", "serve"],
			},
		},
	};

	mkdirSync(pluginDir, { recursive: true });
	writeFileSync(
		join(pluginDir, "plugin.json"),
		JSON.stringify({ name: "leptoskit" }, null, "\t"),
	);
	writeFileSync(
		join(pluginDir, "mcp_config.json"),
		JSON.stringify(mcpConfig, null, "\t"),
	);
}

function recordToolStep(step, state, surface, child) {
	if (
		step?.step_type !== "tool" ||
		(step.state !== "DONE" && step.state !== "ERROR") ||
		state.seenTools.has(step.step_index)
	) {
		return;
	}

	state.seenTools.add(step.step_index);
	state.metrics.calls += 1;
	const toolName = step.tool_name ?? step.tool_info?.name ?? "";
	const params = step.tool_info?.parameters ?? {};

	if (toolName === "run_command") {
		state.ranLk ||= /\b(lk|leptoskit)\b/.test(params.CommandLine ?? "");
	}

	if (step.state === "ERROR") {
		state.metrics.errors += 1;
		const message = step.tool_info?.error?.message ?? "";

		if (message.includes("denied by pre-tool hook")) {
			state.metrics.denied += 1;
		}

		return;
	}

	if (surface === "mcp" && !isLeptoskitTool(toolName, params)) {
		state.metrics.escaped = toolName || "unknown";
		child.kill("SIGTERM");
	}
}

function recordResultEvent(res, state) {
	state.answer = res.response ?? "";
	state.metrics.turns = res.num_turns ?? 0;
	state.metrics.tokens = res.usage?.output_tokens ?? 0;
	const errText = `${res.error ?? ""} ${res.finished_reason ?? ""}`;

	if (/quota|rate.?limit|resource_exhausted/i.test(errText)) {
		state.metrics.limited = "quota";
	}
}

function parseEventLine(line, state, surface, child) {
	if (!line.trim()) {
		return;
	}

	let event;

	try {
		event = JSON.parse(line);
	} catch {
		// Ignore non-JSON log lines interleaved on agy stdout.
		return;
	}

	if (event.event === "step_update") {
		recordToolStep(event.step_update, state, surface, child);
	}

	if (event.event === "result" && event.result) {
		recordResultEvent(event.result, state);
	}
}

export function agy(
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
	configureWorkspace(work, surface, lk, guard);
	writeHook(directory, work, surface, guard);

	const shell = shellWith(lk, directory, guard);
	const environment = { ...process.env, ...shell.environment };
	const args = [
		"--no-server",
		"--dangerously-skip-permissions",
		"--output-format",
		"stream-json",
		"--model",
		model,
	];

	if (effort && !EFFORT_SUFFIX.test(model)) {
		args.push("--effort", effort);
	}

	args.push(`--print=${prompt}`);

	return new Promise((done) => {
		const child = spawn("agy", args, {
			cwd: work,
			env: environment,
			stdio: ["ignore", "pipe", "pipe"],
		});
		const log = createWriteStream(join(directory, "transcript.jsonl"));
		const state = {
			answer: "",
			ranLk: false,
			seenTools: new Set(),
			metrics: {
				calls: 0,
				errors: 0,
				turns: 0,
				cost: 0,
				tokens: 0,
				denied: 0,
				timeout: false,
			},
		};
		let rest = "";

		child.stdout.on("data", (chunk) => {
			log.write(chunk);
			rest += chunk;
			const lines = rest.split("\n");
			rest = lines.pop();
			lines.forEach((line) => parseEventLine(line, state, surface, child));
		});
		child.stderr.on("data", (chunk) => log.write(chunk));

		const timer = setTimeout(() => {
			state.metrics.timeout = true;
			child.kill("SIGTERM");
		}, Number(minutes) * MS_PER_MINUTE);

		child.on("close", () => {
			clearTimeout(timer);
			parseEventLine(rest, state, surface, child);
			log.end();

			if (surface !== "mcp" && state.ranLk && !shell.used()) {
				state.metrics.escaped = "another lk";
			}

			if (surface === "unaided") {
				state.metrics.found = shell.controlled();
			}

			done({ answer: state.answer, metrics: state.metrics });
		});
	});
}
