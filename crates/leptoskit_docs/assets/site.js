// leptoskit_docs: progressive enhancement for the static pages.
//
// Every page reads in full without this script. It adds the theme switch, the
// chapter drawer on small screens, collapsible nested sidebar branches, mobile
// table of contents, search with keyboard/pointer navigation, code block
// headers & copy buttons, Copy-for-LLM Markdown, tabs, active section tracking
// in "On this page", and live reload under `Site::serve`.

(() => {
	"use strict";

	const html = document.documentElement;
	const root = html.dataset.root || "";

	/** @param {string} key @returns {string | null} */
	const load = (key) => {
		try {
			return localStorage.getItem(key);
		} catch {
			return null;
		}
	};

	/** @param {string} key @param {string} value */
	const save = (key, value) => {
		try {
			localStorage.setItem(key, value);
		} catch {
			// Storage can be disabled; the choice just does not persist.
		}
	};

	// Theme -------------------------------------------------------------------
	const themeButton = document.querySelector("[data-lk-theme]");
	const isDark = () =>
		html.dataset.theme === "dark" ||
		(!html.dataset.theme &&
			matchMedia("(prefers-color-scheme: dark)").matches);
	const labelTheme = () =>
		themeButton?.setAttribute(
			"aria-label",
			isDark() ? "Switch to the light theme" : "Switch to the dark theme",
		);
	// A phone's browser bar takes the paper's colour, as on the landing page.
	const paintBar = () => {
		let meta = document.querySelector('meta[name="theme-color"]');
		if (!meta) {
			meta = document.createElement("meta");
			meta.setAttribute("name", "theme-color");
			document.head.append(meta);
		}
		const body = getComputedStyle(document.body).backgroundColor;
		meta.setAttribute(
			"content",
			body === "rgba(0, 0, 0, 0)"
				? getComputedStyle(html).backgroundColor
				: body,
		);
	};
	paintBar();
	matchMedia("(prefers-color-scheme: dark)").addEventListener(
		"change",
		paintBar,
	);
	if (themeButton) {
		themeButton.hidden = false;
		labelTheme();
		matchMedia("(prefers-color-scheme: dark)").addEventListener(
			"change",
			labelTheme,
		);
		// Switching back to the system's own theme follows the system again
		// rather than saving a choice that would outlast a change of its
		// setting.
		themeButton.addEventListener("click", () => {
			// For the frame of the switch nothing fades: a control easing from
			// its old colours read as a smear on the new paper.
			html.dataset.themeSwitching = "";
			requestAnimationFrame(() =>
				requestAnimationFrame(() => delete html.dataset.themeSwitching)
			);
			const theme = isDark() ? "light" : "dark";
			const followed = matchMedia("(prefers-color-scheme: dark)").matches
				? "dark"
				: "light";
			if (theme === followed) {
				delete html.dataset.theme;
				try {
					localStorage.removeItem("lk-theme");
				} catch {
					// Storage can be disabled; nothing was saved.
				}
			} else {
				html.dataset.theme = theme;
				save("lk-theme", theme);
			}
			labelTheme();
			paintBar();
		});
	}

	// Lettering: the drawn face, or the system's plain one for long reading.
	// A title that wraps is underlined as far as its last line's words
	// reach; the theme draws the underline from `--lk-title-last`.
	const title = document.querySelector(
		".lk-article > h1, .lk-article .lk-hero-copy h1",
	);
	const measureTitle = () => {
		if (!title) return;
		const range = document.createRange();
		range.selectNodeContents(title);
		const rects = [...range.getClientRects()].filter((rect) => rect.width > 0);
		const bottom = Math.max(...rects.map((rect) => rect.bottom));
		const last = rects.filter((rect) => bottom - rect.bottom < 4);
		if (last.length === rects.length) {
			title.style.removeProperty("--lk-title-last");
			return;
		}
		const left = title.getBoundingClientRect().left;
		const right = Math.max(...last.map((rect) => rect.right));
		title.style.setProperty("--lk-title-last", `${Math.ceil(right - left)}px`);
	};
	if (title) {
		let titleFrame = 0;
		const queueTitle = () => {
			cancelAnimationFrame(titleFrame);
			titleFrame = requestAnimationFrame(measureTitle);
		};
		new ResizeObserver(queueTitle).observe(title);
		document.fonts?.ready.then(measureTitle);
	}

	// A code chip's fill is drawn whole on each of its lines only where the
	// chip splits: drawn that way on every chip, it would turn off its
	// paragraph's `text-wrap: pretty` (skribble.css).
	const chips = document.querySelectorAll(
		".lk-article :not(pre) > code:is([data-long], [data-words])",
	);
	// A long name kept whole on a wide screen (`data-fits`) may break at its
	// seams after all where keeping it whole would leave more than a quarter
	// of the line before it empty (`data-gap`): a ragged hole reads worse
	// than a name carried over at its `/` or `::`.
	const wholes = document.querySelectorAll(
		".lk-article :is(p, li) > code[data-fits]",
	);
	const fitWholes = () => {
		for (const chip of wholes) chip.removeAttribute("data-gap");
		for (const chip of wholes) {
			if (getComputedStyle(chip).whiteSpace !== "nowrap") continue;
			const block = chip.parentElement;
			if (!block) continue;
			const edge = block.getBoundingClientRect();
			const style = getComputedStyle(block);
			const right = edge.right - parseFloat(style.paddingRight);
			const width = right - edge.left - parseFloat(style.paddingLeft);
			const chipBox = chip.getBoundingClientRect();
			if (chipBox.width > width - 1 || chipBox.right > right + 1) {
				chip.setAttribute("data-gap", "");
				continue;
			}
			const range = document.createRange();
			range.setStart(block, 0);
			range.setEndBefore(chip);
			const lines = [...range.getClientRects()].filter((rect) => rect.width);
			const before = lines.at(-1);
			const first = chip.getClientRects()[0];
			if (!before || !first || first.top < before.bottom - 1) continue;
			if (right - before.right > width / 4) {
				chip.setAttribute("data-gap", "");
			}
		}
	};
	const markSplit = () => {
		for (const chip of chips) {
			chip.toggleAttribute("data-split", chip.getClientRects().length > 1);
		}
	};

	// Text-only zoom (`html { font-size: 200% }`) scales rem tracks without
	// changing CSS @media rem thresholds (which use the browser's initial 16px).
	// Activate zoom-layout attributes only when computed root font-size exceeds
	// 17px so normal 100%-zoom viewports keep their CSS media queries untouched.
	let onWideLayout = () => {};
	let lastRootFs = 0;
	let lastVw = 0;
	let lastVh = 0;
	const syncZoomLayout = () => {
		const rootFs = parseFloat(getComputedStyle(html).fontSize) || 16;
		const zoomed = rootFs > 17;
		if (zoomed) {
			const vwRem = innerWidth / rootFs;
			const vhRem = innerHeight / rootFs;
			if (vwRem <= 54) html.dataset.zoomLayout = "drawer";
			else if (vwRem <= 80) html.dataset.zoomLayout = "no-toc";
			else delete html.dataset.zoomLayout;
			html.toggleAttribute("data-zoom-short", vhRem <= 34);
		} else {
			delete html.dataset.zoomLayout;
			html.removeAttribute("data-zoom-short");
		}
		if (
			html.dataset.zoomLayout !== "drawer" &&
			!matchMedia("(max-width: 54rem)").matches
		) {
			onWideLayout();
		}
		const changed = rootFs !== lastRootFs || innerWidth !== lastVw ||
			innerHeight !== lastVh;
		lastRootFs = rootFs;
		lastVw = innerWidth;
		lastVh = innerHeight;
		return changed;
	};
	syncZoomLayout();
	let zoomFrame = 0;
	const resyncZoom = () => {
		if (!syncZoomLayout()) return;
		cancelAnimationFrame(zoomFrame);
		zoomFrame = requestAnimationFrame(() => {
			fitWholes();
			markSplit();
		});
	};
	addEventListener("resize", resyncZoom, { passive: true });
	new MutationObserver(resyncZoom).observe(document.head, { childList: true });

	if (wholes.length) {
		let width = 0;
		let wholeFrame = 0;
		new ResizeObserver(([entry]) => {
			if (entry.contentRect.width === width) return;
			width = entry.contentRect.width;
			cancelAnimationFrame(wholeFrame);
			wholeFrame = requestAnimationFrame(() => {
				fitWholes();
				markSplit();
			});
		}).observe(wholes[0].closest(".lk-article") ?? document.body);
		document.fonts?.ready.then(() => {
			fitWholes();
			markSplit();
		});
	}
	if (chips.length) {
		// Only a change of width remeasures: marking a chip reflows its
		// paragraph, which must not set off another measure.
		let width = 0;
		let frame = 0;
		new ResizeObserver(([entry]) => {
			if (entry.contentRect.width === width) return;
			width = entry.contentRect.width;
			cancelAnimationFrame(frame);
			frame = requestAnimationFrame(markSplit);
		}).observe(chips[0].closest(".lk-article") ?? document.body);
		document.fonts?.ready.then(markSplit);
	}

	// A phone header's name gives way to wider letter and word spacing
	// (WCAG 1.4.12) by standing aside whole, as it does below 354px, rather
	// than being cut to "leptos…". It is measured shown, so it comes back
	// when the room does.
	const brand = document.querySelector(".lk-brand");
	const brandName = brand?.querySelector(".lk-brand-name");
	const fitBrand = () => {
		if (!brandName) return;
		brand.removeAttribute("data-crowded");
		if (brandName.scrollWidth > brandName.clientWidth) {
			brand.setAttribute("data-crowded", "");
		}
	};
	if (brandName) {
		const header = document.querySelector(".lk-header");
		const actions = document.querySelector(".lk-header-actions");
		let frame = 0;
		const refitBrand = () => {
			cancelAnimationFrame(frame);
			frame = requestAnimationFrame(fitBrand);
		};
		const brandObserver = new ResizeObserver(refitBrand);
		if (header) brandObserver.observe(header);
		if (actions) brandObserver.observe(actions);
		brandObserver.observe(brand);
		new MutationObserver(fitBrand).observe(document.head, { childList: true });
		new MutationObserver(fitBrand).observe(html, {
			attributeFilter: ["data-lettering"],
		});
		document.fonts?.ready.then(fitBrand);
		fitBrand();
	}

	// Keep Playground prose links same-origin whenever the hosted site serves
	// `/play/` alongside the docs (standalone book builds keep the full URL).
	if (document.querySelector('a[href="/play/"]')) {
		for (
			const link of document.querySelectorAll(
				'.lk-article a[href="https://leptoskit.dev/play/"]',
			)
		) {
			link.setAttribute("href", "/play/");
		}
	}

	// The header's "Aa" and the sidebar's "Plain lettering" are one switch,
	// named, as the theme switch is, for what it does: to plain lettering,
	// or back to the site's own, which the theme names (site.css).
	const letteringButtons = document.querySelectorAll("[data-lk-lettering]");
	const pressed = () => {
		const own = getComputedStyle(html)
			.getPropertyValue("--lk-lettering-own")
			.trim()
			.replace(/^["']|["']$/g, "")
			.toLowerCase() || "styled";
		const name = html.dataset.lettering === "plain"
			? `Switch to ${own} lettering`
			: "Switch to plain lettering";
		for (const button of letteringButtons) {
			button.setAttribute("aria-label", name);
			if (button.hasAttribute("title")) button.title = name;
		}
		measureTitle();
		fitWholes();
		markSplit();
		fitBrand();
	};
	pressed();
	for (const button of letteringButtons) {
		button.addEventListener("click", () => {
			if (html.dataset.lettering === "plain") {
				delete html.dataset.lettering;
				save("lk-lettering", "drawn");
			} else {
				html.dataset.lettering = "plain";
				save("lk-lettering", "plain");
			}
			pressed();
		});
	}

	// One polite live region announces copies and search counts.
	const status = document.querySelector("[data-lk-search-status]") ||
		document.body.appendChild(
			Object.assign(document.createElement("p"), {
				className: "lk-visually-hidden",
			}),
		);
	status.setAttribute("role", "status");
	/** @param {string} message */
	const announce = (message) => {
		status.textContent = "";
		requestAnimationFrame(() => (status.textContent = message));
	};

	// Chapter drawer & collapsible nested branches ----------------------------
	const menu = document.querySelector("[data-lk-menu]");
	const sidebar = document.getElementById("lk-sidebar");
	// The skip link too: it points into the page behind the drawer, so it
	// would lead nowhere while the drawer is open.
	const behind = [
		document.querySelector(".lk-column"),
		document.querySelector(".lk-toc"),
		document.querySelector(".lk-skip"),
	].filter((element) => element !== null);
	// Scrolls only the sidebar, never the page, to bring its current chapter
	// to the middle; `scrollIntoView` would scroll the window too.
	const centreInSidebar = (item) => {
		if (!sidebar || !item) return;
		const box = sidebar.getBoundingClientRect();
		const at = item.getBoundingClientRect();
		// An entry already in view stays put, so the list keeps its first
		// entry clear of the header rather than nudging it under.
		if (at.top >= box.top && at.bottom <= box.bottom - 96) return;
		sidebar.scrollTop += at.top - box.top - (box.height - at.height) / 2;
	};

	/**
	 * @param {boolean} open
	 * @param {boolean} [returnFocus] puts focus back on the menu button
	 */
	let navTimer = 0;
	const setDrawer = (open, returnFocus = true) => {
		const wasOpen = document.body.hasAttribute("data-nav-open");
		if (open === wasOpen) return;
		document.body.setAttribute("data-nav-animating", "");
		clearTimeout(navTimer);
		navTimer = setTimeout(
			() => document.body.removeAttribute("data-nav-animating"),
			340,
		);
		document.body.toggleAttribute("data-nav-open", open);
		menu?.setAttribute("aria-expanded", String(open));
		// The page behind the open drawer can't be reached by Tab or a
		// screen reader's cursor.
		for (const element of behind) element.inert = open;
		if (open) {
			const current = sidebar?.querySelector('[aria-current="page"]');
			centreInSidebar(current);
			(current || sidebar?.querySelector("a"))?.focus({ preventScroll: true });
		} else if (
			returnFocus && !document.activeElement?.closest(".lk-header")
		) {
			// Back to the menu button without scrolling the page to it, so
			// focus never sits on the hidden drawer or falls to the body.
			menu?.focus({ preventScroll: true });
		}
	};
	menu?.addEventListener(
		"click",
		() => setDrawer(!document.body.hasAttribute("data-nav-open")),
	);
	document.querySelector(".lk-layout")?.addEventListener("click", (event) => {
		if (
			event.target instanceof Element && !event.target.closest(".lk-sidebar")
		) setDrawer(false);
	});
	document.addEventListener("keydown", (event) => {
		if (event.key === "Escape") setDrawer(false);
	});
	onWideLayout = () => setDrawer(false, false);
	matchMedia("(max-width: 54rem)").addEventListener("change", (event) => {
		if (!event.matches && html.dataset.zoomLayout !== "drawer") {
			setDrawer(false, false);
		}
	});

	// Sidebar branches come closed (or open, on the current chapter's path)
	// with the page; their toggles only need wiring.
	for (
		const toggle of document.querySelectorAll(".lk-sidebar .lk-nav-toggle")
	) {
		const sublist = toggle.closest("li")?.querySelector(":scope > ul");
		if (!sublist) continue;
		toggle.addEventListener("click", () => {
			const expanded = toggle.getAttribute("aria-expanded") === "true";
			toggle.setAttribute("aria-expanded", String(!expanded));
			sublist.hidden = expanded;
		});
	}

	// Each part of the sidebar opens and closes the same way; only the
	// reader's part comes open.
	for (const label of document.querySelectorAll(".lk-sidebar .lk-nav-part")) {
		const list = label.nextElementSibling;
		if (!(label instanceof HTMLButtonElement) || !list) continue;
		label.setAttribute("aria-expanded", String(!list.hidden));
		label.addEventListener("click", () => {
			const expanded = !list.hidden;
			label.setAttribute("aria-expanded", String(!expanded));
			label.toggleAttribute("data-open", !expanded);
			list.hidden = expanded;
		});
	}

	centreInSidebar(sidebar?.querySelector('[aria-current="page"]'));

	// Copy buttons -------------------------------------------------------------
	// Each code block's head, with a hidden button, comes in the page; the
	// button shows only where there is a clipboard to write to.
	// Each button's name says which block it copies, as the blocks' scroll
	// regions do, so a list of buttons doesn't repeat one name.
	if (navigator.clipboard) {
		const blocks = [...document.querySelectorAll(".lk-code")];
		for (const button of document.querySelectorAll(".lk-code .lk-copy")) {
			const block = button.closest(".lk-code");
			const pre = block?.querySelector("pre");
			if (!pre) continue;
			const kind = block
				.querySelector(".lk-code-lang, .lk-code-title")
				?.textContent.trim();
			const which = `code ${blocks.indexOf(block) + 1} of ${blocks.length}${
				kind ? `, ${kind}` : ""
			}`;
			button.setAttribute("aria-label", `Copy ${which}`);
			button.hidden = false;
			let resetTimer = 0;
			button.addEventListener("click", async () => {
				clearTimeout(resetTimer);
				try {
					await navigator.clipboard.writeText(
						pre.innerText.replace(/\n$/, ""),
					);
					button.textContent = "Copied";
					button.setAttribute("aria-label", `Copied ${which}`);
					button.setAttribute("data-copied", "");
					announce("Copied the code to the clipboard");
					resetTimer = setTimeout(() => {
						button.textContent = "Copy";
						button.setAttribute("aria-label", `Copy ${which}`);
						button.removeAttribute("data-copied");
					}, 1600);
				} catch {
					// Clipboard permission denied: say so, and how to copy
					// by hand, rather than leave the press unanswered.
					button.textContent = "Copy failed";
					button.removeAttribute("data-copied");
					announce("Couldn't copy. Select the code and copy it.");
					resetTimer = setTimeout(() => {
						button.textContent = "Copy";
						button.setAttribute("aria-label", `Copy ${which}`);
					}, 1600);
				}
			});
		}
	}

	// Scrolling code and tables --------------------------------------------
	// A block wider than its column becomes a labelled group a keyboard can
	// scroll, and fades at the edge that has more to show. A group, not a
	// region: a page of code blocks would otherwise fill the landmarks list.
	// Each group's name says which block it is, so they don't repeat one
	// name. A table a few pixels too wide doesn't count for the fade: its fade
	// would dim the last letters of every row to reveal almost nothing.
	const codeBlocks = [...document.querySelectorAll(".lk-code")];
	const tables = [...document.querySelectorAll(".lk-table")];
	const scrollers = [
		...codeBlocks.map((figure, index) => ({
			box: figure,
			scroller: figure.querySelector("pre"),
			label: `Code ${index + 1} of ${codeBlocks.length}${
				figure.dataset.lang && figure.dataset.lang !== "text"
					? `, ${figure.dataset.lang}`
					: ""
			}`,
		})),
		...tables.map((table, index) => ({
			box: table,
			scroller: table.querySelector(".lk-table-scroll") || table,
			label: table.querySelector("caption")?.textContent?.trim() ||
				`Table ${index + 1} of ${tables.length}`,
		})),
	].filter(({ scroller }) => scroller instanceof HTMLElement);

	const measure = () => {
		for (const { box, scroller, label } of scrollers) {
			// A phone's stacked table doesn't scroll, whatever it measures.
			const style = getComputedStyle(scroller);
			const clips = style.overflowX !== "visible";
			const overflows = clips &&
				scroller.scrollWidth > scroller.clientWidth + 1;
			// Keyboard focusability uses no +1 deadzone so Firefox / WCAG
			// scrollable-region-focusable never flags a 1px scrollable block.
			const focusable = clips && (
				scroller.scrollWidth > scroller.clientWidth ||
				(style.overflowY !== "visible" &&
					style.overflowY !== "hidden" &&
					scroller.scrollHeight > scroller.clientHeight)
			);
			box.toggleAttribute("data-overflow", overflows);
			box.toggleAttribute(
				"data-at-end",
				scroller.scrollLeft + scroller.clientWidth >= scroller.scrollWidth - 1,
			);
			if (focusable) {
				scroller.tabIndex = 0;
				scroller.setAttribute("role", "group");
				scroller.setAttribute("aria-label", `${label} (scrolls sideways)`);
			} else if (scroller.getAttribute("role") === "group") {
				scroller.removeAttribute("tabindex");
				scroller.removeAttribute("role");
				scroller.removeAttribute("aria-label");
			}
		}
	};
	for (const { box, scroller } of scrollers) {
		scroller.addEventListener(
			"scroll",
			() =>
				box.toggleAttribute(
					"data-at-end",
					scroller.scrollLeft + scroller.clientWidth >=
						scroller.scrollWidth - 1,
				),
			{ passive: true },
		);
	}
	// Code in a table may break at its seams (`leptoskit_` / `platform`)
	// and a command at its spaces, so that no column grows wider than a
	// phone. Where a table has the room, its code stays whole instead: first
	// every command up to 40 characters on one line (`data-whole="all"`),
	// else only its names whole (`data-whole="names"`); a table that would
	// then scroll keeps its seams. One that scrolls even so is set tight
	// (`data-tight`): a size smaller, its names breaking at their seams too,
	// so a table that misses the column by a few pixels fits it.
	const tableScrollers = scrollers.filter(({ box }) =>
		box.classList.contains("lk-table")
	);
	for (const code of document.querySelectorAll(".lk-table td code")) {
		if ((code.textContent ?? "").length <= 40) {
			code.setAttribute("data-keep", "");
		}
	}
	// A phone's stacked table (its scroller doesn't clip) can't be measured
	// this way, so its code keeps its seams.
	const scrolls = ({ scroller }) =>
		getComputedStyle(scroller).overflowX !== "visible";
	const wider = ({ scroller }) =>
		scroller.scrollWidth > scroller.clientWidth + 1;
	// A table can fit its column and still not have the room: a name kept
	// whole that is wider than its cell breaks anywhere inside a word
	// (`APNS_TEAM_I` / `D`), worse than at its seams. The chips each level
	// keeps whole must each stay on one line.
	const kept = {
		all: "td code[data-keep]",
		names: "td code:not([data-long], [data-words])",
	};
	const splits = (level) => ({ box }) =>
		[...box.querySelectorAll(kept[level])].some((code) =>
			code.getClientRects().length > 1
		);
	const keepWhole = () => {
		for (const { box } of tableScrollers) {
			box.removeAttribute("data-whole");
			box.removeAttribute("data-tight");
		}
		const scrolling = tableScrollers.filter(scrolls);
		const tight = scrolling.filter(wider);
		let roomy = scrolling.filter((table) => !tight.includes(table));
		for (const { box } of tight) box.setAttribute("data-tight", "");
		for (const level of ["all", "names"]) {
			for (const { box } of roomy) box.setAttribute("data-whole", level);
			roomy = roomy.filter((table) => wider(table) || splits(level)(table));
		}
		for (const { box } of roomy) box.removeAttribute("data-whole");
	};
	// Wrapping long lines in code -------------------------------------------
	// Wrap shows on each block with a line too long for it, measured as the
	// block would scroll, so it stays there to switch wrapping off again.
	// One switch for the site: pressing it on any block wraps them all, and
	// the choice is remembered (theme.js applies it before the first paint).
	const wrapButtons = [...document.querySelectorAll(".lk-code .lk-wrap")];
	const wrapping = () => html.dataset.codeWrap === "on";
	const showWraps = () => {
		const on = wrapping();
		if (on) delete html.dataset.codeWrap;
		for (const button of wrapButtons) {
			const pre = button.closest(".lk-code")?.querySelector("pre");
			button.hidden = !(pre && pre.scrollWidth > pre.clientWidth + 1);
			button.setAttribute("aria-pressed", String(on));
		}
		if (on) html.dataset.codeWrap = "on";
	};
	for (const button of wrapButtons) {
		button.addEventListener("click", () => {
			// The pressed button holds its place on screen while the blocks
			// above it change height.
			const before = button.getBoundingClientRect().top;
			const on = !wrapping();
			if (on) html.dataset.codeWrap = "on";
			else delete html.dataset.codeWrap;
			try {
				if (on) localStorage.setItem("lk-code-wrap", "on");
				else localStorage.removeItem("lk-code-wrap");
			} catch {
				// Without storage the choice lasts for this page.
			}
			for (const other of wrapButtons) {
				other.setAttribute("aria-pressed", String(on));
			}
			measure();
			const moved = button.getBoundingClientRect().top - before;
			if (Math.abs(moved) >= 1) scrollBy({ top: moved, behavior: "instant" });
			announce(
				on ? "Long lines in code now wrap" : "Long lines in code now scroll",
			);
		});
	}
	const fitAll = () => {
		showWraps();
		keepWhole();
		measure();
	};
	fitAll();
	let lastWidth = innerWidth;
	addEventListener("resize", () => {
		if (innerWidth !== lastWidth) {
			lastWidth = innerWidth;
			fitAll();
		} else measure();
	}, { passive: true });
	document.fonts?.ready.then(fitAll);
	// So does anything that changes the text's width without resizing the
	// window: the lettering switch, late font faces, or a reader's own spacing
	// styles (a stylesheet added to the page, as WCAG's text-spacing check does),
	// which left blocks scrolling that a keyboard couldn't reach.
	let refitting = 0;
	const refit = () => {
		cancelAnimationFrame(refitting);
		refitting = requestAnimationFrame(fitAll);
	};
	document.fonts?.addEventListener?.("loadingdone", refit);
	if (scrollers.length) {
		const scrollerObserver = new ResizeObserver(refit);
		for (const { scroller } of scrollers) scrollerObserver.observe(scroller);
	}
	new MutationObserver(refit).observe(html, {
		attributeFilter: ["data-lettering", "data-zoom-layout"],
	});
	new MutationObserver(refit).observe(document.head, { childList: true });

	// Copy page Markdown for LLMs ---------------------------------------------
	// The page holds the button's place unseen; it shows only where there is
	// a clipboard to write to.
	for (const copyMd of document.querySelectorAll("[data-lk-copy-md]")) {
		if (!(copyMd instanceof HTMLButtonElement) || !navigator.clipboard) {
			continue;
		}
		const mdUrl = copyMd.getAttribute("data-lk-copy-md") ?? "";
		copyMd.hidden = false;
		let resetTimer = 0;
		copyMd.addEventListener("click", async () => {
			clearTimeout(resetTimer);
			try {
				const response = await fetch(mdUrl);
				if (!response.ok) throw new Error(String(response.status));
				await navigator.clipboard.writeText(await response.text());
				copyMd.textContent = "Copied Markdown";
				copyMd.setAttribute("data-copied", "");
				announce("Copied this page as Markdown");
				resetTimer = setTimeout(() => {
					copyMd.textContent = "Copy Markdown";
					copyMd.removeAttribute("data-copied");
				}, 1800);
			} catch {
				// Offline, or no clipboard permission: say so, and where the
				// page's Markdown is instead.
				copyMd.textContent = "Copy failed";
				copyMd.removeAttribute("data-copied");
				announce("Couldn't copy. Use View Markdown instead.");
				resetTimer = setTimeout(() => {
					copyMd.textContent = "Copy Markdown";
				}, 1800);
			}
		});
	}

	// Tabs --------------------------------------------------------------------
	const tabGroups = [...document.querySelectorAll("[data-lk-tabs]")];

	/** @param {string} label @param {boolean} remember */
	const selectTab = (label, remember) => {
		for (const group of tabGroups) {
			const tabs = [...group.querySelectorAll(":scope > .lk-tab")];
			if (!tabs.some((tab) => tab.dataset.label === label)) continue;

			for (const [index, tab] of tabs.entries()) {
				const selected = tab.dataset.label === label;
				tab.hidden = !selected;
				const button = group.querySelectorAll(".lk-tab-button")[index];
				button?.setAttribute("aria-selected", String(selected));
				button?.setAttribute("tabindex", selected ? "0" : "-1");
			}
		}

		if (remember) save("lk-tab", label);
	};

	for (const [groupIndex, group] of tabGroups.entries()) {
		const tabs = [...group.querySelectorAll(":scope > .lk-tab")];
		const list = document.createElement("div");
		list.className = "lk-tab-list";
		list.setAttribute("role", "tablist");
		// The list is named by the section it sits in, or failing that by its
		// choices, so a screen reader says what the tabs choose between.
		let heading = group.previousElementSibling;
		while (heading && !/^H[2-6]$/.test(heading.tagName)) {
			heading = heading.previousElementSibling;
		}
		if (heading?.id) list.setAttribute("aria-labelledby", heading.id);
		else {
			list.setAttribute(
				"aria-label",
				tabs.map((tab) => tab.dataset.label).join(", "),
			);
		}

		for (const [index, tab] of tabs.entries()) {
			const id = `lk-tab-${groupIndex}-${index}`;
			const button = document.createElement("button");
			button.type = "button";
			button.className = "lk-tab-button";
			button.id = `${id}-button`;
			button.textContent = tab.dataset.label || "";
			button.setAttribute("role", "tab");
			button.setAttribute("aria-controls", id);
			button.addEventListener(
				"click",
				() => selectTab(tab.dataset.label || "", true),
			);
			button.addEventListener("keydown", (event) => {
				// Arrows step round the tabs; Home and End jump to either end.
				const last = tabs.length - 1;
				const target = event.key === "ArrowRight"
					? (index + 1) % tabs.length
					: event.key === "ArrowLeft"
					? (index + last) % tabs.length
					: event.key === "Home"
					? 0
					: event.key === "End"
					? last
					: -1;
				if (target < 0) return;
				event.preventDefault();
				const next = tabs[target];
				selectTab(next.dataset.label || "", true);
				list.children[target]?.focus();
			});
			list.append(button);

			tab.id = id;
			tab.setAttribute("role", "tabpanel");
			tab.setAttribute("aria-labelledby", button.id);
		}

		group.prepend(list);
		group.setAttribute("data-ready", "");
		selectTab(tabs[0]?.dataset.label || "", false);
	}

	const rememberedTab = load("lk-tab");
	if (rememberedTab) selectTab(rememberedTab, false);

	// On this page (desktop observer + mobile collapsible details) ------------
	const tocLinks = new Map(
		[...document.querySelectorAll(".lk-toc a")].map((link) => [
			decodeURIComponent(link.getAttribute("href")?.slice(1) || ""),
			link,
		]),
	);
	const headings = [...tocLinks.keys()]
		.map((id) => document.getElementById(id))
		.filter((heading) => heading !== null);

	// The narrow-screen contents box closes once a heading in it is chosen,
	// and its summary names the section being read.
	const mobileToc = document.querySelector(".lk-toc-mobile");
	const mobileLinks = [...(mobileToc?.querySelectorAll("a") || [])];
	const mobileCurrent = mobileToc?.querySelector("[data-lk-toc-current]");
	mobileToc?.addEventListener("click", (event) => {
		if (event.target instanceof Element && event.target.closest("a")) {
			mobileToc.open = false;
		}
	});
	// Escape closes it from anywhere inside, as the drawer does, and gives
	// focus back to its summary.
	mobileToc?.addEventListener("keydown", (event) => {
		if (event.key !== "Escape" || !mobileToc.open) return;
		event.preventDefault();
		mobileToc.open = false;
		mobileToc.querySelector("summary")?.focus();
	});
	// Tabbing out of it closes it at once, so the open list's height
	// collapses before the next control is scrolled into view, never after
	// (which left that control under the header or above the screen).
	mobileToc?.addEventListener("focusout", (event) => {
		const next = event.relatedTarget;
		if (
			!mobileToc.open || !(next instanceof Element) ||
			mobileToc.contains(next)
		) return;
		mobileToc.open = false;
		requestAnimationFrame(() => next.scrollIntoView({ block: "nearest" }));
	});
	// A tap or click anywhere else puts it away too, as a menu would.
	document.addEventListener("pointerdown", (event) => {
		if (
			mobileToc?.open && event.target instanceof Node &&
			!mobileToc.contains(event.target)
		) {
			mobileToc.open = false;
		}
	}, { passive: true });
	// Left open while the reader scrolls on, it would cover half a phone's
	// screen: a scroll of more than a few lines closes it, unless focus is
	// in it (a keyboard user moving through its links).
	// Opening the stuck bar lengthens the page above the reader, and the
	// browser's scroll anchoring moves the page to keep the text in place:
	// that scroll comes from the opening, not the reader, so for a moment
	// after it the bar only takes note of where the page now is.
	let openedAt = 0;
	let settling = 0;
	const opened = () => {
		openedAt = scrollY;
		settling = performance.now() + 400;
	};
	mobileToc?.querySelector("summary")?.addEventListener("click", opened);
	mobileToc?.addEventListener("toggle", opened);
	addEventListener(
		"scroll",
		() => {
			if (!mobileToc?.open) return;
			if (performance.now() < settling) {
				openedAt = scrollY;
				return;
			}
			if (
				Math.abs(scrollY - openedAt) > 96 &&
				!mobileToc.querySelector(":focus-visible")
			) {
				mobileToc.open = false;
			}
		},
		{ passive: true },
	);

	// The section being read is the last heading above the top fifth of the
	// window, worked out once per frame while the page scrolls.
	if (headings.length > 0) {
		let pending = false;
		let shown;
		const mark = (links, id) => {
			for (const link of links) {
				const target = decodeURIComponent(
					link.getAttribute("href")?.slice(1) || "",
				);
				if (target === id) link.setAttribute("aria-current", "true");
				else link.removeAttribute("aria-current");
			}
		};
		const track = () => {
			pending = false;
			const line = Math.min(innerHeight * 0.2, 160);
			let current = [...headings].reverse().find((heading) =>
				heading.getBoundingClientRect().top <= line
			);
			// At the foot of the page a short last section can never reach
			// the line: there the section a reader jumped to (the address's
			// heading, if it is in view) or else the last heading in view is
			// the one being read.
			const root = document.documentElement;
			if (scrollY + innerHeight >= root.scrollHeight - 2) {
				const inView = (heading) => {
					const top = heading.getBoundingClientRect().top;
					return top >= 0 && top < innerHeight * 0.9;
				};
				const target = location.hash &&
					document.getElementById(decodeURIComponent(location.hash.slice(1)));
				if (target && headings.includes(target) && inView(target)) {
					current = target;
				} else {
					current = [...headings].reverse().find(inView) || current;
				}
			}
			if (current === shown) return;
			shown = current;
			mark(tocLinks.values(), current?.id);
			// A long chapter's list is taller than its column: it scrolls
			// itself (never the page) to keep the current entry in view.
			const active = current && tocLinks.get(current.id);
			const box = active?.closest(".lk-toc");
			if (active && box && box.scrollHeight > box.clientHeight) {
				const link = active.getBoundingClientRect();
				const frame = box.getBoundingClientRect();
				if (link.top < frame.top + 40 || link.bottom > frame.bottom - 40) {
					box.scrollTop += link.top - frame.top - box.clientHeight / 3;
				}
			}
			mark(mobileLinks, current?.id);
			if (mobileCurrent) {
				mobileCurrent.textContent = current
					? tocLinks.get(current.id)?.textContent?.trim() || ""
					: "";
			}
		};
		const schedule = () => {
			if (!pending) {
				pending = true;
				requestAnimationFrame(track);
			}
		};
		addEventListener("scroll", schedule, { passive: true });
		addEventListener("hashchange", schedule);
		track();
	}

	// Search ------------------------------------------------------------------
	const dialog =
		/** @type {HTMLDialogElement | null} */ (document.querySelector(
			"[data-lk-search]",
		));
	const openButton = document.querySelector("[data-lk-search-open]");
	const input = dialog?.querySelector("input");
	const results = dialog?.querySelector(".lk-search-results");

	if (dialog && openButton && input && results && "showModal" in dialog) {
		openButton.hidden = false;

		/** @type {Promise<Array<{page: string, heading: string | null, url: string, text: string}>> | null} */
		let index = null;
		let selected = 0;
		// A search shows its top results; "Show all" lists every one.
		const MAX_SEARCH_RESULTS = 12;
		let all = false;
		/** @type {[any[], string[], string] | null} */
		let last = null;
		const showAll = () => {
			if (!last) return;
			all = true;
			show(...last);
			announce(`Showing all ${last[0].length} results`);
		};

		const loadIndex = () => {
			index ??= fetch(`${root}_leptoskit/search.json`)
				.then((response) => {
					if (!response.ok) throw new Error(String(response.status));
					return response.json();
				})
				.catch((error) => {
					index = null;
					throw error;
				});
			return index;
		};

		/** @param {string} text */
		const escape = (text) =>
			text.replace(/[&<>"]/g, (character) => `&#${character.charCodeAt(0)};`);

		/** Single-pass highlighting prevents later terms from corrupting earlier `<mark>` tags.
		 * @param {string} text @param {string[]} terms */
		const mark = (text, terms) => {
			// The index holds text as typed; shown, an apostrophe between
			// letters is curled as the page curls it, and a typed one still
			// highlights it.
			const escaped = escape(text.replace(/(\p{L})'(\p{L})/gu, "$1\u2019$2"));
			const patterns = [...new Set(terms.filter(Boolean))]
				.sort((a, b) => b.length - a.length)
				.map((term) =>
					escape(term)
						.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
						.replace(/'/g, "['\u2019]")
				);
			if (patterns.length === 0) return escaped;
			return escaped.replace(
				new RegExp(`(${patterns.join("|")})`, "gi"),
				"<mark>$1</mark>",
			);
		};

		// A result's badge names its sidebar group, in the group's first
		// words ("Sign-in" for "Sign-in and identity"), so a hit says where
		// it lives in the book; a page outside the groups falls back to its
		// folder.
		const groups = new Map();
		for (
			const list of document.querySelectorAll(
				".lk-sidebar ul[aria-labelledby]",
			)
		) {
			const name = document
				.getElementById(list.getAttribute("aria-labelledby") ?? "")
				?.textContent?.trim()
				.split(" and ")[0];
			if (!name) continue;
			for (const link of list.querySelectorAll("a[href]")) {
				const path = new URL(link.getAttribute("href") ?? "", location.href)
					.pathname;
				if (!groups.has(path)) groups.set(path, name);
			}
		}
		/** @param {string} url */
		const sectionFor = (url) => {
			const group = groups.get(
				new URL(root + url.split("#")[0], location.href).pathname,
			);
			if (group) return group;
			const first = url.split("/")[0];
			if (first === "guide") return "Guide";
			if (first === "components") return "Components";
			if (first === "platforms") return "Platforms";
			if (first === "reference") return "Reference";
			if (first === "rpc") return "RPC";
			return "Docs";
		};

		/** @param {string} text @param {string[]} terms */
		const excerpt = (text, terms) => {
			const lower = text.toLowerCase();
			const first = Math.min(
				...terms.map((term) => lower.indexOf(term)).filter((at) => at >= 0),
			);
			// Start and end on whole words, never in the middle of one.
			let start = Number.isFinite(first) ? Math.max(0, first - 40) : 0;
			if (start > 0) {
				const space = text.indexOf(" ", start);
				start =
					space >= 0 && space < (Number.isFinite(first) ? first : start + 40)
						? space + 1
						: start;
			}
			// End on a whole word too, so the ellipsis never cuts a word, or
			// a highlight in it, in half: back to the last space, or on to the
			// next one when the last is too near the start.
			// About two lines of the result: the snippet ends in the text, on
			// a whole word, before the line clamp would cut it.
			let end = Math.min(text.length, start + 110);
			if (end < text.length) {
				const space = text.lastIndexOf(" ", end);
				if (space > start + 60) end = space;
				else {
					const next = text.indexOf(" ", end);
					end = next >= 0 ? next : text.length;
				}
			}
			// A cut after a full stop ends a sentence and needs no ellipsis;
			// after a comma or colon, the mark gives way to it ("saved it…",
			// not "saved it,…").
			let shown = text.slice(start, end);
			let tail = "";
			if (end < text.length) {
				if (/[.!?]["”’)]?$/.test(shown)) tail = "";
				else {
					shown = shown.replace(/[,;:–—-]+$/, "");
					tail = "…";
				}
			}
			return (start > 0 ? "…" : "") + shown + tail;
		};

		/** A table row's snippet, for a result found by the name in its
		 * first cell: from that name on, not the table's first row.
		 * @param {string} text @param {string} name */
		const rowOf = (text, name) => {
			let at = text.startsWith(name) ? 0 : text.indexOf(`· ${name}`);
			if (at > 0) at += 2;
			if (at < 0) at = text.indexOf(name);
			if (at <= 0) return excerpt(text, []);
			return "…" + excerpt(text.slice(at), []);
		};

		const highlight = () => {
			const options = [...results.querySelectorAll('[role="option"]')];
			input.setAttribute("aria-expanded", String(options.length > 0));
			input.removeAttribute("aria-activedescendant");
			for (const [position, item] of options.entries()) {
				item.id = `lk-result-${position}`;
				item.setAttribute("aria-selected", String(position === selected));
				if (position === selected) {
					input.setAttribute("aria-activedescendant", item.id);
					item.scrollIntoView({ block: "nearest" });
				}
			}
		};

		/** How well `term` matches `field`: a whole word, the start of a word,
		 * or somewhere inside one.
		 * @param {string} field @param {string} term */
		const quality = (field, term) => {
			const at = field.indexOf(term);
			if (at < 0) return 0;
			const word = new RegExp(
				`(^|[^a-z0-9])${term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`,
				"g",
			);
			let best = 1;
			for (const match of field.matchAll(word)) {
				const end = match.index + match[0].length;
				// A plural counts as the whole word ("passkey" in "Passkeys"),
				// so a page named for the thing outranks a section that
				// names it once.
				const whole = !/^[a-z0-9]/.test(field.slice(end)) ||
					/^e?s(?![a-z0-9])/.test(field.slice(end));
				best = Math.max(best, whole ? 3 : 2);
				if (best === 3) break;
			}
			return best;
		};

		// Words readers search for that the docs spell another way.
		const SYNONYMS = {
			auth: ["sign-in", "authentication"],
			authentication: ["sign-in"],
			login: ["sign-in"],
			signin: ["sign-in"],
			ota: ["code push", "over-the-air"],
			deploy: ["deploying"],
			webview: ["web view"],
			webviews: ["web view"],
			env: ["environment", "secret"],
			// The CLI's short name.
			lk: ["leptoskit"],
		};

		// Whole questions readers type, and the pages that answer them first.
		const ANSWERS = {
			"get started": ["Installation", "Creating a project"],
			"getting started": ["Installation", "Creating a project"],
			"quick start": ["Installation", "Creating a project"],
			quickstart: ["Installation", "Creating a project"],
			install: ["Installation"],
			"lk dev": ["Building and serving"],
			"leptoskit dev": ["Building and serving"],
			"new project": ["Creating a project"],
			"sign in": ["Sign-in"],
			"sign-in": ["Sign-in"],
			signin: ["Sign-in"],
			login: ["Sign-in"],
			"log in": ["Sign-in"],
			auth: ["Sign-in"],
			deploy: [
				"Choosing how to deploy",
				"LeptosKit Cloud",
				"Self-hosting a server",
			],
			deployment: [
				"Choosing how to deploy",
				"LeptosKit Cloud",
				"Self-hosting a server",
			],
			router: ["File routes"],
			notification: ["Notifications"],
			notifications: ["Notifications"],
			routing: ["File routes"],
			oauth: ["Sign in with other sites"],
			oidc: ["Sign in with other sites"],
			"social login": ["Sign in with other sites"],
			"hot reload": ["Building and serving"],
			"live reload": ["Building and serving"],
			"hot reloading": ["Building and serving"],
			"live reloading": ["Building and serving"],
			watch: ["Building and serving"],
			env: ["Secret management", "Configuration"],
			"env vars": ["Secret management", "Configuration"],
			"environment variable": ["Secret management", "Configuration"],
			"environment variables": ["Secret management", "Configuration"],
			// The reactive core the landing page's sample starts from.
			signal: ["Screen state"],
			signals: ["Screen state"],
			rwsignal: ["Screen state"],
			reactive: ["Screen state"],
			reactivity: ["Screen state"],
			state: ["Screen state"],
			pricing: ["Plans, invites, and billing"],
			price: ["Plans, invites, and billing"],
			prices: ["Plans, invites, and billing"],
			plans: ["Plans, invites, and billing"],
			billing: ["Plans, invites, and billing"],
			cost: ["Plans, invites, and billing"],
			// A file or engine's name finds the page that sets it up before
			// the sections that mention it in passing.
			"leptoskit.toml": ["Configuration"],
			"leptoskit toml": ["Configuration"],
			toml: ["Configuration"],
			config: ["Configuration"],
			sqlite: ["The database", "A database while you develop"],
			postgres: ["The database", "A database while you develop"],
			postgresql: ["The database", "A database while you develop"],
			database: ["The database"],
			db: ["The database"],
			migration: ["Migrations"],
			migrations: ["Migrations"],
			migrate: ["Migrations"],
			// The landing page's comparison link speaks of Leptos and web
			// views; their names find the comparison, then the figures.
			leptos: ["How leptoskit works#How it compares", "Benchmarks"],
			"leptos vs": ["How leptoskit works#How it compares", "Benchmarks"],
			"vs leptos": ["How leptoskit works#How it compares", "Benchmarks"],
			dioxus: ["How leptoskit works#How it compares", "Benchmarks"],
			tauri: ["How leptoskit works#How it compares", "Benchmarks"],
			flutter: ["How leptoskit works#How it compares", "Benchmarks"],
			"react native": ["How leptoskit works#How it compares", "Benchmarks"],
			electron: ["How leptoskit works#How it compares", "Benchmarks"],
			"web view": ["How leptoskit works#How it compares", "Benchmarks"],
			webview: ["How leptoskit works#How it compares", "Benchmarks"],
			compare: ["How leptoskit works#How it compares", "Benchmarks"],
			comparison: ["How leptoskit works#How it compares", "Benchmarks"],
			"how it compares": ["How leptoskit works#How it compares", "Benchmarks"],
			alternative: ["How leptoskit works#How it compares", "Benchmarks"],
			alternatives: ["How leptoskit works#How it compares", "Benchmarks"],
			playground: ["Examples"],
			sandbox: ["Examples"],
			"try online": ["Examples"],
			"try in browser": ["Examples"],
		};
		// Each sign-in provider's page answers its name, with or without
		// "sign in" or "login" around it.
		for (
			const provider of [
				"Google",
				"Apple",
				"Microsoft",
				"Facebook",
				"Discord",
				"LinkedIn",
				"GitLab",
				"Slack",
				"Twitch",
				"Spotify",
				"Reddit",
				"Amazon",
				"Dropbox",
				"Bitbucket",
				"Notion",
				"Zoom",
				"TikTok",
				"Yahoo",
			]
		) {
			const name = provider.toLowerCase();
			for (
				const query of [
					name,
					`sign ${name}`,
					`sign-in ${name}`,
					`${name} sign`,
					`${name} sign-in`,
					`login ${name}`,
					`${name} login`,
				]
			) {
				ANSWERS[query] ??= [provider];
			}
		}
		// Small words a question carries that every page has.
		const STOPWORDS = new Set([
			"a",
			"an",
			"and",
			"the",
			"in",
			"on",
			"of",
			"to",
			"for",
			"with",
			"how",
			"do",
			"i",
			"is",
			"my",
		]);

		/** `term` and, for a plural, its singular ("secrets" finds "secret",
		 * "matches" finds "match"), or for an "-ing" word its stem.
		 * @param {string} term */
		const forms = (term) => {
			// "routing" finds "route" and "router", "testing" "test".
			if (term.length > 5 && term.endsWith("ing")) {
				return [term, term.slice(0, -3)];
			}
			if (term.length > 4 && /(ch|sh|ss|x|z)es$/.test(term)) {
				return [term, term.slice(0, -2)];
			}
			if (term.length > 3 && term.endsWith("s") && !term.endsWith("ss")) {
				return [term, term.slice(0, -1)];
			}
			return [term];
		};

		/** The best `quality` of `term`, or of a word it stands for.
		 * @param {string} field @param {string} term */
		const best = (field, term) =>
			Math.max(
				...forms(term).flatMap((form) => [
					quality(field, form),
					...(SYNONYMS[form] || []).map((word) => quality(field, word)),
				]),
			);

		/** How many edits apart `a` and `b` are (an insertion, a deletion, a
		 * substitution, or two letters swapped), or `limit + 1` once they are
		 * further apart than `limit`.
		 * @param {string} a @param {string} b @param {number} limit */
		const edits = (a, b, limit) => {
			if (Math.abs(a.length - b.length) > limit) return limit + 1;
			let before = [];
			let row = Array.from({ length: b.length + 1 }, (_, at) => at);
			for (let i = 1; i <= a.length; i++) {
				const next = [i];
				let lowest = i;
				for (let j = 1; j <= b.length; j++) {
					const cost = a[i - 1] === b[j - 1] ? 0 : 1;
					let value = Math.min(row[j] + 1, next[j - 1] + 1, row[j - 1] + cost);
					if (
						i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]
					) {
						value = Math.min(value, before[j - 2] + 1);
					}
					next.push(value);
					lowest = Math.min(lowest, value);
				}
				if (lowest > limit) return limit + 1;
				before = row;
				row = next;
			}
			return Math.min(row[b.length], limit + 1);
		};

		/** The words of every title, heading and listed name, with how often
		 * each appears, built once for spelling suggestions.
		 * @type {Map<string, number> | undefined} */
		let vocabulary;
		const words = (entries) => {
			if (vocabulary) return vocabulary;
			vocabulary = new Map();
			for (const entry of entries) {
				const text = [entry.page, entry.heading || "", ...(entry.terms || [])]
					.join(" ")
					.toLowerCase();
				for (const word of text.match(/[a-z][a-z0-9-]{3,}/g) || []) {
					vocabulary.set(word, (vocabulary.get(word) || 0) + 1);
				}
			}
			return vocabulary;
		};

		/** The title word nearest `term`: one typo away, or two from five
		 * letters ("pasky" finds "passkey"). The fewest edits wins, then a
		 * word that starts with the same letter (a first letter is seldom
		 * the mistyped one: "pasky" is not "tasks"), then the commonest.
		 * `term` itself when nothing is that near.
		 * @param {string} term @param {Map<string, number>} known */
		const correct = (term, known) => {
			if (term.length < 4 || known.has(term)) return term;
			const limit = term.length >= 5 ? 2 : 1;
			let found = term;
			let best = [limit + 1, 1, 0];
			for (const [word, count] of known) {
				const distance = edits(term, word, limit);
				if (distance > limit) continue;
				const score = [distance, word[0] === term[0] ? 0 : 1, -count];
				const better = score[0] - best[0] || score[1] - best[1] ||
					score[2] - best[2];
				if (better < 0) {
					found = word;
					best = score;
				}
			}
			return found;
		};

		// Before a word is typed: the first chapters, leaving out the page
		// being read.
		// Where a reader can ask when the docs have no answer.
		const repository = document.querySelector(".lk-sidebar-repository")
			?.getAttribute("href") || "";

		// What a reader most often comes for, offered before a word is
		// typed: the first steps, then one page for each kind of work. A
		// site without these pages offers its first chapters instead.
		const TASKS = [
			"guide/01-installation.html",
			"guide/02-creating.html",
			"guide/07-shared-components.html",
			"guide/10-file-routes.html",
			"guide/22-database.html",
			"guide/23-sign-in.html",
			"guide/41-leptoskit-cloud.html",
		];

		/** Lists the common tasks (or the first chapters) under `heading`,
		 * after `before` (the empty result's message) and before `after`
		 * (more options).
		 * @param {string} heading @param {string} before @param {string} after */
		const renderQuickLinks = (heading = "Jump to", before = "", after = "") => {
			const chapters = [
				...document.querySelectorAll(
					".lk-sidebar > nav > ul.lk-nav-list > li > a, .lk-sidebar > nav > ul.lk-nav-list > li > .lk-nav-row > a",
				),
			];
			const tasks = TASKS.map((path) =>
				chapters.find((link) =>
					(link.getAttribute("href") || "").endsWith(path)
				)
			).filter((link) => link !== undefined);
			const links = (tasks.length >= 4 ? tasks : chapters)
				.filter((link) => link.getAttribute("aria-current") !== "page")
				.slice(0, 6);
			// After a search that found nothing, Enter shouldn't leave for the
			// first chapter: nothing is chosen until an arrow key chooses it.
			selected = before ? -1 : 0;
			if (links.length === 0) {
				results.innerHTML = before + after;
				highlight();
				return;
			}
			results.innerHTML = before +
				`<li class="lk-search-heading" role="presentation" aria-hidden="true">${heading}</li>` +
				links
					.map((link) => {
						const href = link.getAttribute("href") || "#";
						const label = link.textContent?.trim() || "";
						return `<li role="none"><a role="option" tabindex="-1" href="${
							escape(href)
						}"><span class="lk-result-title">${escape(label)}</span></a></li>`;
					})
					.join("") +
				after;
			highlight();
		};

		const search = async () => {
			all = false;
			const query = input.value.trim().toLowerCase();
			const typed = query.split(/\s+/).filter(Boolean);
			// "sign in with google" searches for "sign" and "google"; a query
			// of nothing but small words keeps them.
			const kept = typed.filter((word) => !STOPWORDS.has(word));
			const terms = kept.length > 0 ? kept : typed;
			if (terms.length === 0) {
				renderQuickLinks();
				return;
			}

			// Clear any previous selection while loading so pressing Enter before
			// the index resolves never navigates to a stale result.
			selected = -1;
			let entries;
			try {
				entries = await loadIndex();
			} catch {
				if (input.value.trim().toLowerCase() !== query) return;
				renderQuickLinks(
					"Jump to",
					`<li class="lk-search-empty" role="presentation" aria-hidden="true">Couldn’t load the search index. Type again to retry.</li>`,
				);
				announce("Couldn't load the search index. Type again to retry.");
				return;
			}
			if (input.value.trim().toLowerCase() !== query) return;

			let shown = rank(entries, terms, query);
			// Nothing for a misspelling ("tabel"): search again with the
			// nearest title words, and say so.
			let corrected = "";
			if (shown.length === 0) {
				const known = words(entries);
				const fixed = terms.map((term) => correct(term, known));
				if (fixed.some((term, at) => term !== terms[at])) {
					shown = rank(entries, fixed, fixed.join(" "));
					if (shown.length > 0) corrected = fixed.join(" ");
				}
			}
			show(shown, corrected ? corrected.split(" ") : terms, corrected);
		};

		/** The entries that match every term, best first, at most three from
		 * one page.
		 * @param {any[]} entries @param {string[]} terms @param {string} query */
		const rank = (entries, terms, query) => {
			// A whole-word match in a title beats a word that merely starts
			// with the term, which beats a match buried in body text. A page's
			// own entry outranks its sections when the page is what matched,
			// and experimental entries sink below finished ones.
			const answers = ANSWERS[query] || ANSWERS[terms.join(" ")] || [];
			// A word found in a quarter of the docs or more ("add", "use",
			// "get") beside a rarer one is optional: the rarer word finds the
			// page and the common one only ranks it, so "add a button" finds
			// Button and not every page that adds something and has a button.
			const lower = (entry) => (entry.lower ??= entry.text.toLowerCase());
			const common = new Set(
				terms.length > 1
					? terms.filter((term) =>
						entries.filter((entry) => lower(entry).includes(term)).length >
							entries.length / 4
					)
					: [],
			);
			if (common.size === terms.length) common.clear();
			const needed = terms.filter((term) => !common.has(term));
			const scored = [];
			for (const [position, entry] of entries.entries()) {
				const page = entry.page.toLowerCase();
				const heading = (entry.heading || "").toLowerCase();
				const text = lower(entry);
				const title = heading || page;
				// Names the section's tables list, such as components, count
				// like its heading, and an exact name ranks above any heading.
				const names = entry.terms || [];
				const named = names.find((name) => name.toLowerCase() === query);
				// A page that answers the question comes first, whatever its
				// words; "Page#Heading" names a section that does.
				const answer = answers.indexOf(
					entry.heading ? `${entry.page}#${entry.heading}` : entry.page,
				);
				if (answer >= 0) {
					scored.push({
						entry,
						named,
						answer: true,
						score: 1000 - answer,
						position,
						length: title.length,
					});
					continue;
				}
				// The API reference's entry for a name comes before a guide's
				// table that also lists it.
				let score = named ? (entry.url.includes("reference/") ? 11 : 10) : 0;
				for (const term of terms) {
					const inTitle = Math.max(
						best(title, term),
						...names.map((name) => quality(name.toLowerCase(), term)),
					);
					const inPage = heading ? best(page, term) : 0;
					const inText = best(text, term);
					const hit = inTitle * 6 + inPage * 2 + Math.min(inText, 2);
					if (hit === 0) {
						if (common.has(term)) continue;
						score = 0;
						break;
					}

					score += hit;
				}
				if (score === 0) continue;
				// A page whose own title matches every term, even as the start
				// of a word, outranks the sections that mention it.
				if (!entry.heading && needed.every((term) => best(page, term) >= 2)) {
					score += needed.every((term) => best(page, term) === 3) ? 10 : 8;
				}
				if (/experimental/.test(title)) score *= 0.6;
				scored.push({
					entry,
					named,
					score,
					position,
					length: (named || title).length,
				});
			}

			const hasPlay = Boolean(document.querySelector('a[href="/play/"]'));
			if (
				hasPlay &&
				/^(playground|sandbox|try online|try in browser|play)$/.test(query)
			) {
				scored.unshift({
					entry: {
						page: "Playground",
						heading: "",
						url: "/play/",
						text:
							"Write real Rust, compile leptoskit components, and run them in your browser with nothing installed.",
					},
					named: undefined,
					answer: true,
					score: 1100,
					position: -1,
					length: 10,
				});
			}

			scored.sort((a, b) =>
				b.score - a.score || a.length - b.length || a.position - b.position
			);

			// At most three results from one page, so one long chapter can't
			// fill the list, and one result for a section that sibling pages
			// share ("What sign-in gets" on every provider's page).
			const perPage = new Map();
			const shared = new Set();
			return scored.filter(({ entry }) => {
				const count = (perPage.get(entry.page) || 0) + 1;
				perPage.set(entry.page, count);
				if (entry.heading) {
					const folder = entry.url.slice(0, entry.url.lastIndexOf("/"));
					const key = `${folder}\n${entry.heading}`;
					if (shared.has(key)) return false;
					shared.add(key);
				}
				return count <= 3;
			});
		};

		/** Lists `shown`, highlighting `terms`; `corrected` names the spelling
		 * searched instead of what was typed.
		 * @param {any[]} shown @param {string[]} terms @param {string} corrected */
		const show = (shown, terms, corrected) => {
			last = [shown, terms, corrected];
			selected = all ? Math.min(MAX_SEARCH_RESULTS, shown.length - 1) : 0;
			if (shown.length === 0) {
				// Nothing found still leaves somewhere to go: the first chapters,
				// and where to ask.
				const asked = input.value.trim();
				const issues = /github\.com/.test(repository)
					? `<li role="none"><a role="option" tabindex="-1" href="${
						escape(repository.replace(/\/$/, ""))
					}/issues"><span class="lk-result-title">Ask on GitHub<span aria-hidden="true">\u00a0↗</span><span class="lk-visually-hidden"> (external)</span></span><span class="lk-result-text">Open an issue about what you were looking for</span></a></li>`
					: "";
				// The message is announced, so the list doesn't read it again.
				renderQuickLinks(
					"Or start from",
					`<li class="lk-search-empty" role="presentation" aria-hidden="true">Nothing matches “${
						escape(asked)
					}”.</li>`,
					issues,
				);
				announce(`Nothing matches ${asked}`);
				return;
			}

			const count = all
				? shown.length
				: Math.min(shown.length, MAX_SEARCH_RESULTS);
			// The count says how many matched, not only how many are shown.
			announce(
				`${
					shown.length > count
						? `Top ${count} of ${shown.length} results`
						: `${count} result${count === 1 ? "" : "s"}`
				}${corrected ? ` for ${corrected}` : ""}`,
			);
			const note = corrected
				? `<li class="lk-search-heading" role="presentation" aria-hidden="true">Showing results for “${
					escape(corrected)
				}”</li>`
				: "";
			results.innerHTML = note + shown
				.slice(0, count)
				.map(({ entry, named, answer }) => {
					// A badge that only repeats its page's name ("Sign-in" on
					// the Sign-in page) is left out.
					const section = entry.url.startsWith("/")
						? ""
						: sectionFor(entry.url);
					const badge = section &&
							section.toLowerCase() !== entry.page.toLowerCase()
						? `<span class="lk-result-badge">${escape(section)}</span>`
						: "";
					// A component or term found in a section is named with its
					// page, which says where it is better than the section does.
					const title = named
						? `${badge}${mark(named, terms)} <span class="lk-result-page">· ${
							escape(entry.page)
						}</span>`
						: entry.heading
						? `${badge}${
							mark(entry.heading, terms)
						} <span class="lk-result-page">· ${escape(entry.page)}</span>`
						: `${badge}${mark(entry.page, terms)}`;
					// Matched by its name, a result's snippet is how its section
					// starts, not the first table row that mentions the name;
					// a name from a table shows its own row.
					const name = (named || entry.heading || entry.page).toLowerCase();
					const byName = answer ||
						terms.every((term) => name.includes(term));
					const href = entry.url.startsWith("/")
						? escape(entry.url)
						: `${root}${escape(entry.url)}`;
					return `<li role="none"><a role="option" tabindex="-1" href="${href}"><span class="lk-result-title">${title}</span><span class="lk-result-text">${
						mark(
							named
								? rowOf(entry.text, named)
								: excerpt(entry.text, byName ? [] : terms),
							terms,
						)
					}</span></a></li>`;
				})
				.join("") +
				// A list cut short says so on screen too, and its last option
				// shows the rest.
				(shown.length > count
					? `<li role="none"><a role="option" tabindex="-1" href="#" data-lk-search-all><span class="lk-result-title">Show all ${shown.length} results</span><span class="lk-result-text">These are the top ${count}. Adding a word narrows them.</span></a></li>`
					: "");
			highlight();
		};

		let returnFocusTo = null;
		const open = () => {
			if (dialog.open) return;
			returnFocusTo = document.activeElement instanceof HTMLElement
				? document.activeElement
				: openButton;
			dialog.showModal();
			input.select();
			if (!input.value.trim()) renderQuickLinks();
			loadIndex().catch(() => {});
		};
		dialog.addEventListener("close", () => {
			if (returnFocusTo instanceof HTMLElement && returnFocusTo.isConnected) {
				returnFocusTo.focus({ preventScroll: true });
			}
			returnFocusTo = null;
		});

		openButton.addEventListener("click", open);
		// A missing page offers a search for the words of its address:
		// "/docs/guide/23-sign-in.html" searches for "sign in".
		for (
			const button of document.querySelectorAll("[data-lk-search-missing]")
		) {
			button.hidden = false;
			button.addEventListener("click", () => {
				const segments = location.pathname
					.split("/")
					.filter((part) => part && !/^index(?:\.html?)?$/i.test(part));
				const words = decodeURIComponent(segments.pop() || "")
					.replace(/\.html?$/i, "")
					.replace(/^\d+-/, "")
					.replace(/[-_]+/g, " ")
					.trim();
				input.value = words === "404" ? "" : words;
				open();
				search();
			});
		}
		input.addEventListener("input", search);
		input.addEventListener("keydown", (event) => {
			const options = results.querySelectorAll('a[role="option"]');
			const count = options.length;
			if (event.key === "ArrowDown" || event.key === "ArrowUp") {
				event.preventDefault();
				if (count === 0) return;
				const down = event.key === "ArrowDown";
				selected = selected < 0
					? (down ? 0 : count - 1)
					: (selected + (down ? 1 : -1) + count) % count;
				highlight();
			} else if (event.key === "Enter") {
				const link = options[selected];
				if (link instanceof HTMLAnchorElement) {
					event.preventDefault();
					if (link.hasAttribute("data-lk-search-all")) showAll();
					else location.href = link.href;
				}
			} else if (event.key === "Escape") {
				// A search field's Escape would only clear the query; this
				// closes the dialog in one press, as its "esc" says.
				event.preventDefault();
				dialog.close();
			}
		});
		results.addEventListener("pointermove", (event) => {
			const option = event.target instanceof Element
				? event.target.closest('[role="option"]')
				: null;
			if (!option) return;
			const options = [...results.querySelectorAll('[role="option"]')];
			const idx = options.indexOf(option);
			if (idx >= 0 && idx !== selected) {
				selected = idx;
				highlight();
			}
		});
		dialog.addEventListener("click", (event) => {
			if (event.target === dialog) dialog.close();
		});
		dialog
			.querySelector("[data-lk-search-close]")
			?.addEventListener("click", () => dialog.close());
		results.addEventListener("click", (event) => {
			if (!(event.target instanceof Element)) return;
			if (event.target.closest("[data-lk-search-all]")) {
				event.preventDefault();
				showAll();
				input.focus();
			} else if (event.target.closest("a")) dialog.close();
		});

		document.addEventListener("keydown", (event) => {
			if (event.key.toLowerCase() === "k" && (event.metaKey || event.ctrlKey)) {
				event.preventDefault();
				if (dialog.open) dialog.close();
				else open();
			}
		});
		// The shortcut is ⌘K on Apple devices.
		if (/Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent)) {
			const key = document.querySelector("[data-lk-search-key]");
			if (key) key.textContent = "⌘K";
		}
	}

	// Live reload -------------------------------------------------------------
	if ("liveReload" in html.dataset) {
		/** @param {string | null} seen */
		const poll = async (seen) => {
			try {
				const response = await fetch(
					`${root}_leptoskit/live?since=${seen ?? 0}`,
					{ cache: "no-store" },
				);
				const generation = await response.text();
				if (seen !== null && generation !== seen) {
					location.reload();
					return;
				}

				poll(generation);
			} catch {
				setTimeout(() => poll(seen), 1000);
			}
		};
		poll(null);
	}
})();
