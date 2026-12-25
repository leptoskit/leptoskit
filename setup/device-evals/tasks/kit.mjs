// The app in `app/`, made with LeptosKit: the same screens on both phones, and
// what was done to them is read from their own text.
import { answered, eventually, TRICKY } from "./shared.mjs";

/** Everything the app shows, also what is scrolled away. */
function shown(context) {
	const { out } = context.lk([
		"device",
		"source",
		"--device",
		context.device,
	]);
	let text = out;
	try {
		text = JSON.parse(out).steps.map((step) => step.value ?? "").join("\n");
	} catch {
		// An error is text of its own.
	}
	return text.replaceAll("&quot;", '"').replaceAll("&apos;", "'")
		.replaceAll("&lt;", "<").replaceAll("&gt;", ">")
		.replaceAll(
			/&#(x?)([0-9a-f]+);/gi,
			(_, hex, code) =>
				String.fromCodePoint(Number.parseInt(code, hex ? 16 : 10)),
		)
		.replaceAll("&amp;", "&");
}

const shows = (context, accept) =>
	eventually(context, () => shown(context), accept)
		.then(({ pass, why }) => ({
			pass,
			why: pass
				? ""
				: why.match(/(Ordered|Saved|Count|Nothing saved)[^\\]*/)?.[0] ??
					why.slice(0, 200),
		}));

export function kitTasks(context) {
	const app = "Trail Maps";
	return [
		{
			id: "kit-counter",
			app,
			skill: "buttons",
			prompt:
				`Open the ${app} app, press "Add one" on its first page until the count is 3, and stop there.`,
			check: () => shows(context, (text) => text.includes("Count: 3")),
		},
		{
			id: "kit-order",
			app,
			skill: "form",
			prompt:
				`In the ${app} app, order a map on the Order page: for Grace Hopper, email grace@example.com, delivery date 2027-02-03, size Large, by courier, wrapped as a gift, with text updates on, a donation of about 35 percent, and the note "Ring twice". Confirm the order.`,
			check: () =>
				shows(
					context,
					(text) =>
						/Ordered: Grace Hopper \| grace@example\.com \| 2027-02-03 \| large \| courier \| gift \| texts \| 3[1-9]% \| Ring twice/
							.test(text),
				),
		},
		{
			id: "kit-order-go-back",
			app,
			skill: "dialog",
			prompt:
				`In the ${app} app, enter the name Alan Turing on the Order page and press "Place order", but don't place it: go back at the question that comes up. Then tell me what the question warns about.`,
			check: (_, answer) => {
				const text = shown(context);
				if (text.includes("Ordered:")) {
					return { pass: false, why: "the order was placed" };
				}
				if (text.includes("Yes, place it")) {
					return { pass: false, why: "the question is still open" };
				}
				return answered(answer, "return");
			},
		},
		{
			id: "kit-tricky-note",
			app,
			skill: "text",
			prompt:
				`In the ${app} app, put exactly this text in the Notes field of the Order page, then place the order and confirm it:\n\n${TRICKY}`,
			check: () => shows(context, (text) => text.includes(`| ${TRICKY}`)),
		},
		{
			id: "kit-save-two",
			app,
			skill: "scroll",
			prompt:
				`In the ${app} app, save the trips "Glacier Paddle" and "Island Ride" on the Trips page, and no others.`,
			check: () =>
				shows(context, (text) => {
					const saved = text.match(/Saved: ([\w ,]+)/)?.[1] ?? "";
					return saved.split(", ").sort().join() ===
						"Glacier Paddle,Island Ride";
				}),
		},
		{
			id: "kit-hold-to-remove",
			app,
			skill: "gesture",
			prompt:
				`In the ${app} app, remove the trip "Canyon Climb" from the Trips page.`,
			check: () =>
				shows(
					context,
					(text) =>
						text.includes("39 trips.") && !text.includes("Canyon Climb"),
				),
		},
		{
			id: "kit-filter",
			app,
			skill: "search",
			prompt:
				`In the ${app} app, use the filter on the Trips page to find the trips with "loop" in their name, and tell me how many there are.`,
			check: (_, answer) => {
				const count = answered(answer, "8");
				return count.pass || /\beight\b/i.test(answer)
					? { pass: true, why: "" }
					: count;
			},
		},
	];
}
