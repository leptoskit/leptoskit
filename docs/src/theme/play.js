// Players for the examples' web builds, which `<Play>` frames on a page.
//
// Each frame stays empty until its player comes near the viewport or takes
// focus, then loads the example's build from `play/<name>/` under the book.
// The app is laid out at its own size and scaled to the column, so loading it
// never moves the page; a column too narrow to show it legibly lays it out
// narrower instead. The frame is sandboxed; `play-frame.js` runs inside
// it and reports over `postMessage` when the app starts or fails and whether
// it can go back, and goes back when the toolbar asks.

(() => {
	"use strict";

	const players = document.querySelectorAll("[data-lk-play]");
	if (players.length === 0) return;

	const root = document.documentElement.dataset.root || "";
	// How long a frame may take to report after its page loads before the
	// player decides the page is not a played build, such as on `docs:serve`.
	const HELLO_GRACE = 1500;
	// How long a build may take to start before the player says so.
	const START_TIMEOUT = 45_000;

	/** @type {Map<Element, ReturnType<typeof player>>} */
	const byFigure = new Map();
	/** @type {Map<Window, ReturnType<typeof player>>} */
	const byFrame = new Map();

	const nearby = "IntersectionObserver" in window
		? new IntersectionObserver((entries) => {
			for (const entry of entries) {
				if (!entry.isIntersecting) continue;
				nearby.unobserve(entry.target);
				byFigure.get(entry.target)?.load();
			}
		}, { rootMargin: "300px 0px" })
		: null;

	// A wide app shrunk past this would set its text under 10px and its
	// controls under 24px. A column too narrow for the app's own size at this
	// scale lays the app out narrower instead, and the app reflows; an app
	// whose content stays wider than that (it doesn't reflow) keeps this
	// scale and its own width, and its stage scrolls sideways (a labelled
	// stop for the keyboard, as a code block that scrolls is), rather than
	// shrinking to text no one can read or focus no one can see. A phone
	// app keeps its own size and scales with its device, which play.css
	// keeps legible: laid out shorter than its screen, it would lose what it
	// keeps at the bottom (a composer, a submit button).
	const MIN_SCALE = 0.8;
	// Below this column width the reader is on a phone: a wide app keeps its
	// real size on a taller screen, which play.css's container query draws
	// (at the same 35rem), so the page never moves when this runs.
	const PHONE_COLUMN = 560;

	/** Marks which edges of a stage that scrolls have more beyond them, for
	 * play.css's fades.
	 * @param {HTMLElement} stage */
	const edges = (stage) => {
		const end = stage.scrollWidth - stage.clientWidth;
		stage.toggleAttribute("data-at-start", stage.scrollLeft <= 1);
		stage.toggleAttribute("data-at-end", stage.scrollLeft >= end - 1);
	};

	const fit = new ResizeObserver((entries) => {
		for (const { target } of entries) {
			const figure = target.closest("[data-lk-play]");
			const frame = target.querySelector("iframe");
			const width = Number(figure.dataset.width);
			const height = Number(figure.dataset.height);
			if (!(width > 0 && height > 0)) continue;
			const column = target.clientWidth;
			if (column === 0) continue;
			const wide = width > height;
			const phone = column < PHONE_COLUMN && wide;
			// The width the app's content kept when laid out narrower.
			const needs = Math.min(width, Number(figure.dataset.needs) || 0);
			const fitted = phone
				? Math.min(1, column / 360, column / needs || 1)
				: wide
				? Math.min(1, Math.max(MIN_SCALE, column / width), column / needs || 1)
				: Math.min(1, column / width);
			// On a phone too, an app that keeps a width of its own keeps it
			// at the smallest readable scale, and scrolls; "Open" beside it
			// shows it at its real size.
			const scrolls = wide && needs > 0 && fitted < MIN_SCALE;
			const scale = scrolls ? MIN_SCALE : fitted;
			const laidWidth = scrolls ? needs : Math.round(column / scale);
			if (scrolls !== target.hasAttribute("data-scrolls")) {
				const title = figure.querySelector("figcaption > strong")
					?.textContent ?? "The example";
				target.toggleAttribute("data-scrolls", scrolls);
				if (scrolls) {
					target.setAttribute("tabindex", "0");
					target.setAttribute("role", "group");
					target.setAttribute("aria-label", `${title} (scrolls sideways)`);
					// It opens on the app's own starting edge: a right-to-left
					// app at its right.
					requestAnimationFrame(() => {
						target.scrollLeft = figure.dataset.dir === "rtl"
							? target.scrollWidth
							: 0;
						edges(target);
					});
				} else {
					for (const name of ["tabindex", "role", "aria-label"]) {
						target.removeAttribute(name);
					}
				}
			}
			// The stage's height is CSS's to choose (a phone caps it), and
			// the app fills it.
			const laidHeight = Math.round(target.clientHeight / scale);
			frame.width = String(laidWidth);
			frame.height = String(laidHeight);
			target.style.setProperty("--lk-play-scale", String(scale));
		}
	});

	/** @param {HTMLElement} figure */
	function player(figure) {
		const frame = figure.querySelector("iframe");
		const stage = figure.querySelector(".lk-play-stage");
		const status = figure.querySelector("[data-lk-play-status]");
		const label = figure.querySelector("[data-lk-play-label]");
		const back = figure.querySelector("[data-lk-play-back]");
		const reload = figure.querySelector("[data-lk-play-reload]");
		const open = figure.querySelector("[data-lk-play-open]");
		const native = figure.querySelector("img.lk-play-native[data-src]");
		const views = figure.querySelectorAll("[data-lk-play-view]");
		const title = figure.querySelector("figcaption > strong")?.textContent ??
			"The example";
		const source = new URL(root + frame.dataset.src, location.href).href;
		stage.addEventListener("scroll", () => {
			if (stage.hasAttribute("data-scrolls")) edges(stage);
		}, { passive: true });
		let hello = false;
		let timer = 0;
		// Set once the native render fails to load, such as when the host's
		// policy blocks images from elsewhere.
		const unavailable = `The AppKit render of ${title} could not load.`;
		let nativeFailed = false;

		// Shows the web build or the native render in the same frame.
		const select = (view) => {
			figure.dataset.view = view;
			for (const button of views) {
				button.setAttribute(
					"aria-pressed",
					String(button.dataset.lkPlayView === view),
				);
			}
			if (view === "native" && native && !native.src) {
				native.src = native.dataset.src;
			}
			if (native) native.hidden = view !== "native";
			if (view === "native" && nativeFailed) status.textContent = unavailable;
			else if (status.textContent === unavailable) status.textContent = "";
			label.textContent = view === "native"
				? "AppKit views, drawn on macOS"
				: "Web build, in your browser";
		};

		const show = (state, message = "") => {
			figure.dataset.state = state;
			status.textContent = message;
			clearTimeout(timer);
		};

		const start = (navigate) => {
			hello = false;
			back.disabled = true;
			show("loading", `Loading ${title}…`);
			navigate();
			timer = setTimeout(() => {
				show(
					"failed",
					`${title} is taking too long to start. Reload to try again.`,
				);
			}, START_TIMEOUT);
		};

		const api = {
			load() {
				if (figure.dataset.state !== "idle") return;
				start(() => frame.src = source);
			},
			/** @param {{ type: string, canGoBack?: boolean, message?: string }} data */
			receive(data) {
				switch (data.type) {
					case "hello":
						hello = true;
						break;
					case "ready":
						if (figure.dataset.state === "loading") show("ready");
						break;
					case "history":
						back.disabled = !data.canGoBack;
						break;
					case "width":
						// Content wider than the frame it was laid out in: the
						// app keeps a width of its own, so the frame is refitted
						// to show all of it.
						if (data.dir === "rtl") figure.dataset.dir = "rtl";
						if (data.width > Number(frame.width) + 1) {
							figure.dataset.needs = String(data.width);
							fit.unobserve(stage);
							fit.observe(stage);
						}
						break;
					case "error":
						show(
							"failed",
							native
								? `${title} stopped with an error: ${
									String(data.message).replace(/[.\s]+$/, "")
								}. Reload to try again, or switch to AppKit.`
								: `${title} stopped with an error: ${
									String(data.message).replace(/[.\s]+$/, "")
								}. Reload to start it again.`,
						);
						break;
				}
			},
		};

		native?.addEventListener("error", () => {
			nativeFailed = true;
			native.dataset.failed = "";
			if (figure.dataset.view === "native") status.textContent = unavailable;
		});

		frame.addEventListener("load", () => {
			if (figure.dataset.state !== "loading") return;
			setTimeout(() => {
				if (!hello && figure.dataset.state === "loading") {
					show(
						"missing",
						native
							? `${title} isn't built into this copy of the docs. AppKit shows its native render.`
							: `${title} isn't built into this copy of the docs.`,
					);
					if (native) select("native");
				}
			}, HELLO_GRACE);
		});

		back.addEventListener("click", () => {
			frame.contentWindow.postMessage({ lk: "play", type: "back" }, "*");
		});

		// Start again from the example's first screen. Opaque-origin sandboxed
		// frames deny parent access to contentWindow.location, so fall back to
		// resetting frame.src cleanly.
		reload.addEventListener("click", () => {
			select("web");
			start(() => {
				try {
					frame.contentWindow.location.replace(source);
				} catch {
					frame.src = "about:blank";
					requestAnimationFrame(() => {
						frame.src = source;
					});
				}
			});
		});

		for (const button of views) {
			button.disabled = false;
			button.addEventListener("click", () => {
				select(button.dataset.lkPlayView);
				if (button.dataset.lkPlayView === "web") api.load();
			});
		}

		open.href = source;
		reload.disabled = false;
		figure.dataset.state = "idle";
		figure.dataset.view = "web";
		// Keyboard focus reaches the frame before it scrolls into view.
		figure.addEventListener("focusin", api.load);
		fit.observe(stage);
		return api;
	}

	for (const figure of players) {
		const api = player(figure);
		byFigure.set(figure, api);
		byFrame.set(figure.querySelector("iframe").contentWindow, api);
		if (nearby) nearby.observe(figure);
		else api.load();
	}

	addEventListener("message", (event) => {
		const data = event.data;
		if (!data || data.lk !== "play" || typeof data.type !== "string") return;
		// A frame keeps its origin only when its example routes; either way
		// its window is the one this player made.
		if (event.origin !== "null" && event.origin !== location.origin) return;
		byFrame.get(event.source)?.receive(data);
	});
})();
