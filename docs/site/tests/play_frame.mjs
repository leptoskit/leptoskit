// `play-frame.js` reports the app's own errors to the player and nothing
// else: a browser extension such as a crypto wallet injects scripts into every
// frame, and their failures are not the example crashing. The script runs here
// against a minimal fake frame, with the messages it posts captured.
//
//   deno test --allow-read docs/site/tests/play_frame.mjs

import { assertEquals } from "jsr:@std/assert@1";

const source = await Deno.readTextFile(
	new URL("../../src/theme/play-frame.js", import.meta.url),
);

/** Runs the script in a fake frame; returns the error messages it posts and a way to fire events. */
function frame() {
	const listeners = {};
	const posted = [];
	const window = {
		parent: { postMessage: (message) => posted.push(message) },
		addEventListener: (type, listener) =>
			(listeners[type] ??= []).push(listener),
	};
	const document = { documentElement: {}, body: { children: [] } };
	const noop = () => {};
	const scope = {
		addEventListener: window.addEventListener,
		history: { pushState: noop, replaceState: noop },
		location: { href: "https://docs.test/x", origin: "https://docs.test" },
		document,
		window,
		ResizeObserver: class {
			observe() {}
		},
		MutationObserver: class {
			observe() {}
		},
		requestAnimationFrame: noop,
		setTimeout: noop,
	};
	new Function(...Object.keys(scope), source)(...Object.values(scope));
	return {
		fire: (type, event) =>
			listeners[type]?.forEach((listener) => listener(event)),
		errors: () => posted.filter((message) => message.type === "error"),
	};
}

const extensionError = (scheme) => {
	const error = new Error("Failed to connect to MetaMask");
	error.stack =
		`Error: Failed to connect to MetaMask\n    at s (${scheme}://nkbihfbeogaeaoehlefnkodbefgpgknn/scripts/inpage.js:1:1000)\n    at async ${scheme}://nkbihfbeogaeaoehlefnkodbefgpgknn/scripts/inpage.js:1:2000`;
	return error;
};

Deno.test("an unhandled rejection from an extension script is not reported", () => {
	for (
		const scheme of [
			"chrome-extension",
			"moz-extension",
			"safari-extension",
			"safari-web-extension",
			"ms-browser-extension",
		]
	) {
		const page = frame();
		page.fire("unhandledrejection", { reason: extensionError(scheme) });
		assertEquals(page.errors(), [], scheme);
	}
});

Deno.test("an error event from an extension script is not reported", () => {
	const page = frame();
	page.fire("error", {
		message: "Uncaught Error: Failed to connect to MetaMask",
		filename: "chrome-extension://abc/inpage.js",
	});
	page.fire("error", {
		message: "Uncaught Error: Failed to connect to MetaMask",
		filename: "",
		error: extensionError("moz-extension"),
	});
	assertEquals(page.errors(), []);
});

Deno.test("the app's own errors are still reported", () => {
	const page = frame();
	const own = new Error("boom");
	own.stack = "Error: boom\n    at run (https://docs.test/app.js:3:9)";
	page.fire("error", {
		message: "Uncaught Error: boom",
		filename: "https://docs.test/app.js",
		error: own,
	});
	page.fire("unhandledrejection", { reason: own });
	// A frame from the app among an extension's still counts as the app's.
	const mixed = new Error("mixed");
	mixed.stack =
		"Error: mixed\n    at a (chrome-extension://abc/inpage.js:1:1)\n    at b (https://docs.test/app.js:2:2)";
	page.fire("unhandledrejection", { reason: mixed });
	page.fire("unhandledrejection", { reason: "no stack" });
	assertEquals(page.errors().map((message) => message.message), [
		"Uncaught Error: boom",
		"boom",
		"mixed",
		"no stack",
	]);
});
