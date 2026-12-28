// Tells what a web page shows, for browsers that keep it from the
// accessibility tree: since version 158, Chrome on Android does unless an
// accessibility service is on. `pages.rs` runs this over the socket that
// `chrome://inspect` uses, and writes the answer as elements of the screen.
//
// The answer has the page's title, the size of the part that shows, and its
// elements in order. Each has its depth, its place in pixels from the corner of
// the page, and the attributes that `uiautomator dump` would give it. A tab
// that isn't shown answers null.
(() => {
	const DEEPEST = 100;
	const MOST = 4000;
	const LONGEST = 2000;

	const TAGS = {
		A: "link",
		BUTTON: "button",
		SUMMARY: "button",
		TEXTAREA: "textbox",
		SELECT: "combobox",
		OPTION: "option",
		H1: "heading",
		H2: "heading",
		H3: "heading",
		H4: "heading",
		H5: "heading",
		H6: "heading",
		IMG: "img",
		SVG: "img",
		CANVAS: "img",
		UL: "list",
		OL: "list",
		DIALOG: "dialog",
		PROGRESS: "progressbar",
		METER: "progressbar",
		IFRAME: "frame",
		VIDEO: "video",
		AUDIO: "video",
	};
	const INPUTS = {
		button: "button",
		submit: "button",
		reset: "button",
		image: "button",
		file: "button",
		color: "button",
		checkbox: "checkbox",
		radio: "radio",
		range: "slider",
	};

	// The class that Android gives a control of this kind. The last ones aren't
	// Android's: it has no word for them.
	const CLASSES = {
		button: "android.widget.Button",
		checkbox: "android.widget.CheckBox",
		menuitemcheckbox: "android.widget.CheckBox",
		radio: "android.widget.RadioButton",
		menuitemradio: "android.widget.RadioButton",
		switch: "android.widget.Switch",
		textbox: "android.widget.EditText",
		searchbox: "android.widget.EditText",
		spinbutton: "android.widget.EditText",
		slider: "android.widget.SeekBar",
		progressbar: "android.widget.ProgressBar",
		meter: "android.widget.ProgressBar",
		combobox: "android.widget.Spinner",
		listbox: "android.widget.ListView",
		list: "android.widget.ListView",
		img: "android.widget.Image",
		video: "android.view.View",
		frame: "android.view.View",
		link: "Link",
		tab: "Tab",
		menuitem: "MenuItem",
		option: "Option",
		treeitem: "Option",
		dialog: "Dialog",
		alertdialog: "Dialog",
	};
	const TEXT = "android.widget.TextView";
	const PRESSED = new Set([
		"button",
		"checkbox",
		"combobox",
		"link",
		"menuitem",
		"menuitemcheckbox",
		"menuitemradio",
		"option",
		"radio",
		"slider",
		"switch",
		"tab",
		"textbox",
		"searchbox",
		"spinbutton",
		"treeitem",
	]);
	// What these hold is their name.
	const NAMED_BY_CONTENT = new Set([
		"button",
		"heading",
		"link",
		"menuitem",
		"menuitemcheckbox",
		"menuitemradio",
		"option",
		"switch",
		"checkbox",
		"radio",
		"tab",
		"treeitem",
	]);
	const CONTROLS =
		"a[href], button, input, select, textarea, summary, [tabindex], [role=button], [role=link]";
	const TYPED = new Set(["textbox", "searchbox", "spinbutton"]);
	const TICKED = new Set([
		"checkbox",
		"menuitemcheckbox",
		"menuitemradio",
		"radio",
		"switch",
	]);

	const view = window.visualViewport;
	const scale = window.devicePixelRatio * view.scale;
	const elements = [];

	const isElement = (node) => node.nodeType === Node.ELEMENT_NODE;
	const isText = (node) => node.nodeType === Node.TEXT_NODE;
	const tidy = (text) =>
		(text || "").replace(/\s+/g, " ").trim().slice(0, LONGEST);
	const styleOf = (element) =>
		element.ownerDocument.defaultView.getComputedStyle(element);

	function kind(element) {
		const said = (element.getAttribute("role") || "").trim().split(/\s+/)[0];
		if (said === "presentation" || said === "none") return "";
		if (said) return said;
		const tag = element.tagName.toUpperCase();
		if (tag === "INPUT") return INPUTS[element.type] || "textbox";
		if (tag === "A" && !element.href) return "";
		return TAGS[tag] ||
			(element.isContentEditable && isEditingHost(element) ? "textbox" : "");
	}

	function isEditingHost(element) {
		return !element.parentElement || !element.parentElement.isContentEditable;
	}

	/** Whether the page keeps an element from everybody, or only from screen readers. */
	function isHidden(element) {
		return element.getAttribute("aria-hidden") === "true" ||
			element.inert ||
			["SCRIPT", "STYLE", "TEMPLATE", "NOSCRIPT", "HEAD"].includes(
				element.tagName,
			) ||
			!hasBox(element);
	}

	/** Whether an element takes part in the layout: not when a closed `<details>` holds it. */
	function hasBox(element) {
		const { display } = styleOf(element);
		return display === "contents" ||
			(display !== "none" &&
				(!element.checkVisibility || element.checkVisibility()));
	}

	/** What an element holds: its shadow, or in a slot what was put there. */
	function inside(element) {
		if (element.shadowRoot) return [...element.shadowRoot.childNodes];
		if (element.tagName === "SLOT") {
			const given = element.assignedNodes({ flatten: true });
			if (given.length) return given;
		}
		return [...element.childNodes];
	}

	/** The words in an element, as they would be read aloud. */
	function words(node) {
		if (isText(node)) return node.data;
		if (!isElement(node) || isHidden(node)) return "";
		const label = explicitName(node) ||
			(kind(node) === "img" && imageName(node));
		if (label) return label;
		if (/^(INPUT|SELECT|TEXTAREA)$/.test(node.tagName)) return "";
		const all = inside(node).map(words).join("");
		return node.tagName === "BR" || !styleOf(node).display.startsWith("inline")
			? ` ${all} `
			: all;
	}

	function explicitName(element) {
		const labels = (element.getAttribute("aria-labelledby") || "").split(/\s+/)
			.filter(Boolean)
			.map((id) => element.getRootNode().getElementById(id))
			.filter(Boolean);
		return tidy(labels.map((label) => label.textContent).join(" ")) ||
			tidy(element.getAttribute("aria-label"));
	}

	function imageName(element) {
		const title = element.querySelector(":scope > title");
		return tidy(element.getAttribute("alt") || (title && title.textContent));
	}

	function name(element, role) {
		const label = tidy([...(element.labels || [])].map(words).join(" "));
		const button = element.tagName === "INPUT" && role === "button" &&
			(element.type === "file"
				? "Choose file"
				: element.value || element.alt || element.type);
		return explicitName(element) ||
			label ||
			button ||
			(role === "img" && imageName(element)) ||
			(NAMED_BY_CONTENT.has(role) &&
				tidy(inside(element).map(words).join(""))) ||
			tidy(element.title) ||
			(TYPED.has(role) &&
				tidy(
					element.placeholder || element.getAttribute("aria-placeholder"),
				)) ||
			"";
	}

	const crop = (box, clip) => [
		Math.max(box[0], clip[0]),
		Math.max(box[1], clip[1]),
		Math.min(box[2], clip[2]),
		Math.min(box[3], clip[3]),
	];
	const isEmpty = (box) => box[2] - box[0] < 1 || box[3] - box[1] < 1;
	const area = (box) => box.width * box.height;

	/** Where to press an element. One that wraps is pressed on its longest line. */
	function place(element, frame) {
		const boxes = [...element.getClientRects()];
		let box = boxes.length > 1
			? boxes.reduce((best, next) => area(next) > area(best) ? next : best)
			: element.getBoundingClientRect();
		const label = (element.labels || [])[0];
		// A box that is drawn by its label is itself left tiny or transparent.
		if (label && (area(box) < 16 || styleOf(element).opacity === "0")) {
			box = label.getBoundingClientRect();
		}
		return moved(box, frame);
	}

	const moved = (box, frame) => [
		box.left + frame.left,
		box.top + frame.top,
		box.right + frame.left,
		box.bottom + frame.top,
	];

	function add(depth, box, attributes) {
		const pixels = [
			(box[0] - view.offsetLeft) * scale,
			(box[1] - view.offsetTop) * scale,
			(box[2] - view.offsetLeft) * scale,
			(box[3] - view.offsetTop) * scale,
		];
		if (elements.length < MOST) {
			elements.push([depth, pixels.map(Math.round), attributes]);
		}
	}

	function activeIn(document) {
		let active = document.activeElement;
		while (active && active.shadowRoot && active.shadowRoot.activeElement) {
			active = active.shadowRoot.activeElement;
		}
		return active;
	}

	function scrolls(element, style) {
		const room = /auto|scroll/;
		return (room.test(style.overflowY) &&
			element.scrollHeight > element.clientHeight + 1) ||
			(room.test(style.overflowX) &&
				element.scrollWidth > element.clientWidth + 1);
	}

	/** Whether only this element shows a hand under the pointer, not all around it. */
	function looksPressable(element, style) {
		const outer = element.parentElement;
		return element.hasAttribute("onclick") ||
			(style.cursor === "pointer" &&
				(!outer || styleOf(outer).cursor !== "pointer"));
	}

	function checked(element, role) {
		if (element.type === "checkbox" || element.type === "radio") {
			return element.indeterminate ? "mixed" : String(element.checked);
		}
		const said = element.getAttribute("aria-checked");
		return TICKED.has(role)
			? said || "false"
			: element.getAttribute("aria-pressed");
	}

	function range(element, role) {
		const said = (what) => element.getAttribute(`aria-value${what}`);
		if (element.type === "range") {
			return [element.min || 0, element.max || 100, element.value].join();
		}
		if (/^(PROGRESS|METER)$/.test(element.tagName)) {
			return element.position === -1
				? ""
				: [element.min || 0, element.max, element.value].join();
		}
		return /^(slider|progressbar|meter)$/.test(role) && said("now")
			? [said("min") || 0, said("max") || 100, said("now")].join()
			: "";
	}

	function state(element, role) {
		if (element.tagName === "SELECT") {
			return tidy(
				[...element.selectedOptions].map((option) => option.label).join(", "),
			);
		}
		const open = element.tagName === "SUMMARY"
			? String(element.parentElement.open)
			: element.getAttribute("aria-expanded");
		const said = tidy(element.getAttribute("aria-valuetext")) ||
			(role === "combobox" && tidy(element.value || element.textContent));
		return said || { true: "Expanded", false: "Collapsed" }[open] || "";
	}

	function typed(element) {
		const text = element.isContentEditable
			? element.innerText
			: element.value || "";
		return element.type === "password"
			? "•".repeat(text.length)
			: text.slice(0, LONGEST);
	}

	/** Whether a form wasn't sent because of this input. A bubble says why, which nobody can read. */
	function isRefused(element) {
		try {
			return element.matches(":focus:user-invalid");
		} catch {
			// Only version 119 and later tell.
			return false;
		}
	}

	/** An element's attributes, or null when it only holds others. */
	function describe(element, role, style) {
		const own = role || explicitName(element) || element.id;
		const focusable = element.tabIndex >= 0;
		const scrollable = scrolls(element, style);
		const clickable = PRESSED.has(role) || looksPressable(element, style);
		if (!own && !focusable && !scrollable && !clickable) return null;

		const field = TYPED.has(role);
		const tick = checked(element, role);
		const label = name(element, role);
		return {
			class: tick !== null && role === "button"
				? "android.widget.ToggleButton"
				: CLASSES[role] || "android.view.View",
			text: field ? typed(element) : label,
			hint: field ? label : "",
			"resource-id": element.id,
			checkable: tick !== null,
			checked: tick || "",
			clickable,
			enabled: !element.matches(":disabled") &&
				element.getAttribute("aria-disabled") !== "true",
			focusable,
			focused: activeIn(element.ownerDocument) === element &&
				element !== element.ownerDocument.body,
			scrollable,
			password: element.type === "password",
			selected: element.getAttribute("aria-selected") === "true" ||
				element.selected === true,
			heading: role === "heading",
			range: range(element, role),
			state: state(element, role),
		};
	}

	/** Whether an element is only a stretch of text, with nothing to name or press. */
	function isPlain(node) {
		if (isText(node)) return true;
		if (!isElement(node) || isHidden(node)) return true;
		const style = styleOf(node);
		return /^(inline|contents)$/.test(style.display) &&
			!describe(node, kind(node), style) &&
			inside(node).every(isPlain);
	}

	/** Adds the text between the first and the last of these nodes. */
	function addText(run, depth, frame, clip) {
		const seen = run.filter((node) =>
			styleOf(isText(node) ? parentOf(node) : node).visibility === "visible"
		);
		const text = tidy(seen.map(words).join(""));
		if (!text) return;
		const range = seen[0].ownerDocument.createRange();
		range.setStartBefore(seen[0]);
		range.setEndAfter(seen[seen.length - 1]);
		const box = crop(moved(range.getBoundingClientRect(), frame), clip);
		if (!isEmpty(box) && !namesTick(parentOf(seen[0]))) {
			add(depth, box, { class: TEXT, text });
		}
	}

	const parentOf = (node) => node.parentElement || node.getRootNode().host;

	/** Whether this is the name of a box to tick, which says it already. */
	function namesTick(element) {
		const label = element.closest("label");
		return label && label.control &&
			/^(checkbox|radio)$/.test(label.control.type);
	}

	/** Where an element's content can be seen. */
	function clips(element, style, frame, outer) {
		const own =
			{ fixed: outer.fixed, absolute: outer.placed }[style.position] ||
			outer.flow;
		const cuts = !/^(visible|clip)?$/.test(style.overflowX) ||
			!/^(visible|clip)?$/.test(style.overflowY);
		const root = element === element.ownerDocument.documentElement ||
			element === element.ownerDocument.body;
		const flow = cuts && !root
			? crop(moved(element.getBoundingClientRect(), frame), own)
			: own;
		const placed = style.position === "static" && style.transform === "none"
			? outer.placed
			: flow;
		return { own, inner: { flow, placed, fixed: outer.fixed } };
	}

	function look(element, depth, frame, outer) {
		if (depth > DEEPEST || isHidden(element)) return;
		const style = styleOf(element);
		const { own, inner } = clips(element, style, frame, outer);
		const role = kind(element);
		const found = style.display === "contents"
			? null
			: describe(element, role, style);
		const box = crop(place(element, frame), own);
		const shown = found && style.visibility === "visible" && !isEmpty(box);
		const nodes = inside(element);
		const tell = (attributes) => {
			add(depth, box, attributes);
			if (isRefused(element)) {
				add(depth, box, { class: TEXT, text: element.validationMessage });
			}
		};

		if (element.tagName === "IFRAME") {
			lookIntoFrame(element, depth, box, frame, inner.flow);
			return;
		}
		if (element.tagName === "SELECT" || TYPED.has(role) || role === "img") {
			if (shown && (role !== "img" || found.text)) tell(found);
			return;
		}
		const whole = nodes.every(isPlain) ||
			(NAMED_BY_CONTENT.has(role) && !element.querySelector(CONTROLS));
		if (style.visibility === "visible" && !isEmpty(box) && whole) {
			const text = (found && found.text) || tidy(nodes.map(words).join(""));
			const isMore = found &&
				(role || found.clickable || found.focusable || found.scrollable);
			if (isMore) tell({ ...found, text });
			else if (text && !namesTick(element)) {
				add(depth, box, { ...found, text, class: TEXT });
			}
			return;
		}
		if (shown) add(depth, box, found);
		lookThrough(nodes, shown ? depth + 1 : depth, frame, inner);
	}

	/** Looks at what an element holds. Text between two elements belongs together. */
	function lookThrough(nodes, depth, frame, clip) {
		let run = [];
		const flush = () => {
			if (run.some((node) => words(node).trim())) {
				addText(run, depth, frame, clip.flow);
			}
			run = [];
		};
		for (const node of nodes) {
			if (isPlain(node)) {
				if (isText(node) || isElement(node)) run.push(node);
			} else {
				flush();
				look(node, depth, frame, clip);
			}
		}
		flush();
	}

	function lookIntoFrame(element, depth, box, frame, clip) {
		if (isEmpty(box)) return;
		const inner = element.contentDocument;
		const title = tidy(element.title) || (inner && tidy(inner.title));
		if (!inner || !inner.documentElement) {
			const from = tidy(element.src).split("/")[2] || "another site";
			add(depth, box, {
				class: "android.view.View",
				text: `${title || "A frame"}, from ${from}`,
			});
			return;
		}
		const corner = element.getBoundingClientRect();
		const moved = {
			left: frame.left + corner.left + element.clientLeft,
			top: frame.top + corner.top + element.clientTop,
		};
		const seen = crop(box, clip);
		look(inner.documentElement, depth, moved, {
			flow: seen,
			placed: seen,
			fixed: seen,
		});
	}

	/** The dialog that keeps everything else from being used. */
	function modal() {
		try {
			return [...document.querySelectorAll("dialog:modal")].pop();
		} catch {
			// Before version 105 nothing tells them apart from other dialogs.
			return undefined;
		}
	}

	if (document.visibilityState !== "visible") return null;

	const screen = [
		view.offsetLeft,
		view.offsetTop,
		view.offsetLeft + view.width,
		view.offsetTop + view.height,
	];
	const page = document.scrollingElement || document.documentElement;
	look(modal() || document.documentElement, 0, { left: 0, top: 0 }, {
		flow: screen,
		placed: screen,
		fixed: screen,
	});

	return {
		title: tidy(document.title),
		ready: document.readyState === "complete",
		width: Math.round(view.width * scale),
		height: Math.round(view.height * scale),
		scrollable: page.scrollHeight > page.clientHeight + 1 ||
			page.scrollWidth > page.clientWidth + 1,
		elements,
	};
})();
