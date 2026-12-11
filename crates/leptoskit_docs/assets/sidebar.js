// Puts the sidebar where the reader left it, with the current chapter in
// view, before the page first paints. It loads right after the sidebar, as a
// file (the pages allow no inline scripts), so the list never shows its top
// for a frame and then jumps once the deferred site.js runs.
{
	const sidebar = document.getElementById("lk-sidebar");
	const key = "lk-sidebar-scroll";

	if (sidebar) {
		try {
			const kept = Number(sessionStorage.getItem(key));
			if (kept > 0) sidebar.scrollTop = kept;
		} catch {
			// Storage can be unavailable; the current chapter still shows.
		}

		// The same test site.js makes: an entry already in view stays put;
		// one out of view comes to the middle.
		const current = sidebar.querySelector('[aria-current="page"]');
		if (current) {
			const box = sidebar.getBoundingClientRect();
			const at = current.getBoundingClientRect();
			if (at.top < box.top || at.bottom > box.bottom - 96) {
				sidebar.scrollTop += at.top - box.top - (box.height - at.height) / 2;
			}
		}

		addEventListener("pagehide", () => {
			try {
				sessionStorage.setItem(key, String(Math.round(sidebar.scrollTop)));
			} catch {
				// Nothing to keep it in; the next page centres its chapter.
			}
		});
	}
}
