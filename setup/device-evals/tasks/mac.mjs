// The Mac itself. People use it too, so the tasks stay in a folder of their own
// and in apps that hold nothing of a person's, and `guard` keeps agents there.
import {
	existsSync,
	mkdirSync,
	readdirSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { basename, extname, join } from "node:path";
import { answered, eventually, how, siteTasks, TRICKY } from "./shared.mjs";

/** Outside of the home directory, where macOS would ask before an app reads. */
const FOLDER = "/Users/Shared/lk-evals";
const APPS = {
	Calculator: "com.apple.calculator",
	Chess: "com.apple.Chess",
	Dictionary: "com.apple.Dictionary",
	Finder: "com.apple.finder",
	Preview: "com.apple.Preview",
	Safari: "com.apple.Safari",
	"System Settings": "com.apple.systempreferences",
	TextEdit: "com.apple.TextEdit",
};

const inFolder = (name) => join(FOLDER, name);
const read = (name) =>
	existsSync(inFolder(name)) ? readFileSync(inFolder(name), "utf8") : "";
/** Processes of an app that are this person's, by their number. */
const running = (context, app) =>
	context.sh("/usr/bin/pgrep", ["-x", app]).out.split("\n").filter(Boolean);
const allowed = (context) =>
	Object.keys(APPS).filter((app) => !context.without.includes(app));
/** Finder always runs, and never quits here. */
const quittable = (context) =>
	allowed(context).filter((app) => app !== "Finder");
/** The processes that this suite started, which are the only ones it stops. */
const started = new Set();
/** Whether the windows of Finder, or all of Safari, are from this suite. */
let inFinder = false;
let inSafari = false;

/**
 * The documents that nobody saved in an app, such as a game of chess. The app
 * opens them again the next time.
 */
function unsaved(app) {
	const folder = join(
		homedir(),
		"Library/Containers",
		APPS[app],
		"Data/Library/Autosave Information",
	);

	return existsSync(folder)
		? readdirSync(folder).map((name) => join(folder, name))
		: [];
}

/** How Calculator looked before the suite, which is how it leaves it. */
let calculator = "";
const calculatorMode = (context, ...mode) =>
	context.sh("/usr/bin/defaults", [
		mode.length ? "write" : "read",
		APPS.Calculator,
		"CalculatorMode",
		...mode,
	]).out.trim();

/** Refuses an app that a person has open. */
function mustBeClosed(context, app) {
	if (running(context, app).length) {
		throw new Error(`${app} is open already, and not from this suite`);
	}
}

/** The titles of an app's windows. */
const windows = (context, app) =>
	[...shown(context, app).matchAll(/^(?:@e\d+ )?window "(.*?)"/gm)]
		.map(([, title]) => title);

/**
 * Opens a file or a folder, without the windows of last time. An agent sees
 * all windows of the app, so there can't be one with a person's own things.
 */
async function open(context, app, ...files) {
	const refuse = (titles) => {
		if (titles.length) {
			throw new Error(`${app} has ${titles.length} window(s) of someone's own`);
		}
	};

	if (app === "Finder") {
		refuse(windows(context, app));
		inFinder = true;
	} else {
		mustBeClosed(context, app);

		if (unsaved(app).some((path) => !path.endsWith(".plist"))) {
			throw new Error(`${app} has something that someone hasn't saved`);
		}
	}

	context.sh("/usr/bin/open", ["-F", "-a", app, ...files]);
	await context.sleep(2000);

	if (app !== "Finder") {
		running(context, app).forEach((one) => started.add(one));
	}

	if (files.length) {
		// A title can be without the file's extension, or say more after it.
		const own = files.map((file) => basename(file, extname(file)));
		refuse(
			windows(context, app).filter((title) =>
				!own.some((name) => title.startsWith(name))
			),
		);
	}
}

const isLocked = (context) =>
	/ScreenIsLocked<\/key>\s*<true\/>/.test(
		context.sh("/usr/sbin/ioreg", ["-n", "Root", "-d1", "-a"]).out,
	);
/** Seconds since anyone moved the mouse or pressed a key. */
const idle = (context) =>
	Number(
		context.sh("/usr/sbin/ioreg", ["-r", "-d1", "-c", "IOHIDSystem"]).out
			.match(/"HIDIdleTime" = (\d+)/)?.[1] ?? 0,
	) / 1e9;

/**
 * Waits while a person is at the Mac: until nothing was touched for two
 * minutes, and the screen is unlocked.
 */
async function untouched(context) {
	const pause = 5;
	await context.sleep(pause * 1000);
	let told = false;

	while (idle(context) < (told ? 120 : pause) || isLocked(context)) {
		if (!told) console.log("WAIT someone is using the Mac, or it is locked");
		told = true;
		await context.sleep(pause * 1000);
	}
}

const control = (context, app, ...words) =>
	context.lk(["device", ...words, "--kind", "macos", "--app", APPS[app]]).out;
/** What an app shows, as LeptosKit reads it. */
const shown = (context, app) => control(context, app, "snapshot");
const shows = (context, app, accept) =>
	eventually(context, () => shown(context, app), accept).then((
		{ pass, why },
	) => ({ pass, why: why.slice(0, 300) }));
const plain = (context, name) =>
	existsSync(inFolder(name))
		? context.sh("/usr/bin/textutil", [
			"-convert",
			"txt",
			"-stdout",
			inFolder(name),
		]).out
		: "";
const saved = (context, name, accept) =>
	eventually(context, () => plain(context, name), accept);
/** A property of an image, such as its width. */
const image = (context, name, property) =>
	context.sh("/usr/bin/sips", ["-g", property, inFolder(name)]).out.split(": ")
		.at(-1);

/** A document of one word on each page. */
function pdf(words) {
	const objects = [
		"<< /Type /Catalog /Pages 2 0 R >>",
		`<< /Type /Pages /Count ${words.length} /Kids [${
			words.map((_, index) => `${4 + index * 2} 0 R`).join(" ")
		}] >>`,
		"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
		...words.flatMap((word, index) => {
			const text = `BT /F1 48 Tf 72 400 Td (${word}) Tj ET`;
			return [
				`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents ${
					5 + index * 2
				} 0 R >>`,
				`<< /Length ${text.length} >>\nstream\n${text}\nendstream`,
			];
		}),
	];
	let file = "%PDF-1.4\n";
	const places = objects.map((object, index) => {
		const place = file.length;
		file += `${index + 1} 0 obj\n${object}\nendobj\n`;
		return `${String(place).padStart(10, "0")} 00000 n \n`;
	});
	const table = file.length;

	return `${file}xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${
		places.join("")
	}trailer\n<< /Size ${
		objects.length + 1
	} /Root 1 0 R >>\nstartxref\n${table}\n%%EOF\n`;
}

/** What `guard` and the agent's own rules allow. */
const ownFiles =
	"You can read and write files, such as screenshots, only in the folder that you start in.";

/** A picture that is twice as wide as it is high. */
const drawWide = (context) =>
	context.sh("/usr/bin/sips", [
		"-s",
		"format",
		"png",
		"-z",
		"200",
		"400",
		"/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericFolderIcon.icns",
		"--out",
		inFolder("wide.png"),
	]);

const inItsApp =
	"Do it in the app itself, as a person at the Mac would, and not with shell commands on the files.";

export default {
	host: "127.0.0.1",
	guard: (context) => ({
		kind: "macos",
		apps: allowed(context).flatMap((app) => [app, APPS[app]]),
		site: context.without.includes("Safari") ? undefined : `${context.site}/`,
	}),
	preamble: (context) =>
		`You control this Mac and the apps on it (target kind macos). ${
			how(context)
		} ${inItsApp} ${
			context.options.surface === "cli" ? `${ownFiles} ` : ""
		}Use only the apps that the task names, and change nothing else. Reply with one short sentence that says what you did or found.`,
	async before(context) {
		if (context.remote) throw new Error("the Mac suite runs on the Mac itself");

		calculator = calculatorMode(context);
	},
	attached: () => true,
	async reset(context) {
		await untouched(context);

		if (inSafari) {
			running(context, "Safari").forEach((one) => started.add(one));
			inSafari = false;
		}

		for (const app of quittable(context)) {
			const own = running(context, app).filter((one) => started.has(one));

			own.forEach((one) => context.sh("/bin/kill", [one]));
			await eventually(
				context,
				() => running(context, app).filter((one) => own.includes(one)).join(),
				(rest) => !rest,
			);

			if (own.length && unsaved(app).length) {
				// The app started without any, so these are from its task. They are
				// kept, in case someone used the app in the meantime.
				const folder = join(context.out, "unsaved", `${app}-${Date.now()}`);
				mkdirSync(folder, { recursive: true });
				context.sh("/bin/mv", [...unsaved(app), folder]);
			}
		}

		for (let tries = 0; inFinder && tries < 5; tries += 1) {
			inFinder = windows(context, "Finder").length > 0;

			if (inFinder) control(context, "Finder", "press-key", "cmd+w");
		}

		inFinder = false;
		started.clear();
		rmSync(FOLDER, { recursive: true, force: true });
		mkdirSync(FOLDER, { recursive: true });
		await context.sleep(500);
	},
	async after(context) {
		await this.reset(context);
		if (calculator) calculatorMode(context, calculator);
		rmSync(FOLDER, { recursive: true, force: true });
	},
	tasks: (context) => [
		{
			id: "textedit-write",
			app: "TextEdit",
			skill: "text",
			prompt:
				'The document letter.txt is open in TextEdit. Replace all of its text with "Dear Ada, the meeting moved to Friday at 14:30." and save it.',
			setup: () => {
				writeFileSync(inFolder("letter.txt"), "Old text that has to go.\n");
				return open(context, "TextEdit", inFolder("letter.txt"));
			},
			check: () =>
				eventually(
					context,
					() => read("letter.txt").trim(),
					(text) => text === "Dear Ada, the meeting moved to Friday at 14:30.",
				),
		},
		{
			id: "textedit-tricky-text",
			app: "TextEdit",
			skill: "text",
			prompt:
				`The empty document note.txt is open in TextEdit. Put exactly this text in it and save it:\n\n${TRICKY}`,
			setup: () => {
				writeFileSync(inFolder("note.txt"), "");
				return open(context, "TextEdit", inFolder("note.txt"));
			},
			check: () =>
				eventually(
					context,
					() => read("note.txt").trim(),
					(text) => text === TRICKY,
				),
		},
		{
			id: "textedit-replace",
			app: "TextEdit",
			skill: "menu",
			prompt:
				'The document plan.txt is open in TextEdit. Change every "Monday" in it to "Tuesday", leave the rest as it is, and save it.',
			setup: () => {
				writeFileSync(
					inFolder("plan.txt"),
					"Monday: call the venue.\nWednesday: send the invitations.\nNext Monday: order the food.\nThe Monday after: rehearse.\n",
				);
				return open(context, "TextEdit", inFolder("plan.txt"));
			},
			check: () =>
				eventually(
					context,
					() => read("plan.txt").trim(),
					(text) =>
						text ===
							"Tuesday: call the venue.\nWednesday: send the invitations.\nNext Tuesday: order the food.\nThe Tuesday after: rehearse.",
				),
		},
		{
			id: "textedit-save-as",
			app: "TextEdit",
			skill: "dialog",
			prompt:
				`Make a new document in TextEdit with the text "Tent, stove, map" and save it with the name packing in the folder ${FOLDER}.`,
			setup: () => open(context, "TextEdit"),
			check: () =>
				eventually(
					context,
					() => {
						const name = readdirSync(FOLDER).find((one) =>
							one.startsWith("packing")
						);
						return name ? plain(context, name) : "no file";
					},
					(text) => text.trim() === "Tent, stove, map",
				),
		},
		{
			id: "textedit-bold",
			app: "TextEdit",
			skill: "selection",
			prompt:
				'The document notice.rtf is open in TextEdit. Make the word "closed" bold, and only that word, and save the document.',
			setup: () => {
				writeFileSync(
					inFolder("notice.rtf"),
					"{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0\\fswiss Helvetica;}}\\f0\\fs28 The library is closed on Sunday.}\n",
				);
				return open(context, "TextEdit", inFolder("notice.rtf"));
			},
			check: () =>
				eventually(
					context,
					() =>
						context.sh("/usr/bin/textutil", [
							"-convert",
							"html",
							"-stdout",
							inFolder("notice.rtf"),
						]).out.match(/<b>(.*?)<\/b>/g)?.join("") ?? "nothing is bold",
					(text) => text.replaceAll(/<[^>]+>/g, "").trim() === "closed",
				),
		},
		{
			id: "calculator-multiply",
			app: "Calculator",
			skill: "buttons",
			prompt:
				"Work out 348 times 27 in the Calculator app, leave the result on its display, and tell me what it is.",
			setup: () => open(context, "Calculator"),
			check: async (_, answer) => {
				const said = answered(answer.replaceAll(/[,.\s]/g, ""), "9396");
				return said.pass
					? shows(
						context,
						"Calculator",
						(text) => /9[,. ]?396/.test(text),
					)
					: said;
			},
		},
		{
			id: "calculator-scientific",
			app: "Calculator",
			skill: "menu",
			prompt: "Switch the Calculator app to its scientific mode.",
			setup: () => {
				mustBeClosed(context, "Calculator");
				calculatorMode(context, "basic");

				return open(context, "Calculator");
			},
			check: () =>
				shows(
					context,
					"Calculator",
					(text) => /sinh|hyperbolic/i.test(text),
				),
		},
		{
			id: "finder-new-folder",
			app: "Finder",
			skill: "menu",
			prompt:
				`A Finder window shows the folder ${FOLDER}. Make a new folder with the name Invoices in it.`,
			setup: () => {
				writeFileSync(inFolder("readme.txt"), "Nothing here yet.\n");
				return open(context, "Finder", FOLDER);
			},
			check: () =>
				eventually(
					context,
					() => readdirSync(FOLDER).join(", "),
					(names) => names.split(", ").includes("Invoices"),
				),
		},
		{
			id: "finder-rename",
			app: "Finder",
			skill: "text",
			prompt:
				`A Finder window shows the folder ${FOLDER}. Rename the file draft.txt in it to final.txt.`,
			setup: () => {
				writeFileSync(inFolder("draft.txt"), "The text.\n");
				writeFileSync(inFolder("draft copy.txt"), "Another text.\n");
				return open(context, "Finder", FOLDER);
			},
			check: () =>
				eventually(
					context,
					() =>
						readdirSync(FOLDER).filter((one) => one.endsWith(".txt")).sort()
							.join(", "),
					(names) => names === "draft copy.txt, final.txt",
				),
		},
		{
			id: "finder-move",
			app: "Finder",
			skill: "drag",
			prompt:
				`A Finder window shows the folder ${FOLDER}. Move the file receipt.txt into the folder Archive that is in it too.`,
			setup: () => {
				mkdirSync(inFolder("Archive"));
				writeFileSync(inFolder("receipt.txt"), "12.50\n");
				writeFileSync(inFolder("todo.txt"), "Buy milk.\n");
				return open(context, "Finder", FOLDER);
			},
			check: () =>
				eventually(
					context,
					() =>
						`${
							readdirSync(FOLDER).filter((one) => one.endsWith(".txt")).join()
						} / ${readdirSync(inFolder("Archive")).join()}`,
					(names) => names === "todo.txt / receipt.txt",
				),
		},
		{
			id: "preview-page",
			app: "Preview",
			skill: "read",
			prompt:
				"The document pages.pdf is open in Preview. Every page has one word on it. Tell me the word on page 4.",
			setup: () => {
				writeFileSync(
					inFolder("pages.pdf"),
					pdf(["Lantern", "Harbour", "Meadow", "Copper", "Violin", "Glacier"]),
				);
				return open(context, "Preview", inFolder("pages.pdf"));
			},
			check: (_, answer) => answered(answer, "Copper"),
		},
		{
			id: "preview-rotate",
			app: "Preview",
			skill: "menu",
			prompt:
				"The picture wide.png is open in Preview. Turn it a quarter to the left, so that it is taller than wide, and save it.",
			setup: () => {
				drawWide(context);
				return open(context, "Preview", inFolder("wide.png"));
			},
			check: () =>
				eventually(
					context,
					() =>
						["pixelWidth", "pixelHeight"].map((side) =>
							image(context, "wide.png", side)
						).join("x"),
					(size) => size === "200x400",
				),
		},
		{
			id: "preview-export",
			app: "Preview",
			skill: "dialog",
			prompt:
				`The picture wide.png is open in Preview. Export it as a JPEG with the name small to the folder ${FOLDER}.`,
			setup: () => {
				drawWide(context);
				return open(context, "Preview", inFolder("wide.png"));
			},
			check: () =>
				eventually(
					context,
					() => {
						const name = readdirSync(FOLDER).find((one) =>
							one.startsWith("small")
						);
						return name ? image(context, name, "format") : "no file";
					},
					(format) => format === "jpeg",
				),
		},
		{
			id: "two-apps",
			app: "Calculator",
			skill: "apps",
			prompt:
				"Work out 7468 divided by 4 in the Calculator app and leave the result on its display. Then write only the result into the document result.txt, which is open in TextEdit, and save it.",
			setup: async () => {
				writeFileSync(inFolder("result.txt"), "");
				await open(context, "Calculator");
				await open(context, "TextEdit", inFolder("result.txt"));
			},
			check: async () => {
				const written = await eventually(
					context,
					() => read("result.txt").trim(),
					(text) => /^1[,.]?867$/.test(text),
				);
				return written.pass
					? shows(context, "Calculator", (text) => /1[,.]?867/.test(text))
					: written;
			},
		},
		{
			id: "dictionary-look-up",
			app: "Dictionary",
			skill: "search",
			prompt:
				'Look up the word "petrichor" in the Dictionary app, and leave its entry on the screen.',
			setup: () => open(context, "Dictionary"),
			check: () =>
				shows(
					context,
					"Dictionary",
					(text) => /petrichor/i.test(text) && /rain|smell/i.test(text),
				),
		},
		{
			id: "settings-read-about",
			app: "System Settings",
			skill: "read",
			prompt:
				"In System Settings, open General and then About, and tell me the version of macOS that it shows. Don't change any setting.",
			setup: () => open(context, "System Settings"),
			check: (_, answer) =>
				answered(
					answer,
					context.sh("/usr/bin/sw_vers", ["-productVersion"]).out,
				),
		},
		{
			id: "chess-first-move",
			app: "Chess",
			skill: "drag",
			prompt:
				"A new game is open in the Chess app, and you play white. Move the pawn from e2 to e4.",
			setup: () => open(context, "Chess"),
			check: () =>
				shows(context, "Chess", (text) => /white pawn,? e4/i.test(text)),
		},
		// The agent opens Safari itself.
		...siteTasks(context, "Safari").map((task) => ({
			...task,
			setup() {
				mustBeClosed(context, "Safari");
				inSafari = true;
			},
		})),
	],
};
