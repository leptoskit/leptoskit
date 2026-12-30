const source = document.querySelector("#source");
const status = document.querySelector("#status");
const elapsedEl = document.querySelector("#elapsed");
const announceEl = document.querySelector("#editor-announce");
const run = document.querySelector("#run");
const reloadBtn = document.querySelector("#reload");
const stopBtn = document.querySelector("#stop");
const starterSelect = document.querySelector("#starter");
const shareBtn = document.querySelector("#share");
const output = document.querySelector("#output");
const diagnostics = document.querySelector("#diagnostics");
const starter = source.value;

// Each starter's source matches one the playground service compiles ahead
// of time (leptoskit_playground_server), so picking it runs at once.
const examples = {
	Counter: starter,
	Form: starter.replace(
		'Text("A small idea starts here")',
		'TextInput().placeholder("Your next idea")',
	),
	List: starter.replace(
		'Text("A small idea starts here")',
		'View().children(["Sketch", "Build", "Ship"].map(Text))',
	),
	Motion: starter.replace(
		'Text("A small idea starts here")',
		'Text("Hello, motion").motion(Motion::enter(Pose::new().scale(0.3)).spring(Spring::BOUNCY))',
	),
	Layout: starter.replace(
		'"p-8 gap-4 flex-col"',
		'"p-8 gap-4 flex-row flex-wrap"',
	),
};

// Theme & plain lettering ----------------------------------------------------
const root = document.documentElement;
const themeButton = document.getElementById("play-theme");
const letteringButton = document.getElementById("play-lettering");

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
	const system = matchMedia("(prefers-color-scheme: dark)");
	const isDark = () =>
		root.dataset.theme === "dark" ||
		(!root.dataset.theme && system.matches);
	const updateThemeLabel = () =>
		themeButton.setAttribute(
			"aria-label",
			isDark() ? "Switch to the light theme" : "Switch to the dark theme",
		);
	updateThemeLabel();
	system.addEventListener("change", () => {
		updateThemeLabel();
		paintBar();
	});
	themeButton.addEventListener("click", () => {
		root.dataset.themeSwitching = "";
		requestAnimationFrame(() =>
			requestAnimationFrame(() => delete root.dataset.themeSwitching)
		);
		const next = isDark() ? "light" : "dark";
		const followed = system.matches ? "dark" : "light";
		try {
			if (next === followed) {
				delete root.dataset.theme;
				localStorage.removeItem("lk-theme");
			} else {
				root.dataset.theme = next;
				localStorage.setItem("lk-theme", next);
			}
		} catch {
			root.dataset.theme = next;
		}
		updateThemeLabel();
		paintBar();
	});
}

if (letteringButton) {
	const nameLettering = () => {
		const name = root.dataset.lettering === "plain"
			? "Switch to drawn lettering"
			: "Switch to plain lettering";
		letteringButton.setAttribute("aria-label", name);
		letteringButton.title = name;
	};
	nameLettering();
	letteringButton.addEventListener("click", () => {
		const plain = root.dataset.lettering !== "plain";
		if (plain) root.dataset.lettering = "plain";
		else delete root.dataset.lettering;
		try {
			localStorage.setItem("lk-lettering", plain ? "plain" : "drawn");
		} catch {
			// Without storage the choice lasts until the page is left.
		}
		nameLettering();
	});
}

// OS-adapted keyboard shortcut label
const shortcutMod = document.getElementById("shortcut-mod");
if (shortcutMod) {
	const apple = /Mac|iPhone|iPad|iPod/i.test(
		navigator.userAgentData?.platform ?? navigator.platform ?? "",
	);
	shortcutMod.textContent = apple ? "⌘" : "Ctrl";
}

// Header crowd, zoom layout & wrapped H1 underline ---------------------------
const header = document.querySelector(".play-header");
if (header) {
	const brandStart = header.querySelector(".play-header-start");
	const actions = header.querySelector(".play-header-actions");
	const collides = () => {
		if (!brandStart || !actions) return false;
		const a = brandStart.getBoundingClientRect();
		const b = actions.getBoundingClientRect();
		const sameRow = Math.abs(a.top - b.top) < Math.min(a.height, b.height);
		return header.scrollWidth > header.clientWidth + 1 ||
			(sameRow && a.right > b.left - 6);
	};
	const fitHeader = () => {
		delete header.dataset.crowded;
		const rootFs = parseFloat(getComputedStyle(root).fontSize) || 16;
		const zoomed = rootFs > 17;
		const vwRem = innerWidth / rootFs;
		const vhRem = innerHeight / rootFs;
		root.toggleAttribute("data-play-stacked", zoomed && vwRem < 56);
		header.toggleAttribute(
			"data-unstick",
			(zoomed && vhRem <= 34) || vhRem <= 34,
		);
		if (collides()) {
			header.dataset.crowded = "name";
			if (collides()) header.dataset.crowded = "words";
		}
	};
	let raf = 0;
	const refit = () => {
		cancelAnimationFrame(raf);
		raf = requestAnimationFrame(fitHeader);
	};
	new ResizeObserver(refit).observe(header);
	new MutationObserver(fitHeader).observe(document.head, { childList: true });
	new MutationObserver(fitHeader).observe(root, {
		attributeFilter: ["data-lettering"],
	});
	addEventListener("resize", refit, { passive: true });
	document.fonts?.ready.then(refit);
	fitHeader();
}

const playTitle = document.querySelector("#playground h1");
if (playTitle) {
	const measurePlayTitle = () => {
		const range = document.createRange();
		range.selectNodeContents(playTitle);
		const rects = [...range.getClientRects()].filter((rect) => rect.width > 0);
		if (!rects.length) return;
		const bottom = Math.max(...rects.map((rect) => rect.bottom));
		const last = rects.filter((rect) => bottom - rect.bottom < 4);
		if (last.length === rects.length) {
			playTitle.style.removeProperty("--play-title-last");
			return;
		}
		const left = playTitle.getBoundingClientRect().left;
		const right = Math.max(...last.map((rect) => rect.right));
		playTitle.style.setProperty(
			"--play-title-last",
			`${Math.ceil(right - left)}px`,
		);
	};
	let titleRaf = 0;
	const queuePlayTitle = () => {
		cancelAnimationFrame(titleRaf);
		titleRaf = requestAnimationFrame(measurePlayTitle);
	};
	new ResizeObserver(queuePlayTitle).observe(playTitle);
	document.fonts?.ready.then(measurePlayTitle);
	measurePlayTitle();
}

// Playground runtime ---------------------------------------------------------
const placeholder = output.querySelector(".play-empty");
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
let frame;
let bundle;
let bundleSent = false;
let lastHeartbeat = 0;
let lastCompileSeconds = "0.0";
let active;
let stalledAnnounced = false;
let shareTimer = 0;
let lastStarter = starterSelect?.value ?? "Counter";

function announceEditor(message) {
	if (!announceEl) return;
	announceEl.textContent = "";
	requestAnimationFrame(() => {
		announceEl.textContent = message;
	});
}

function syncControls() {
	if (reloadBtn) reloadBtn.disabled = !bundle;
	if (stopBtn) stopBtn.disabled = !frame && !active;
}

function setStatus(message, elapsedText = "") {
	status.textContent = message;
	if (elapsedEl) elapsedEl.textContent = elapsedText;
}

function clearDiagnostics() {
	diagnostics.replaceChildren();
	diagnostics.hidden = true;
}

function stop() {
	frame?.remove();
	frame = undefined;
	active?.abort();
	stalledAnnounced = false;
	if (placeholder && !output.firstChild) output.replaceChildren(placeholder);
	setStatus("Stopped · Reload to start the app again");
	syncControls();
}

function mount() {
	if (!bundle) return;
	frame?.remove();
	frame = undefined;
	active?.abort();
	stalledAnnounced = false;

	frame = document.createElement("iframe");
	bundleSent = false;
	frame.title = "Your compiled leptoskit app";
	frame.sandbox = "allow-scripts";
	frame.src = "/play/frame.html";
	output.replaceChildren(frame);
	// Stacked on a phone, the preview is under the editor: bring it into
	// view, or Run would seem to do nothing.
	if (matchMedia("(max-width: 900px)").matches) {
		output.scrollIntoView({
			block: "nearest",
			behavior: reducedMotion.matches ? "auto" : "smooth",
		});
	}
	lastHeartbeat = Date.now();
	setStatus("Starting preview…");
	syncControls();
}

addEventListener("message", (event) => {
	if (
		!frame || event.source !== frame.contentWindow || event.origin !== "null"
	) return;
	if (event.data?.type === "ready" && !bundleSent) {
		bundleSent = true;
		frame.contentWindow.postMessage({ type: "bundle", ...bundle }, "*");
	}
	if (event.data?.type === "heartbeat") {
		lastHeartbeat = Date.now();
		stalledAnnounced = false;
	}
	if (event.data?.type === "mounted") {
		stalledAnnounced = false;
		setStatus(
			`Running · your app is live · compiled in ${lastCompileSeconds}s`,
		);
	}
	if (event.data?.type === "runtime-error") {
		setStatus(`Runtime error: ${event.data.message}`);
	}
});

document.addEventListener("visibilitychange", () => {
	if (!document.hidden && frame) {
		lastHeartbeat = Date.now();
		stalledAnnounced = false;
	}
});

setInterval(() => {
	if (
		frame && !document.hidden && !stalledAnnounced &&
		Date.now() - lastHeartbeat > 4000
	) {
		stalledAnnounced = true;
		setStatus("Preview is not responding · use Stop or Reload");
	}
}, 1000);

function showDiagnostics(result) {
	diagnostics.replaceChildren();
	const heading = document.createElement("h2");
	heading.id = "diagnostics-heading";
	heading.textContent = "Compiler diagnostics";
	diagnostics.append(heading);

	for (const item of result.diagnostics ?? []) {
		const button = document.createElement("button");
		button.type = "button";
		button.textContent = `${item.line}:${item.column} · ${item.message}`;
		button.onclick = () => {
			const lines = source.value.split("\n");
			const offset = lines.slice(0, item.line - 1).reduce(
				(n, line) => n + line.length + 1,
				0,
			) +
				Array.from(lines[item.line - 1] ?? "").slice(0, item.column - 1)
					.join("").length;
			source.focus();
			source.setSelectionRange(offset, offset);
		};
		diagnostics.append(button);
	}

	const text = document.createElement("pre");
	text.textContent = (result.stderr ?? "").replace(/\u001b\[[0-9;]*m/g, "");
	diagnostics.append(text);
	diagnostics.hidden = false;
	diagnostics.scrollIntoView({
		block: "nearest",
		behavior: reducedMotion.matches ? "auto" : "smooth",
	});
}

async function queueStatus(service, controller) {
	try {
		const response = await fetch(`${service}/status`, {
			signal: controller.signal,
			credentials: "omit",
		});

		if (!response.ok) return "queue status unavailable";

		const queue = await response.json();
		return `${queue.running} running · ${queue.queued} queued`;
	} catch {
		return "queue status unavailable";
	}
}

async function compile() {
	if (run.disabled) return;
	run.disabled = true;
	clearDiagnostics();
	const began = performance.now();
	const controller = new AbortController();
	active = controller;
	syncControls();

	const service = document.querySelector("#playground").dataset.service.replace(
		/\/$/,
		"",
	);
	let queueState = "waiting for a worker";
	// Announce start once in the polite live region; keep rapid elapsed updates
	// in the aria-hidden span so screen readers are never flooded.
	setStatus("Compiling your code…", `· ${queueState} · 0.0s`);
	const elapsed = setInterval(() => {
		if (elapsedEl) {
			elapsedEl.textContent = `· ${queueState} · ${
				((performance.now() - began) / 1000).toFixed(1)
			}s`;
		}
	}, 100);
	const queuePoll = setInterval(async () => {
		queueState = await queueStatus(service, controller);
	}, 1000);
	const timeout = setTimeout(() => controller.abort(), 45000);
	try {
		const response = await fetch(`${service}/compile`, {
			method: "POST",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify({ source: source.value }),
			signal: controller.signal,
			credentials: "omit",
		});
		if (response.status === 503 || response.status === 429) {
			setStatus(
				`Service busy · retry in ${
					response.headers.get("Retry-After") ?? 5
				} seconds`,
			);
			return;
		}
		if (response.status === 413) {
			setStatus("Source is too large for this service");
			return;
		}

		const result = await response.json();
		if (!response.ok) {
			setStatus(result.error ?? "Compile service rejected the request");
			return;
		}

		if (result.wasm) {
			lastCompileSeconds = ((performance.now() - began) / 1000).toFixed(1);
			bundle = result;
			mount();
		} else {
			setStatus("Compiler found a problem");
			showDiagnostics(result);
		}
	} catch (error) {
		setStatus(
			error.name === "AbortError"
				? "Compilation stopped or timed out"
				: "Compile service unavailable · your code is still here. Try Run again.",
		);
	} finally {
		clearInterval(elapsed);
		clearInterval(queuePoll);
		clearTimeout(timeout);
		controller.abort();
		run.disabled = false;
		if (active === controller) active = undefined;
		syncControls();
	}
}

run.onclick = compile;
reloadBtn.onclick = mount;
stopBtn.onclick = stop;

starterSelect.onchange = (event) => {
	const next = event.target.value;
	if (!(next in examples)) return;
	const isPristine = Object.values(examples).includes(source.value);
	if (
		!isPristine &&
		!confirm("Replace your current edits with the selected starter?")
	) {
		starterSelect.value = lastStarter;
		return;
	}
	source.value = examples[next];
	lastStarter = next;
	clearDiagnostics();
	setStatus(`Loaded ${next} starter · press Run to compile`);
};

shareBtn.onclick = async () => {
	const encoded = encodeURIComponent(source.value);
	if (encoded.length > 199999) {
		setStatus("Source is too long to fit in a share link");
		return;
	}
	location.hash = encoded;
	clearTimeout(shareTimer);
	try {
		if (navigator.clipboard) {
			await navigator.clipboard.writeText(location.href);
			shareBtn.textContent = "Copied link";
			shareBtn.setAttribute("data-copied", "");
			setStatus("Share link copied to your clipboard");
			shareTimer = setTimeout(() => {
				shareBtn.textContent = "Share link";
				shareBtn.removeAttribute("data-copied");
			}, 2000);
			return;
		}
	} catch {
		// Fall through to address-bar instructions when clipboard is unavailable.
	}
	setStatus("Share this page’s URL · the fragment contains your code");
};

if (location.hash.length > 1 && location.hash.length <= 200000) {
	try {
		const decoded = decodeURIComponent(location.hash.slice(1));
		source.value = decoded;
		const matched = Object.entries(examples).find(([, code]) =>
			code === decoded
		);
		if (matched) {
			starterSelect.value = matched[0];
			lastStarter = matched[0];
		} else {
			examples.Custom = decoded;
			const custom = document.createElement("option");
			custom.value = "Custom";
			custom.textContent = "Shared snippet";
			starterSelect.append(custom);
			starterSelect.value = "Custom";
			lastStarter = "Custom";
		}
	} catch {
		setStatus("This share link could not be read");
	}
}

syncControls();

addEventListener("keydown", (event) => {
	if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
		event.preventDefault();
		compile();
	}
});

let releaseTab = false;
source.addEventListener("blur", () => {
	releaseTab = false;
});
source.addEventListener("keydown", (event) => {
	if (event.key === "Escape") {
		releaseTab = true;
		announceEditor("Tab released. Press Tab to leave the editor.");
		return;
	}

	if (event.key !== "Tab") {
		releaseTab = false;
		return;
	}

	if (releaseTab) {
		releaseTab = false;
		return;
	}

	event.preventDefault();
	const start = source.selectionStart;
	const end = source.selectionEnd;
	if (start === end && !event.shiftKey) {
		source.setRangeText("    ", start, end, "end");
		return;
	}

	const first = source.value.lastIndexOf("\n", start - 1) + 1;
	const last = source.value.indexOf("\n", end > start ? end - 1 : end);
	const boundary = last < 0 ? source.value.length : last;
	const lines = source.value.slice(first, boundary).split("\n");
	const indented = lines.map((line) =>
		event.shiftKey ? line.replace(/^( {1,4}|\t)/, "") : `    ${line}`
	).join("\n");
	source.setRangeText(indented, first, boundary, "select");
});
