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
}
