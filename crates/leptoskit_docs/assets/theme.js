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
	} catch {
		// Storage can be unavailable; the system colour scheme remains usable.
	}
}
