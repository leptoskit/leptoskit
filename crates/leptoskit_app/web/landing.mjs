// The page's motion is CSS that leptoskit's renderer writes; this module
// only defers the live example, without waiting for the Wasm client.
// Without JavaScript the static example stays readable.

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
