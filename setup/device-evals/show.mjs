// Prints what an agent did in one task: every call, the start of every
// result, and its reply.
//
//   node setup/device-evals/show.mjs <run directory>/<task> [characters]
import { readFileSync } from "node:fs";
import { join } from "node:path";

const [directory, limit = "700"] = process.argv.slice(2);
const cut = (
	text,
) => (text.length > Number(limit)
	? `${text.slice(0, Number(limit))} … (${text.length} characters)`
	: text);
const words = (content) =>
	typeof content === "string" ? content : (content ?? []).map((
		part,
	) => (part.type === "text" ? part.text : `[${part.type}]`)).join("\n");

console.log(readFileSync(join(directory, "prompt.txt"), "utf8"));
for (
	const line of readFileSync(join(directory, "transcript.jsonl"), "utf8").split(
		"\n",
	)
) {
	let event;
	try {
		event = JSON.parse(line);
	} catch {
		continue;
	}
	// Claude Code.
	for (const part of event.message?.content ?? []) {
		if (part.type === "text") console.log(`\n· ${part.text}`);
		if (part.type === "tool_use") {
			console.log(
				`\n→ ${part.name} ${part.input.command ?? JSON.stringify(part.input)}`,
			);
		}
		if (part.type === "tool_result") {
			console.log(`${part.is_error ? "✗" : "←"} ${cut(words(part.content))}`);
		}
	}
	// OpenCode.
	if (event.type === "text") console.log(`\n· ${event.part.text}`);
	if (event.type === "tool_use") {
		const { tool, state } = event.part;
		console.log(
			`\n→ ${tool} ${state.input?.command ?? JSON.stringify(state.input)}`,
		);
		console.log(
			`${state.status === "error" ? "✗" : "←"} ${
				cut(String(state.output ?? state.error ?? ""))
			}`,
		);
	}
	// Antigravity (`agy --output-format stream-json`).
	if (event.event === "step_update" && event.step_update) {
		showAgyStep(event.step_update);
	}
}

function showAgyStep(step) {
	if (step.step_type === "agent_response" && step.text_delta) {
		process.stdout.write(step.text_delta);
	}

	if (
		step.step_type !== "tool" ||
		(step.state !== "DONE" && step.state !== "ERROR")
	) {
		return;
	}

	const info = step.tool_info ?? {};
	const params = info.parameters ?? {};
	const label = step.tool_name ?? info.name;
	const detail = params.CommandLine ?? JSON.stringify(params);
	const prefix = step.state === "ERROR" ? "✗" : "←";
	const body = cut(String(info.output ?? info.error?.message ?? ""));

	console.log(`\n→ ${label} ${detail}`);
	console.log(`${prefix} ${body}`);
}
