// Apply the saved theme and lettering before first paint without requiring
// inline scripts.
{
	const root = document.documentElement;

	try {
		const theme = localStorage.getItem("lk-theme");

		if (theme === "light" || theme === "dark") {
			root.dataset.theme = theme;
		}
		if (localStorage.getItem("lk-lettering") === "plain") {
			root.dataset.lettering = "plain";
		}
		// Long lines in code blocks wrap instead of scrolling (site.js).
		if (localStorage.getItem("lk-code-wrap") === "on") {
			root.dataset.codeWrap = "on";
		}
	} catch {
		// Storage can be unavailable; the system colour scheme remains usable.
	}

	const rootFs = parseFloat(getComputedStyle(root).fontSize) || 16;
	if (rootFs > 17) {
		const vwRem = innerWidth / rootFs;
		const vhRem = innerHeight / rootFs;
		if (vwRem <= 54) root.dataset.zoomLayout = "drawer";
		else if (vwRem <= 80) root.dataset.zoomLayout = "no-toc";
		if (vhRem <= 34) root.setAttribute("data-zoom-short", "");
		if (vwRem < 56) root.setAttribute("data-play-stacked", "");
	}
}
