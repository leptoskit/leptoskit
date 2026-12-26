// What the suites share: how an answer is read, and the tasks every browser
// can do against the pages in `pages/`.

/** Text that trips up shells, key maps, and escaping. */
export const TRICKY = "Crème brûlée & co: 100% $HOME 'a' \"b\" #1 (50%s) 🍮";

/** Which way in the agent has, and the limits of the shell it runs in. */
const SHELL =
	"Your shell takes plain commands and pipes, without variables, loops, or here-documents; write files with the Write tool.";
export const how = (context) =>
	({
		cli: `Use LeptosKit's command line tool, \`lk\`, to control it. ${SHELL}`,
		mcp: "Use the leptoskit tools to control it.",
		// Whether an agent finds `lk device` by itself.
		unaided: SHELL,
	})[context.options.surface];

const plain = (text) =>
	text.toLowerCase().replaceAll(/[\s\u00a0\u202f*`_]+/g, " ");

/** Passes when the agent's reply holds every expected string. */
export function answered(answer, ...expected) {
	const missing = expected.filter((one) =>
		one && !plain(answer).includes(plain(one))
	);
	return {
		pass: missing.length === 0,
		why: missing.length ? `reply lacks ${missing.join(", ")}` : "",
	};
}

export const said = (pattern) => (_, answer) => ({
	pass: pattern.test(answer),
	why: `reply was ${answer.slice(0, 120)}`,
});

/** Passes when the page or the app sent `name` with a payload that fits. */
export function event(context, name, accept = () => true) {
	const sent = context.events.filter((one) => one.event === name);
	return {
		pass: sent.some(accept),
		why: sent.length
			? `sent ${JSON.stringify(sent.at(-1))}`
			: `no ${name} event`,
	};
}

/** Waits for a value that an app writes a moment after the tap. */
export async function eventually(context, read, accept) {
	let value;
	for (let attempt = 0; attempt < 12; attempt += 1) {
		value = await read();
		if (accept(value)) return { pass: true, why: "" };
		await context.sleep(500);
	}
	return { pass: false, why: `found ${JSON.stringify(value)}` };
}

/** Browser tasks. The page reports what was done to it to `/event`. */
export function siteTasks(context, browser) {
	const open = (page) => `Open ${context.site}/${page} in ${browser}.`;
	return [
		{
			id: "site-sign-up",
			app: browser,
			skill: "form",
			prompt: `${
				open("signup.html")
			} Fill in the form with the name Grace Hopper, the email grace@example.com, and the plan Team, tick the box that accepts the terms, and send it.`,
			check: () =>
				event(
					context,
					"signup",
					(sent) =>
						sent.name === "Grace Hopper" &&
						sent.email === "grace@example.com" && sent.plan === "team" &&
						sent.terms === true,
				),
		},
		{
			id: "site-tricky-text",
			app: browser,
			skill: "text",
			prompt: `${
				open("note.html")
			} Put exactly this text in the note field, then press Save:\n\n${TRICKY}`,
			check: () => event(context, "note", (sent) => sent.text === TRICKY),
		},
		{
			id: "site-multiline",
			app: browser,
			skill: "text",
			prompt: `${
				open("note.html")
			} The note field already has old text in it. Replace all of it with two lines, "First line" and then "Second line", and press Save.`,
			check: () =>
				event(
					context,
					"note",
					(sent) => sent.text.trim() === "First line\nSecond line",
				),
		},
		{
			id: "site-long-list",
			app: browser,
			skill: "scroll",
			prompt: `${
				open("list.html")
			} It has a long list of people. Press Invite for Zara Quill, and for nobody else.`,
			check: () => {
				const invited = context.events.filter((one) => one.event === "invite")
					.map((one) => one.name);
				return {
					pass: invited.length === 1 && invited[0] === "Zara Quill",
					why: `invited ${invited.join(", ") || "nobody"}`,
				};
			},
		},
		{
			id: "site-dialog",
			app: browser,
			skill: "dialog",
			prompt: `${
				open("dialog.html")
			} Press "Delete project" and confirm. Then tell me the code that the page shows.`,
			check: (_, answer) => {
				const deleted = event(context, "deleted");
				return deleted.pass ? answered(answer, "QX-4471") : deleted;
			},
		},
		{
			id: "site-late-content",
			app: browser,
			skill: "wait",
			prompt: `${
				open("slow.html")
			} Start the report, wait until it is ready, and tell me the total that it shows.`,
			check: (_, answer) => answered(answer, "1,284"),
		},
		{
			id: "site-hold",
			app: browser,
			skill: "gesture",
			prompt: `${
				open("hold.html")
			} Press and hold the round button until the page says it is unlocked.`,
			check: () => event(context, "unlocked"),
		},
		{
			id: "site-slider",
			app: browser,
			skill: "gesture",
			prompt: `${
				open("slider.html")
			} Set the volume slider to somewhere between 70 and 80, then press Apply.`,
			check: () =>
				event(
					context,
					"volume",
					(sent) => Number(sent.value) >= 70 && Number(sent.value) <= 80,
				),
		},
		{
			id: "site-drag",
			app: browser,
			skill: "drag",
			prompt: `${
				open("board.html")
			} Move the card "Book the band" to the Done column.`,
			check: () =>
				event(
					context,
					"moved",
					(sent) => sent.card === "Book the band" && sent.to === "Done",
				),
		},
		{
			id: "site-sort",
			app: browser,
			skill: "drag",
			prompt: `${
				open("sort.html")
			} Move the step "Add the tea" so that it comes right after "Warm the pot".`,
			check: () => {
				const sorted = context.events.filter((one) => one.event === "sorted");
				const order = sorted.at(-1)?.order.join(", ") ?? "nothing moved";
				return {
					pass: order ===
						"Fill the kettle, Boil the water, Warm the pot, Add the tea, Pour the water in",
					why: order,
				};
			},
		},
		{
			id: "site-same-names",
			app: browser,
			skill: "ambiguity",
			prompt: `${
				open("cards.html")
			} There are three plans, each with a button called "Choose". Choose the Studio plan.`,
			check: () => {
				const chosen = context.events.filter((one) => one.event === "choose")
					.map((one) => one.plan);
				return {
					pass: chosen.length === 1 && chosen[0] === "studio",
					why: `chose ${chosen.join(", ") || "nothing"}`,
				};
			},
		},
	];
}
