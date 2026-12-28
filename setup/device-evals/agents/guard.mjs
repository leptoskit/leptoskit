// Stands between an agent and `lk` on a computer that people use too, and lets
// it control only the apps that a suite names.
//
//   node guard.mjs <lk> '{"kind":"macos","apps":["TextEdit"],"site":"http://…"}' <arguments of lk>
//
// Without a `site`, no link may be opened: it would go to the person's browser.
import { spawn, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";

const [lk, rules, ...args] = process.argv.slice(2);
const { kind, apps, site } = JSON.parse(rules);
const known = new Set(apps.map((app) => app.toLowerCase()));

/** Why a target or a step isn't allowed, or nothing. */
function refusal(value, key = "") {
	if (Array.isArray(value)) {
		return value.map((one) => refusal(one, key)).find(Boolean);
	}

	if (value && typeof value === "object") {
		const { application, ...rest } = value;
		const app = application?.value ?? application;

		return (app === undefined ? undefined : refusal(app, "identifier")) ??
			Object.entries(rest).map(([name, inner]) => refusal(inner, name))
				.find(Boolean);
	}

	const text = `${value}`;

	const isBad = {
		kind: () => text.replaceAll("-", "_") !== kind,
		device: () => text !== "" && text !== "host",
		remote: () => true,
		identifier: () => !known.has(text.toLowerCase()),
		url: () => !site || !text.startsWith(site),
		// Spotlight opens anything.
		key: () => /(cmd|command|meta)\+space/i.test(text),
	}[key];

	return isBad?.() ? `${key} ${text}` : undefined;
}

const deny = (what) =>
	`${what} is out of bounds here: only ${
		apps.join(", ")
	} may be controlled, on this machine`;

/** The same rules for what stands on the command line. */
function refusedArguments() {
	const [group, command = "", ...rest] = args;

	if (group !== "device") return undefined;

	const flags = {
		"--app": "identifier",
		"--device": "device",
		"--kind": "kind",
		"--remote": "remote",
		"--url": "url",
	};
	const named = [];
	const plain = [];

	for (let index = 0; index < rest.length; index += 1) {
		const [flag, inline] = rest[index].split(/=(.*)/s);

		if (flags[flag]) {
			named.push([flags[flag], inline ?? rest[index += 1] ?? ""]);
		} else if (!rest[index].startsWith("-")) {
			plain.push(rest[index]);
		}
	}

	const own = /^(open|start|stop)([-_]app)?$/.test(command)
		? "identifier"
		: /^open[-_]url$/.test(command)
		? "url"
		: /^press[-_]key$/.test(command)
		? "key"
		: undefined;

	if (own) named.push(...plain.map((word) => [own, word]));

	return named.map(([key, value]) => refusal(value, key)).find(Boolean);
}

/** What a line or a file says, or nothing where `lk` has to say what is wrong. */
function parsed(text) {
	try {
		return JSON.parse(text);
	} catch {
		// `lk` says it better.
		return undefined;
	}
}

/** Passes on what the agent asks of the MCP server, but for what is refused. */
function serve() {
	const server = spawn(lk, args, { stdio: ["pipe", "inherit", "inherit"] });
	const lines = createInterface({ input: process.stdin });

	lines.on("line", (line) => {
		const message = parsed(line);
		const refused = message?.method === "tools/call" &&
			refusal(message.params?.arguments);

		if (!refused) return server.stdin.write(`${line}\n`);

		const result = {
			isError: true,
			content: [{ type: "text", text: deny(refused) }],
		};
		process.stdout.write(
			`${JSON.stringify({ jsonrpc: "2.0", id: message.id, result })}\n`,
		);
	});
	lines.on("close", () => server.stdin.end());
	server.on("exit", (code) => process.exit(code ?? 1));
}

/** Runs one command, unless it or the document it reads is refused. */
function run() {
	let refused = refusedArguments();
	let input;

	if (!refused && args[0] === "device" && args[1] === "run") {
		const file = args.slice(2).find((word) => word.endsWith(".json"));
		input = readFileSync(file ?? 0, "utf8");
		refused = refusal(parsed(input) ?? []);
	}

	if (refused) {
		console.error(`error: ${deny(refused)}`);
		process.exit(2);
	}

	const done = spawnSync(lk, args, {
		stdio: [input === undefined ? "inherit" : "pipe", "inherit", "inherit"],
		input,
	});
	process.exit(done.status ?? 1);
}

if (args[0] === "mcp") {
	serve();
} else {
	run();
}
