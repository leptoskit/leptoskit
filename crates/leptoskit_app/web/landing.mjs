// The page's motion is CSS that leptoskit's renderer writes; this module
// only defers the live example, without waiting for the Wasm client, and
// runs the header's theme button and section links, the install command's
// copy button and the phone's row of platforms. Without JavaScript the
// static example stays readable and the page follows the system's theme.

// Theme ---------------------------------------------------------------------
// The same button as the docs': it switches the theme, names the one it
// switches to, and saves the choice where both sites read it (theme.js
// applies it before the first paint). A phone's browser bar takes the
// paper's colour.
const themeButton = document.getElementById("nav-theme");
const paintBar = () => {
	let meta = document.querySelector('meta[name="theme-color"]');
	if (!meta) {
		meta = document.createElement("meta");
		meta.name = "theme-color";
		document.head.append(meta);
	}
	meta.content = getComputedStyle(document.body).backgroundColor;
};

if (themeButton) {
	paintBar();
	const root = document.documentElement;
	const system = matchMedia("(prefers-color-scheme: dark)");
	const isDark = () =>
		root.dataset.theme === "dark" ||
		(!root.dataset.theme && system.matches);
	const label = () =>
		themeButton.setAttribute(
			"aria-label",
			isDark() ? "Switch to the light theme" : "Switch to the dark theme",
		);

	label();
	system.addEventListener("change", () => {
		label();
		paintBar();
	});
	// Switching back to the system's own theme follows the system again
	// rather than saving a choice that would outlast a change of its setting.
	themeButton.addEventListener("click", () => {
		// For the frame of the switch nothing fades: a control easing from
		// its old colours read as a smear on the new paper.
		root.dataset.themeSwitching = "";
		requestAnimationFrame(() =>
			requestAnimationFrame(() => delete root.dataset.themeSwitching)
		);
		const theme = isDark() ? "light" : "dark";
		const followed = system.matches ? "dark" : "light";
		try {
			if (theme === followed) {
				delete root.dataset.theme;
				localStorage.removeItem("lk-theme");
			} else {
				root.dataset.theme = theme;
				localStorage.setItem("lk-theme", theme);
			}
		} catch {
			// Without storage the choice lasts until the page is left.
			root.dataset.theme = theme;
		}
		label();
		paintBar();
	});
}

// Sections ------------------------------------------------------------------
// The header's link to the section in view is marked current (its
// underline stays drawn), and where the row of links scrolls sideways it
// brings that link into sight.
const nav = document.getElementById("nav");

if (nav) {
	const sections = [...nav.querySelectorAll('a[href^="#"]')]
		.map((link) => {
			const target = document.getElementById(
				link.getAttribute("href").slice(1),
			);
			return [link, target?.closest("#main > *") ?? target];
		})
		.filter(([, section]) => section);
	const sectionOf = new Map(sections);
	const still = matchMedia("(prefers-reduced-motion: reduce)");
	let current = null;
	const spy = () => {
		// A section is in view once its top passes a third of the way down.
		const line = innerHeight / 3;
		let found = null;
		for (const [link, section] of sections) {
			const box = section.getBoundingClientRect();
			if (box.top <= line && box.bottom > line) found = link;
		}
		if (found === current) return;
		// The section's link in the phone's menu is marked with the row's,
		// though the two may land on different parts of it.
		const marks = (link) =>
			link
				? sections
					.filter(([, section]) => section === sectionOf.get(link))
					.map(([each]) => each)
				: [];
		for (const link of marks(current)) link.removeAttribute("aria-current");
		current = found;
		if (!current) return;
		for (const link of marks(current)) {
			link.setAttribute("aria-current", "location");
		}
		if (nav.scrollWidth > nav.clientWidth) {
			const row = nav.getBoundingClientRect();
			const box = current.getBoundingClientRect();
			nav.scrollTo({
				left: nav.scrollLeft + box.left - row.left -
					(row.width - box.width) / 2,
				behavior: still.matches ? "auto" : "smooth",
			});
		}
	};
	// A link reached with Tab scrolls to the middle of the row, clear of
	// the fades at its edges and of where snapping could leave it, so its
	// focus ring shows whole. Only a keyboard's focus: a tap focuses the
	// link on press (Chrome on Android), and moving the row then would
	// put the release on another link and lose the tap.
	nav.addEventListener("focusin", (event) => {
		if (nav.scrollWidth <= nav.clientWidth) return;
		if (!event.target.matches(":focus-visible")) return;
		const row = nav.getBoundingClientRect();
		const box = event.target.getBoundingClientRect();
		const room = 48;
		if (box.left < row.left + room || box.right > row.right - room) {
			nav.scrollTo({
				left: nav.scrollLeft + box.left - row.left -
					(row.width - box.width) / 2,
				behavior: "auto",
			});
		}
	});
	let waiting = false;
	addEventListener(
		"scroll",
		() => {
			if (waiting) return;
			waiting = true;
			requestAnimationFrame(() => {
				waiting = false;
				spy();
			});
		},
		{ passive: true },
	);
	spy();
}

// Sections menu ---------------------------------------------------------------
// A phone's row ends on "Sections": its list is a popover, so it opens over
// the page rather than inside the row (whose fades would mask it), closes
// on Escape or a tap elsewhere, and hangs from the button's left edge.
const sectionsButton = document.getElementById("nav-sections");
const sectionsMenu = document.getElementById("nav-menu");

if (sectionsButton && sectionsMenu && "popover" in HTMLElement.prototype) {
	sectionsMenu.popover = "auto";
	sectionsButton.popoverTargetElement = sectionsMenu;
	const place = () => {
		const box = sectionsButton.getBoundingClientRect();
		sectionsMenu.style.setProperty("--menu-top", `${box.bottom + 8}px`);
		sectionsMenu.style.setProperty("--menu-left", `${box.left - 20}px`);
	};
	let openedAt = 0;
	sectionsMenu.addEventListener("beforetoggle", (event) => {
		const open = event.newState === "open";
		if (open) {
			place();
			openedAt = scrollY;
		}
		sectionsButton.setAttribute("aria-expanded", String(open));
	});
	// Where the header scrolls away (a short screen), the list follows it.
	// A reader who scrolls on has moved past it, so it closes, unless
	// keyboard focus is in it (focus moving down the list scrolls too).
	addEventListener(
		"scroll",
		() => {
			if (!sectionsMenu.matches(":popover-open")) return;
			if (
				Math.abs(scrollY - openedAt) > 40 &&
				!sectionsMenu.contains(document.activeElement)
			) {
				sectionsMenu.hidePopover();
			} else {
				place();
			}
		},
		{ passive: true },
	);
	// Reposition on viewport resize and close if the button hides at wide widths.
	addEventListener(
		"resize",
		() => {
			if (!sectionsMenu.matches(":popover-open")) return;
			if (sectionsButton.offsetParent === null) sectionsMenu.hidePopover();
			else place();
		},
		{ passive: true },
	);
	// A section's link closes the list, so the page shows where it went.
	sectionsMenu.addEventListener("click", (event) => {
		if (event.target.closest("a")) sectionsMenu.hidePopover();
	});
	// So does focus moving on past it (an auto popover only closes on
	// Escape or a tap elsewhere): left open, it would cover the controls
	// a keyboard reaches next.
	const leave = (event) => {
		const next = event.relatedTarget;
		if (
			next instanceof Node && !sectionsMenu.contains(next) &&
			next !== sectionsButton && sectionsMenu.matches(":popover-open")
		) {
			sectionsMenu.hidePopover();
		}
	};
	sectionsMenu.addEventListener("focusout", leave);
	sectionsButton.addEventListener("focusout", leave);
} else if (sectionsButton) {
	sectionsButton.style.display = "none";
}

// Lettering -------------------------------------------------------------------
// The docs' lettering switch, saved where both sites read it, and named,
// as the theme switch is, for the lettering it switches to (landing.css
// writes that word beside "Aa").
const letteringButton = document.getElementById("nav-lettering");
const letteringAction = () =>
	document.documentElement.dataset.lettering === "plain"
		? "Switch to drawn lettering"
		: "Switch to plain lettering";

if (letteringButton) {
	const root = document.documentElement;
	const name = () => {
		letteringButton.setAttribute("aria-label", letteringAction());
		letteringButton.title = letteringAction();
	};
	name();
	letteringButton.addEventListener("click", () => {
		const plain = root.dataset.lettering !== "plain";
		if (plain) root.dataset.lettering = "plain";
		else delete root.dataset.lettering;
		try {
			localStorage.setItem("lk-lettering", plain ? "plain" : "drawn");
		} catch {
			// Without storage the choice lasts until the page is left.
		}
		name();
	});
}

// Crowded & zoomed header ----------------------------------------------------
// Under text-only 200% zoom (`html { font-size: 200% }`), CSS @media rem
// rules still resolve against 16px while internal rem tracks double. Measure
// viewport dimensions in actual root rem to switch cleanly into two-row/menu
// and non-sticky header layouts, and under wider WCAG 1.4.12 spacing shed
// words in turn (brand name -> the switch's "Plain" or "Drawn" -> Examples
// into Sections menu) so the header never stacks into three rows.
const header = document.getElementById("header");

if (header) {
	const parts = [
		"brand",
		"nav-docs",
		"nav-examples",
		"nav-sections",
		"nav-github",
		"nav-lettering",
		"nav-theme",
		"nav-start",
	].map((id) => document.getElementById(id)).filter(Boolean);
	const navRow = document.getElementById("nav");
	const navWrapped = () => {
		if (!navRow) return false;
		const visibleLinks = [...navRow.children].filter(
			(child) => child instanceof HTMLElement && child.offsetParent !== null,
		);
		if (visibleLinks.length < 2) return false;
		const firstTop = visibleLinks[0].getBoundingClientRect().top;
		return visibleLinks.some(
			(child) => Math.abs(child.getBoundingClientRect().top - firstTop) > 10,
		);
	};
	const collides = () => {
		const boxes = parts
			.filter((part) => part.offsetParent !== null)
			.map((part) => part.getBoundingClientRect())
			.filter((box) => box.width > 0);
		return boxes.some((a, i) =>
			boxes.slice(i + 1).some((b) =>
				Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 &&
				Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1
			)
		);
	};
	const fit = () => {
		const rootFs =
			parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
		const zoomed = rootFs > 17;
		const vwRem = innerWidth / rootFs;
		const vhRem = innerHeight / rootFs;
		if (zoomed && vwRem <= 72) header.dataset.compact = "menu";
		else if (zoomed && vwRem <= 85.37) header.dataset.compact = "two-row";
		else delete header.dataset.compact;
		header.toggleAttribute("data-unstick", zoomed && vhRem <= 34);

		delete header.dataset.crowded;
		header.removeAttribute("data-nav-crowded");
		if (navWrapped()) {
			header.setAttribute("data-nav-crowded", "");
		}
		if (collides()) {
			header.dataset.crowded = "name";
			if (collides()) header.dataset.crowded = "words";
			if (collides() || navWrapped()) {
				header.setAttribute("data-nav-crowded", "");
			}
		}
	};
	let frame = 0;
	const refit = () => {
		cancelAnimationFrame(frame);
		frame = requestAnimationFrame(fit);
	};
	const sizes = new ResizeObserver(refit);
	for (const part of parts) sizes.observe(part);
	sizes.observe(header);
	addEventListener("resize", refit, { passive: true });
	document.fonts?.ready.then(refit);
	new MutationObserver(fit).observe(document.documentElement, {
		attributeFilter: ["data-lettering"],
	});
	new MutationObserver(fit).observe(document.head, { childList: true });
	fit();
}

// The menu's switches ---------------------------------------------------------
// The top row scrolls away with the page, so the Sections menu repeats its
// switches: a press is passed on to the top row's own button, and the
// menu's words follow what that button would do, however it was changed
// (the menu, the header's own button, the system theme).
const menuLettering = document.getElementById("menu-lettering");
const menuTheme = document.getElementById("menu-theme");

if (menuLettering && letteringButton) {
	const sync = () => {
		menuLettering.textContent = letteringAction();
	};
	sync();
	new MutationObserver(sync).observe(document.documentElement, {
		attributes: true,
		attributeFilter: ["data-lettering"],
	});
	menuLettering.addEventListener("click", () => letteringButton.click());
}

if (menuTheme && themeButton) {
	const root = document.documentElement;
	const system = matchMedia("(prefers-color-scheme: dark)");
	const sync = () => {
		const dark = root.dataset.theme === "dark" ||
			(!root.dataset.theme && system.matches);
		menuTheme.textContent = dark
			? "Switch to the light theme"
			: "Switch to the dark theme";
	};
	sync();
	system.addEventListener("change", sync);
	new MutationObserver(sync).observe(root, {
		attributes: true,
		attributeFilter: ["data-theme"],
	});
	menuTheme.addEventListener("click", () => themeButton.click());
}

// Install command -------------------------------------------------------------
// Copies the hero's command and says so, aloud too, like the docs' code.
const copyButton = document.getElementById("hero-install-copy");
const command = document.getElementById("hero-install-command");

if (copyButton && command) {
	const status = Object.assign(document.createElement("span"), {
		id: "hero-install-status",
	});
	status.setAttribute("role", "status");
	copyButton.after(status);
	let resetTimer = 0;
	copyButton.addEventListener("click", async () => {
		clearTimeout(resetTimer);
		try {
			await navigator.clipboard.writeText(command.textContent.trim());
			// Its name follows the word it shows.
			copyButton.textContent = "Copied";
			copyButton.setAttribute("aria-label", "Copied the install command");
			copyButton.setAttribute("data-copied", "");
			status.textContent = "Copied the install command";
		} catch {
			copyButton.textContent = "Copy failed";
			copyButton.setAttribute(
				"aria-label",
				"Couldn't copy the install command",
			);
			copyButton.removeAttribute("data-copied");
			status.textContent =
				"Couldn't copy. Select the install command and copy it.";
		}
		resetTimer = setTimeout(() => {
			copyButton.textContent = "Copy";
			copyButton.setAttribute("aria-label", "Copy the install command");
			copyButton.removeAttribute("data-copied");
			status.textContent = "";
		}, 2000);
	});
}

// Platforms on a phone --------------------------------------------------------
// There the stage's scenes sit in a row that swipes (landing.css). The
// platform names under it jump along the row, and the one in view is marked.
const scenes = document.getElementById("scenes");

if (scenes) {
	const row = matchMedia("(max-width: 700px)");
	const links = [...document.querySelectorAll('#ticker > a[href^="#on-"]')];
	const sceneOf = (link) =>
		document.getElementById(`scene-${link.getAttribute("href").slice(4)}`);
	const still = matchMedia("(prefers-reduced-motion: reduce)");

	for (const link of links) {
		link.addEventListener("click", (event) => {
			const scene = sceneOf(link);
			if (!row.matches || !scene) return;
			event.preventDefault();
			const behavior = still.matches ? "auto" : "smooth";
			scenes.scrollTo({
				left: scene.offsetLeft - scenes.firstElementChild.offsetLeft,
				behavior,
			});
			// The row may sit partly under the sticky header; bring all of it
			// below the header (the root's scroll-padding) without moving a
			// row that is already in view.
			scenes.scrollIntoView({ block: "nearest", behavior });
		});
	}

	const map = document.getElementById("widget-map");
	const mark = (scene) => {
		for (const link of links) {
			if (sceneOf(link) === scene) link.setAttribute("aria-current", "true");
			else link.removeAttribute("aria-current");
		}
		// The map names the platform in view.
		if (map) {
			if (scene) map.dataset.on = scene.id.replace("scene-", "");
			else delete map.dataset.on;
		}
	};
	// The row scrolls sideways: a keyboard reaches it there, and only there.
	const focusable = () => {
		if (row.matches) scenes.tabIndex = 0;
		else scenes.removeAttribute("tabindex");
	};
	focusable();
	const watcher = new IntersectionObserver(
		(entries) => {
			if (!row.matches) return;
			for (const entry of entries) {
				if (entry.isIntersecting) mark(entry.target);
			}
		},
		{ root: scenes, threshold: 0.6 },
	);
	for (const scene of scenes.children) watcher.observe(scene);
	row.addEventListener("change", () => {
		if (!row.matches) mark(null);
		focusable();
	});

	// On a wider screen the stage is pinned and turns as the page scrolls
	// past one marker per platform (landing.css). The name of the one on
	// stage is marked for assistive technology too, not only by its
	// underline; a name pressed there scrolls to its marker and keeps the
	// focus; and scrolling that stops while a scene is being redrawn goes
	// on to the nearer end of the redraw.
	const pinned = matchMedia(
		"(prefers-reduced-motion: no-preference) and (min-height: 600px) and (min-width: 1181px), (prefers-reduced-motion: no-preference) and (min-height: 820px) and (min-width: 701px)",
	);
	const timeline = CSS.supports("animation-timeline: view()");
	const staged = () => timeline && pinned.matches && !row.matches;
	const markers = [...document.querySelectorAll('#tree > [id^="on-"]')];
	const markerOf = (link) =>
		document.getElementById(link.getAttribute("href").slice(1));
	// Where a marker sits from the line under the header that the page
	// scrolls it to, in turns: one turn from one marker to the next.
	const offsets = () => {
		const line =
			parseFloat(getComputedStyle(document.documentElement).scrollPaddingTop) ||
			0;
		const tops = markers.map((marker) =>
			marker.getBoundingClientRect().top - line
		);
		const turn = tops[1] - tops[0] || 1;
		return tops.map((top) => -top / turn);
	};
	const markStage = () => {
		const past = staged() ? offsets() : null;
		// A platform is on stage from halfway after the one before it.
		let current = null;
		if (past) {
			for (const [index, offset] of past.entries()) {
				if (offset >= -0.5) current = markers[index];
			}
		}
		for (const link of links) {
			if (current && markerOf(link) === current) {
				link.setAttribute("aria-current", "true");
			} else if (!row.matches) link.removeAttribute("aria-current");
		}
	};
	let queued = false;
	addEventListener(
		"scroll",
		() => {
			if (queued) return;
			queued = true;
			requestAnimationFrame(() => {
				queued = false;
				markStage();
			});
		},
		{ passive: true },
	);
	// A scene redraws through about a quarter of a turn, from 0.43 to 0.69
	// of the way between two markers (the wipe, then the parts settling
	// behind it); on either side it sits still, so most stops land on a
	// scene at rest. A wheel or touch scroll that stops inside a redraw
	// goes on to the nearer end of it, before (0.4) or after (0.72), so the
	// reader is never left looking at a scene half wiped and the page moves
	// at most a sixth of a turn.
	// A keyboard's scroll, a link's jump or a script's scroll is left
	// where it was put: a step that went on by itself would lose a
	// magnifier user's place.
	let moved = 0;
	for (const kind of ["wheel", "touchmove"]) {
		addEventListener(kind, () => {
			moved = performance.now();
		}, { passive: true });
	}
	addEventListener("keydown", () => {
		moved = 0;
	}, { passive: true });
	addEventListener("scrollend", () => {
		if (!staged() || markers.length < 2) return;
		if (performance.now() - moved > 1000) return;
		const past = offsets();
		const last = past.length - 1;
		if (past[0] < 0 || past[last] > 0) return;
		const index = past.findLastIndex((offset) => offset >= 0);
		const offset = past[index];
		if (offset <= 0.42 || offset >= 0.7) return;
		if (index < last && past[index + 1] >= -0.1) return;
		const turn = markers[1].getBoundingClientRect().top -
			markers[0].getBoundingClientRect().top;
		const rest = offset < 0.56 ? 0.4 : 0.72;
		scrollBy({ top: (rest - offset) * turn, behavior: "smooth" });
	});
	// A page key (Page Down, Space, and back) on the pinned stage steps one
	// platform, as the names do: a page's worth of scroll is about four
	// turns, so it skipped most of them. Before the first platform and after
	// the last the key scrolls the page as usual, and a key meant for a
	// control (a field, a button, a tab list) is left to it. It only answers
	// a key the reader pressed: the stage still never moves on its own.
	addEventListener("keydown", (event) => {
		if (!staged() || markers.length < 2 || event.defaultPrevented) return;
		if (event.altKey || event.ctrlKey || event.metaKey) return;
		const space = event.key === " ";
		const forward = event.key === "PageDown" || (space && !event.shiftKey);
		const back = event.key === "PageUp" || (space && event.shiftKey);
		if (!forward && !back) return;
		if (
			event.target instanceof Element &&
			event.target.closest(
				'input, textarea, select, button, summary, [contenteditable="true"], [role="tablist"], [role="listbox"]',
			)
		) return;
		const past = offsets();
		const last = past.length - 1;
		// A page's scroll (about seven eighths of the window) that would
		// carry past the first platform stops on it, and one back from past
		// the last stops on the last: from the top, Page Down went straight
		// to the fourth platform.
		const line =
			parseFloat(getComputedStyle(document.documentElement).scrollPaddingTop) ||
			0;
		const page = (innerHeight - line) * 0.875;
		const top = (marker) => marker.getBoundingClientRect().top - line;
		let index;
		if (past[0] < -0.05) {
			if (!forward || top(markers[0]) > page) return;
			index = 0;
		} else if (past[last] > 0.05) {
			if (forward || top(markers[last]) < -page) return;
			index = last;
		} else {
			index = forward
				? past.findIndex((offset) => offset < -0.05)
				: past.findLastIndex((offset) => offset > 0.05);
		}
		if (index < 0) return;
		event.preventDefault();
		markers[index].scrollIntoView({ block: "start", behavior: "smooth" });
	});
	for (const link of links) {
		link.addEventListener("click", (event) => {
			if (!staged()) return;
			event.preventDefault();
			markerOf(link)?.scrollIntoView({ block: "start", behavior: "smooth" });
		});
		// Tabbing along the names turns the stage with the focus, so the
		// focus ring and the platform on stage never name two platforms.
		link.addEventListener("focus", () => {
			if (!staged() || !link.matches(":focus-visible")) return;
			if (link.getAttribute("aria-current") === "true") return;
			markerOf(link)?.scrollIntoView({ block: "start", behavior: "smooth" });
		});
	}
	// The hero's fan of devices names the same platforms. Off the pinned
	// stage a card brings its own scene into view (turning the phone's row
	// to it), not just the top of the section.
	for (
		const card of document.querySelectorAll('#fan-cards > a[href^="#on-"]')
	) {
		card.addEventListener("click", (event) => {
			const scene = sceneOf(card);
			if (staged() || !scene) return;
			event.preventDefault();
			const behavior = still.matches ? "auto" : "smooth";
			if (row.matches) {
				scenes.scrollTo({
					left: scene.offsetLeft - scenes.firstElementChild.offsetLeft,
					behavior,
				});
				scenes.scrollIntoView({ block: "center", behavior });
			} else {
				scene.scrollIntoView({ block: "center", behavior });
			}
		});
	}
	markStage();
}

// Stage introduction ----------------------------------------------------------
// On a short laptop the pinned stage may have room above its map for the
// introduction's paragraph, or may not: that turns on the header's rows and
// the column's width as much as on the screen's height. So it is measured:
// the paragraph shows wherever it ends clear of the map (landing.css hides
// it there until then), rather than by a guess at a height that hid it from
// most laptops.
const stageSection = document.getElementById("tree");
const stageDescription = document.getElementById("stage-intro-description");
const widgetMap = document.getElementById("widget-map");

if (stageSection && stageDescription && widgetMap) {
	// Laid-out positions, not drawn ones: until the stage scrolls into
	// view its parts are still moved by their entrance motion.
	const top = (element) => {
		let y = 0;
		for (let at = element; at; at = at.offsetParent) y += at.offsetTop;
		return y;
	};
	const fitIntro = () => {
		stageSection.dataset.introFits = "";
		const room = top(widgetMap) -
			(top(stageDescription) + stageDescription.offsetHeight);
		if (!(room >= 16)) delete stageSection.dataset.introFits;
	};
	let frame = 0;
	const refit = () => {
		cancelAnimationFrame(frame);
		frame = requestAnimationFrame(fitIntro);
	};
	addEventListener("resize", refit);
	document.fonts?.ready.then(refit);
	new MutationObserver(refit).observe(document.documentElement, {
		attributeFilter: ["data-lettering"],
	});
	refit();
}

// Source ----------------------------------------------------------------------
// The live example's source is a named region a keyboard can scroll only
// while it has something to scroll: where every line fits, it would be a
// tab stop and a landmark that do nothing.
const source = document.getElementById("source-code");
if (source) {
	const label = source.getAttribute("aria-label");
	const fit = () => {
		const scrolls = source.scrollWidth > source.clientWidth;
		if (scrolls) {
			source.setAttribute("role", "region");
			source.setAttribute("aria-label", label ?? "The component’s source");
			source.tabIndex = 0;
		} else if (document.activeElement !== source) {
			source.removeAttribute("role");
			source.removeAttribute("aria-label");
			source.removeAttribute("tabindex");
		}
	};
	fit();
	new ResizeObserver(fit).observe(source);
	document.fonts?.ready.then(fit);
}

// Live example --------------------------------------------------------------
// It loads the real LeptosKit Wasm client well before the example scrolls
// into view (about two screens ahead) or when it receives focus, so the
// first paint never waits for it and the button is ready on arrival.
const demo = document.getElementById("live-demo");
let client;

function showDemoFailure() {
	const tryHint = document.getElementById("preview-try");
	if (tryHint) tryHint.hidden = true;
	const button = document.getElementById("demo-increment");
	if (button) {
		button.removeAttribute("aria-disabled");
		button.setAttribute("disabled", "");
	}
	const note = document.getElementById("preview-note");
	if (note) {
		note.textContent =
			"The interactive example could not load. The guides and the rest of the site are still available.";
	}
}

function loadDemo() {
	client ??= import("/bootstrap.js");

	return client;
}

// The watch starts once the page and its fonts have loaded, so on a phone,
// where the example is close to the first screen, the client never competes
// with the lettering.
const afterLoad = (start) => {
	const go = () => document.fonts.ready.then(start);
	if (document.readyState === "complete") go();
	else addEventListener("load", go, { once: true });
};

if (demo) {
	// Until the client mounts, the button says it isn't ready but stays in
	// the tab order: focusing it starts the load. The mount replaces the
	// card, so a reader focused inside it lands on the new button.
	document.getElementById("demo-increment")?.setAttribute(
		"aria-disabled",
		"true",
	);
	let inside = false;
	document.addEventListener("focusin", (event) => {
		inside = demo.contains(/** @type {Node} */ (event.target));
	});
	const keepFocus = () => {
		const lost = !document.activeElement ||
			document.activeElement === document.body;
		if (inside && lost) document.getElementById("demo-increment")?.focus();
	};

	afterLoad(() => {
		if ("IntersectionObserver" in window) {
			const loader = new IntersectionObserver((entries) => {
				if (entries.some((entry) => entry.isIntersecting)) {
					loader.disconnect();
					loadDemo().catch(showDemoFailure);
				}
			}, { rootMargin: "1600px 0px" });
			loader.observe(demo);
		} else {
			loadDemo().catch(showDemoFailure);
		}
	});
	demo.addEventListener(
		"focusin",
		() => loadDemo().then(keepFocus).catch(showDemoFailure),
		{ once: true },
	);
}
