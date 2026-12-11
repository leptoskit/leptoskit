// Puts the sidebar where the reader left it, with the current chapter in
// view, before the page first paints. It loads right after the sidebar, as a
// file (the pages allow no inline scripts), so the list never shows its top
// for a frame and then jumps once the deferred site.js runs.
{
	const sidebar = document.getElementById("lk-sidebar");
	const key = "lk-sidebar-scroll";

	if (sidebar) {
		// Upgrade SSR part headings into interactive disclosure buttons before
		// first paint so No-JS readers never encounter dead `<button>` Tab stops
		// while JS readers get zero FOUC or layout shift.
		for (
			const part of sidebar.querySelectorAll("p.lk-nav-part[data-lk-part]")
		) {
			const button = document.createElement("button");
			button.type = "button";
			button.id = part.id;
			button.className = part.className;
			if (part.hasAttribute("data-open")) button.setAttribute("data-open", "");
			button.setAttribute(
				"aria-controls",
				part.getAttribute("data-lk-part") || "",
			);
			button.textContent = part.textContent;
			button.insertAdjacentHTML(
				"beforeend",
				'<svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true"><path d="M5.5 3.5 10.5 8l-5 4.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>',
			);
			part.replaceWith(button);
		}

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
