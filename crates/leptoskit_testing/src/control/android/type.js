// Types into the focused input of a web page, for browsers that keep the page
// from the accessibility tree. Answers whether an input took the text, and null
// for a tab that doesn't have the keyboard: with two windows side by side, both
// show a page.
((given, replace) => {
	if (document.visibilityState !== "visible" || !document.hasFocus()) {
		return null;
	}

	let input = document.activeElement;
	for (let inner = input; inner; input = inner || input) {
		const within = inner.shadowRoot ||
			(inner.tagName === "IFRAME" && inner.contentDocument);
		inner = within && within.activeElement;
	}
	const takesText = input.isContentEditable ||
		(/^(INPUT|TEXTAREA)$/.test(input.tagName) && !input.readOnly);
	if (!takesText) return false;

	const page = input.ownerDocument;
	let text = given;
	if (input.isContentEditable) {
		page.getSelection().selectAllChildren(input);
		if (!replace) page.getSelection().collapseToEnd();
	} else if (replace) {
		input.select();
	} else {
		try {
			input.setSelectionRange(input.value.length, input.value.length);
		} catch {
			// An address or a number doesn't tell where its cursor is.
			input.select();
			text = input.value + given;
		}
	}

	if (
		!page.execCommand(text ? "insertText" : "delete", false, text) &&
		input.value !== text
	) {
		// A date or a time isn't typed, but it can be set.
		const { set } = Object.getOwnPropertyDescriptor(
			Object.getPrototypeOf(input),
			"value",
		);
		set.call(input, text);
		input.dispatchEvent(new Event("input", { bubbles: true }));
		input.dispatchEvent(new Event("change", { bubbles: true }));
	}
	return true;
});
