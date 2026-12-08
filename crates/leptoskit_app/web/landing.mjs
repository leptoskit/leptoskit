// The page's motion is CSS that leptoskit's renderer writes; this module
// only defers the live example, without waiting for the Wasm client, and
// runs the header's theme button, the install command's copy button and the
// phone's row of platforms. Without JavaScript the static example
// stays readable and the page follows the system's theme.

// Theme ---------------------------------------------------------------------
// The same button as the docs': it switches the theme, names the one it
// switches to, and saves the choice where both sites read it (theme.js
// applies it before the first paint).
const themeButton = document.getElementById("nav-theme");

if (themeButton) {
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
	system.addEventListener("change", label);
	themeButton.addEventListener("click", () => {
		root.dataset.theme = isDark() ? "light" : "dark";
		try {
			localStorage.setItem("lk-theme", root.dataset.theme);
		} catch {
			// Without storage the choice lasts until the page is left.
		}
		label();
	});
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
	copyButton.addEventListener("click", async () => {
		try {
			await navigator.clipboard.writeText(command.textContent.trim());
		} catch {
			return;
		}
		copyButton.textContent = "Copied";
		status.textContent = "Copied the install command";
		setTimeout(() => {
			copyButton.textContent = "Copy";
			status.textContent = "";
		}, 2000);
	});
}

// Platforms on a phone --------------------------------------------------------
// There the stage's scenes sit in a row that swipes (landing.css). The
// platform names under it jump along the row, and the one in view is marked.
const scenes = document.getElementById("scenes");
const row = matchMedia("(max-width: 700px)");

if (scenes) {
	const links = [...document.querySelectorAll('#ticker > a[href^="#on-"]')];
	const sceneOf = (link) =>
		document.getElementById(`scene-${link.getAttribute("href").slice(4)}`);
	const still = matchMedia("(prefers-reduced-motion: reduce)");

	for (const link of links) {
		link.addEventListener("click", (event) => {
			const scene = sceneOf(link);
			if (!row.matches || !scene) return;
			event.preventDefault();
			scenes.scrollTo({
				left: scene.offsetLeft - scenes.firstElementChild.offsetLeft,
				behavior: still.matches ? "auto" : "smooth",
			});
		});
	}

	const mark = (scene) => {
		for (const link of links) {
			if (sceneOf(link) === scene) link.setAttribute("aria-current", "true");
			else link.removeAttribute("aria-current");
		}
	};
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
	});
}

// Live example --------------------------------------------------------------
// It loads the real LeptosKit Wasm client well before the example scrolls
// into view (about two screens ahead) or when it receives focus, so the
// first paint never waits for it and the button is ready on arrival.
const demo = document.getElementById("live-demo");
let client;

function loadDemo() {
	client ??= import("/bootstrap.js");

	return client;
}

if (demo) {
	if ("IntersectionObserver" in window) {
		const loader = new IntersectionObserver((entries) => {
			if (entries.some((entry) => entry.isIntersecting)) {
				loader.disconnect();
				loadDemo().catch(() => {});
			}
		}, { rootMargin: "1600px 0px" });
		loader.observe(demo);
	} else {
		loadDemo().catch(() => {});
	}
	demo.addEventListener("focusin", () => loadDemo().catch(() => {}), {
		once: true,
	});
}
