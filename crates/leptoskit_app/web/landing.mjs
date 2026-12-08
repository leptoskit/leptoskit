// The page's motion is CSS that leptoskit's renderer writes; this module
// only defers the live example, without waiting for the Wasm client, and
// runs the header's theme button. Without JavaScript the static example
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
