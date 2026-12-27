package dev.leptoskit;

import android.graphics.Rect;
import android.os.Build;
import android.view.accessibility.AccessibilityNodeInfo;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** What is on the screen, written the way `uiautomator dump` writes it and with more said. */
final class Tree {
	// Trees of web pages can be endless.
	static final int MAX_DEPTH = 120;

	private static final int FIRST_PRINTABLE = 0x20;

	private final StringBuilder xml = new StringBuilder();
	private final List<AccessibilityNodeInfo> layers = new ArrayList<>();
	private final Map<AccessibilityNodeInfo, String> told = new HashMap<>();
	private AccessibilityNodeInfo hidden;
	private Page page;
	private Rect pagePlace;
	private final Rect screen;

	Tree(Rect screen, int rotation) {
		this.screen = screen;
		xml.append("<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy");
		attribute("rotation", String.valueOf(rotation));
		attribute("width", String.valueOf(screen.width()));
		attribute("height", String.valueOf(screen.height()));
	}

	/** Says where the keyboard is. */
	void keyboard(Rect place) {
		attribute("keyboard", place.toShortString());
	}

	/** Adds a window, given its outermost element. */
	void add(AccessibilityNodeInfo root) {
		layers.add(root);
		askPages(root, root, 0);
	}

	/** Says what is on a web page whose own element holds nothing. */
	void fill(AccessibilityNodeInfo hidden, Page page, Rect place) {
		this.hidden = hidden;
		this.page = page;
		this.pagePlace = place;
	}

	/** The whole tree. */
	String written() {
		xml.append('>');

		for (int layer = 0; layer < layers.size(); layer += 1) {
			node(layers.get(layer), layer, 0);
		}

		return xml.append("</hierarchy>").toString();
	}

	/** Looks for web pages, and asks them what their trees leave out. */
	private void askPages(AccessibilityNodeInfo root, AccessibilityNodeInfo node, int depth) {
		if ("android.webkit.WebView".equals(String.valueOf(node.getClassName()))) {
			List<AccessibilityNodeInfo> controls = new ArrayList<>();
			collect(node, depth, controls);

			if (!controls.isEmpty()) {
				ask(Page.read(Browser.of(node, root)), node, controls);
			}

			return;
		}

		for (AccessibilityNodeInfo inner : shown(node, depth).values()) {
			askPages(root, inner, depth + 1);
		}
	}

	private void ask(
		Page page, AccessibilityNodeInfo node, List<AccessibilityNodeInfo> controls) {
		Rect corner = new Rect();
		node.getBoundsInScreen(corner);

		for (AccessibilityNodeInfo control : controls) {
			String attribute = Page.hidesTick(control) ? "checked" : "range";
			String says = page == null ? "" : page.about(control, corner, attribute);

			if (!says.isEmpty()) {
				told.put(control, says);
			}
		}
	}

	private static void collect(
		AccessibilityNodeInfo node, int depth, List<AccessibilityNodeInfo> controls) {
		if (Page.hidesTick(node) || Page.hidesRange(node)) {
			controls.add(node);
		}

		for (AccessibilityNodeInfo inner : shown(node, depth).values()) {
			collect(inner, depth + 1, controls);
		}
	}

	/** The elements in this one that can be seen, each with its number. */
	private static Map<Integer, AccessibilityNodeInfo> shown(
		AccessibilityNodeInfo node, int depth) {
		Map<Integer, AccessibilityNodeInfo> shown = new LinkedHashMap<>();
		int children = depth < MAX_DEPTH ? node.getChildCount() : 0;

		for (int child = 0; child < children; child += 1) {
			AccessibilityNodeInfo inner = node.getChild(child);

			if (inner != null && inner.isVisibleToUser()) {
				shown.put(child, inner);
			}
		}

		return shown;
	}

	private void node(AccessibilityNodeInfo node, int index, int depth) {
		if (node.equals(hidden)) {
			page(index);

			return;
		}

		Rect bounds = new Rect();
		node.getBoundsInScreen(bounds);

		if (!bounds.intersect(screen)) {
			bounds.setEmpty();
		}

		xml.append("<node");
		attribute("index", String.valueOf(index));
		attribute("text", node.getText());
		attribute("resource-id", node.getViewIdResourceName());
		attribute("class", node.getClassName());
		attribute("package", node.getPackageName());
		attribute("content-desc", node.getContentDescription());

		tick(node);
		attribute("clickable", node.isClickable());
		attribute("enabled", node.isEnabled());
		attribute("focusable", node.isFocusable());
		attribute("focused", node.isFocused());
		attribute("scrollable", node.isScrollable());
		attribute("long-clickable", node.isLongClickable());

		attribute("password", node.isPassword());
		attribute("selected", node.isSelected());
		attribute("bounds", bounds.toShortString());
		newer(node);
		range(node);
		xml.append('>');

		for (Map.Entry<Integer, AccessibilityNodeInfo> inner : shown(node, depth).entrySet()) {
			node(inner.getValue(), inner.getKey(), depth + 1);
		}

		xml.append("</node>");
	}

	private void page(int index) {
		String owner = String.valueOf(hidden.getPackageName());
		xml.append("<node");
		attribute("index", String.valueOf(index));
		attribute("text", page.title);
		attribute("class", "android.webkit.WebView");
		attribute("package", owner);
		attribute("focusable", hidden.isFocusable());
		attribute("focused", hidden.isFocused());
		attribute("scrollable", page.scrollable);
		attribute("bounds", pagePlace.toShortString());
		xml.append('>');
		int open = 0;

		for (Page.Element element : page.elements) {
			for (; open > element.depth; open -= 1) {
				xml.append("</node>");
			}

			element(element, owner);
			open += 1;
		}

		for (; open >= 0; open -= 1) {
			xml.append("</node>");
		}
	}

	private void element(Page.Element element, String owner) {
		Rect bounds = new Rect(element.place);
		bounds.offset(pagePlace.left, pagePlace.top);
		xml.append("<node");
		attribute("package", owner);
		attribute("bounds", bounds.toShortString());
		Iterator<String> names = element.attributes.keys();

		while (names.hasNext()) {
			String name = names.next();
			attribute(name, element.attributes.optString(name));
		}

		xml.append('>');
	}

	private void tick(AccessibilityNodeInfo node) {
		if (Page.hidesTick(node)) {
			String state = told.get(node);
			attribute("checkable", true);
			attribute("checked", state == null ? "unknown" : state);
		} else {
			attribute("checkable", node.isCheckable());
			attribute("checked", node.isChecked());
		}
	}

	/** What only newer versions of Android tell. */
	private void newer(AccessibilityNodeInfo node) {
		if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && node.getHintText() != null) {
			attribute("hint", node.getHintText());
			attribute("showing-hint", node.isShowingHintText());
		}

		if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P && node.isHeading()) {
			attribute("heading", true);
		}

		if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && node.getStateDescription() != null) {
			attribute("state", node.getStateDescription());
		}
	}

	private void range(AccessibilityNodeInfo node) {
		AccessibilityNodeInfo.RangeInfo range = node.getRangeInfo();
		String state = Page.hidesRange(node) ? told.get(node) : null;

		if (state == null && range != null) {
			state = range.getMin() + "," + range.getMax() + "," + range.getCurrent();
		}

		if (state != null) {
			attribute("range", state);
		}
	}

	private void attribute(String name, boolean value) {
		attribute(name, String.valueOf(value));
	}

	private void attribute(String name, CharSequence value) {
		xml.append(' ').append(name).append("=\"");
		String text = value == null ? "" : value.toString();
		int at = 0;

		while (at < text.length()) {
			int letter = text.codePointAt(at);
			letter(letter);
			at += Character.charCount(letter);
		}

		xml.append('"');
	}

	private void letter(int letter) {
		switch (letter) {
			case '&':
				xml.append("&amp;");
				break;
			case '<':
				xml.append("&lt;");
				break;
			case '>':
				xml.append("&gt;");
				break;
			case '"':
				xml.append("&quot;");
				break;
			case '\n':
				xml.append("&#10;");
				break;
			default:
				xml.appendCodePoint(isAllowed(letter) ? letter : ' ');
		}
	}

	/** Whether XML can hold this character at all. */
	private static boolean isAllowed(int letter) {
		boolean half = letter >= Character.MIN_SURROGATE && letter <= Character.MAX_SURROGATE;

		return letter >= FIRST_PRINTABLE && !half && letter != 0xFFFE && letter != 0xFFFF;
	}
}
