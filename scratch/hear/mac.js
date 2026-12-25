// Starts VoiceOver and the app, presses keys, and prints what VoiceOver says to each.
// node mac.js <App.app> <out dir> <page>=<steps>...
// A step is a guidepup command name, key:<Playwright key>, until:<words>
// (Tab until VoiceOver stands on them), wait:<ms>, or shot:<name>; *n repeats it.
const { execFileSync } = require("child_process");
const { mkdirSync } = require("fs");
const { voiceOver, MacOSKeyCodes, MacOSModifiers } = require(
	"@guidepup/guidepup",
);
const [, , app, out, ...pages] = process.argv;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const sh = (command, ...rest) => {
	try {
		return execFileSync(command, rest, { encoding: "utf8" });
	} catch (error) {
		return String(error.message).slice(0, 200);
	}
};
const running = (what) => {
	try {
		return execFileSync("pgrep", ["-x", what]).length > 0;
	} catch {
		return false;
	}
};
const name = app.replace(/.*\//, "").replace(/\.app$/, "");

(async () => {
	mkdirSync(out, { recursive: true });
	await voiceOver.start();
	console.log("VoiceOver", voiceOver.version);
	for (const page of pages) {
		const at = page.indexOf("=");
		console.log(`\n## ${page.slice(0, at)}`);
		const say = page.slice(0, at).split("@")[1];
		sh("open", "-n", ...(say ? ["--env", `LK_SAY=${say}`] : []), app);
		await sleep(6000);
		sh(
			"osascript",
			"-e",
			`tell application "System Events" to set frontmost of (first process whose name is "${name}") to true`,
		);
		await sleep(1500);
		console.log("opened:", await voiceOver.lastSpokenPhrase());
		await voiceOver.clearSpokenPhraseLog();
		for (const step of page.slice(at + 1).split(" ").filter(Boolean)) {
			if (step.startsWith("shot:")) {
				sh("screencapture", "-x", `${out}/${step.slice(5)}.png`);
				continue;
			}
			if (step.startsWith("wait:")) {
				// What it says by itself is only in its last phrase, so that is asked for again and again.
				const until = Date.now() + Number(step.slice(5));
				const said = [];
				do {
					const phrase = sh(
						"osascript",
						"-e",
						'tell application "VoiceOver" to content of last phrase',
					).trim();
					if (phrase !== said.at(-1)) said.push(phrase);
					await sleep(100);
				} while (Date.now() < until);
				console.log(step, JSON.stringify(said));
				await voiceOver.clearSpokenPhraseLog();
				continue;
			}
			if (step.startsWith("until:")) {
				// Tab until VoiceOver stands on this; an underscore is a space.
				const wanted = step.slice(6).replaceAll("_", " ").split(",");
				let at = "";
				let presses = 0;
				while (!wanted.some((one) => at.includes(one)) && presses < 40) {
					await voiceOver.press("Tab");
					await sleep(500);
					at = await voiceOver.itemText();
					presses++;
				}
				console.log(step, "->", at, "after", presses);
				await voiceOver.clearSpokenPhraseLog();
				continue;
			}
			const [, what, times] = step.match(/^(.+?)(?:\*(\d+))?$/);
			for (let i = 0; i < Number(times ?? 1); i++) {
				try {
					if (what.startsWith("key:")) await voiceOver.press(what.slice(4));
					else if (typeof voiceOver[what] === "function") {
						await voiceOver[what]();
					} else await voiceOver.perform(voiceOver.keyboardCommands[what]);
				} catch (error) {
					console.log("failed", what, String(error.message).slice(0, 200));
				}
				await sleep(700);
				const said = await voiceOver.spokenPhraseLog();
				console.log(
					what.padEnd(14),
					JSON.stringify(said),
					"| item:",
					await voiceOver.itemText(),
				);
				await voiceOver.clearSpokenPhraseLog();
			}
		}
		if (!running(name)) {
			console.log("the app was not running at the end of", page.slice(0, at));
			process.exitCode = 1;
		}
		sh("pkill", "-x", name);
		await sleep(1500);
	}
	await voiceOver.stop();
})().catch((error) => {
	console.error(error);
	process.exit(1);
});
