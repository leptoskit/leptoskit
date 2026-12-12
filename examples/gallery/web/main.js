// Starts the gallery's Wasm client. The glue finds its module beside itself,
// and an external script keeps the page within a `script-src 'self'` policy.
import init from "./pkg/gallery.js";

// Match screen_in_query in the Wasm guest, including the first raw screen value.
const screen = location.search.replace(/^\?+/, "").split("&").find((pair) =>
	pair.startsWith("screen=")
);
if (
	[
		"screen=counter",
		"screen=chat",
		"screen=photos",
		"screen=profile",
		"screen=settings",
	].includes(screen)
) {
	document.body.classList.add("handset");
}

await init();
