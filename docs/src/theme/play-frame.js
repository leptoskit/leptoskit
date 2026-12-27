// Runs first inside a played example's frame, before the app's own scripts,
// and talks to the player on the docs page (`play.js`) over `postMessage`:
//
// - `hello` as soon as it runs, so the player knows the page is a played
//   build and not, say, a missing file;
// - `ready` once the app has put its first element on the page;
// - `history` whenever the frame's own history moves, with whether it can go
//   back;
// - `error` when the app throws;
// - `width` with how wide the app's content is, once it is shown and
//   whenever that changes, so a player can show an app that doesn't reflow
//   to a narrower frame whole.
//
// The player's back button sends `back`, which goes back in this frame's
// history. Opened in a tab of its own, outside a player, it does nothing.

(() => {
	"use strict";

	const player = window.parent;
	if (player === window) return;

	/** @param {Record<string, unknown>} message */
	const post = (message) => {
		// The frame may have an opaque origin, which the player cannot be
		// addressed from, and nothing here is private.
		player.postMessage({ lk: "play", ...message }, "*");
	};

	post({ type: "hello" });

	// The entries this frame has added, oldest first, by URL: enough to know
	// whether back stays inside the example.
	const earlier = [];
	let current = location.href;
	const moved = () => {
		current = location.href;
		post({ type: "history", canGoBack: earlier.length > 0 });
	};

	const pushState = history.pushState;
	history.pushState = function (...args) {
		const before = current;
		const result = pushState.apply(this, args);
		earlier.push(before);
		moved();
		return result;
	};
	const replaceState = history.replaceState;
	history.replaceState = function (...args) {
		const result = replaceState.apply(this, args);
		moved();
		return result;
	};
	addEventListener("popstate", () => {
		if (earlier.at(-1) === location.href) earlier.pop();
		else earlier.push(current);
		moved();
	});

	addEventListener("message", (event) => {
		if (
			event.source !== player ||
			(location.origin !== "null" && event.origin !== location.origin)
		) return;
		const data = event.data;
		if (data?.lk === "play" && data.type === "back" && earlier.length > 0) {
			history.back();
		}
	});

	// A browser extension, such as a crypto wallet, injects its scripts into
	// every frame, and their failures ("Failed to connect to MetaMask") reach
	// this frame's listeners too. They are not the app's, so only errors
	// that come from the page's own code are reported.
	const extensionUrl =
		/(?:chrome|moz|safari|safari-web|ms-browser)-extension:\/\//;
	const fromExtension = (error) => {
		const frames = String(error?.stack ?? "").split("\n")
			.filter((line) => /:\d+:\d+\)?\s*$/.test(line));
		return frames.length > 0 && frames.every((line) => extensionUrl.test(line));
	};

	// "ResizeObserver loop completed with undelivered notifications" is the
	// browser noting that a resize waits a frame, not an error in the app:
	// it comes as the frame is refitted, and the app carries on.
	addEventListener("error", (event) => {
		const message = String(event.message || "an error");
		if (!event.error && /ResizeObserver loop/.test(message)) return;
		if (extensionUrl.test(event.filename ?? "") || fromExtension(event.error)) {
			return;
		}
		post({ type: "error", message });
	});
	addEventListener("unhandledrejection", (event) => {
		const reason = event.reason;
		if (fromExtension(reason)) return;
		post({
			type: "error",
			message: String(reason?.message ?? reason ?? "an error"),
		});
	});

	// The app mounts by adding its first element to the body.
	const shown = () =>
		[...(document.body?.children ?? [])].some((element) =>
			!["SCRIPT", "NOSCRIPT", "STYLE", "LINK", "TEMPLATE"].includes(
				element.tagName,
			)
		);
	let reported = 0;
	const measure = () => {
		const width = document.documentElement.scrollWidth;
		if (width === reported) return;
		reported = width;
		// Its direction too: a right-to-left app that scrolls starts at its
		// right edge. An app may set it on its own root, a level or two in.
		const app = [...(document.body?.children ?? [])].find((element) =>
			!["SCRIPT", "NOSCRIPT", "STYLE", "LINK", "TEMPLATE"].includes(
				element.tagName,
			)
		);
		const near = app
			? [
				app,
				...app.children,
				...[...app.children].flatMap((child) => [...child.children]),
			]
			: [];
		const rtl = [document.documentElement, ...near].some((element) =>
			getComputedStyle(element).direction === "rtl"
		);
		post({ type: "width", width, dir: rtl ? "rtl" : "ltr" });
	};
	const watch = new MutationObserver(() => {
		if (!shown()) return;
		watch.disconnect();
		post({ type: "ready" });
		measure();
		new ResizeObserver(measure).observe(document.body);
		addEventListener("resize", measure);
	});
	watch.observe(document.documentElement, { childList: true, subtree: true });
})();
