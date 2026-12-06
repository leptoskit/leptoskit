// Apply the saved theme before first paint without requiring inline scripts.
{
	const root = document.documentElement;

	try {
		const theme = localStorage.getItem("lk-theme");

		if (theme === "light" || theme === "dark") {
			root.dataset.theme = theme;
		}
	} catch {
		// Storage can be unavailable; the system colour scheme remains usable.
	}
}
