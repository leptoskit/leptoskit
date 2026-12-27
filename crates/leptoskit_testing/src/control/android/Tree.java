package dev.leptoskit;

import android.graphics.Rect;
import android.os.Build;
import android.view.accessibility.AccessibilityNodeInfo;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * What is on the screen, written the way `uiautomator dump` writes it and with
 * more said. A web page also says where it can be asked: for what Chromium calls
 * unknown here, or for everything when it is hidden.
 */
final class Tree {
	// Trees of web pages can be endless.
	static final int MAX_DEPTH = 120;

	private static final int FIRST_PRINTABLE = 0x20;

	// What Chromium keeps to itself while no screen reader is on.
	private static final String UNKNOWN = "unknown";
	private static final Set<String> TICKED =
		new HashSet<>(
			Arrays.asList(
				"android.widget.CheckBox",
				"android.widget.RadioButton",
				"android.widget.Switch",
				"android.widget.ToggleButton"));

	private final StringBuilder xml = new StringBuilder();
	private final List<AccessibilityNodeInfo> layers = new ArrayList<>();
	private final Rect screen;
	private AccessibilityNodeInfo hidden;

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
	}

	/** Says which web page keeps its elements to itself. */
	void hides(AccessibilityNodeInfo page) {
		hidden = page;
	}

	/** The whole tree. */
	String written() {
		xml.append('>');

		for (int layer = 0; layer < layers.size(); layer += 1) {
			node(layers.get(layer), layer, 0);
		}

		return xml.append("</hierarchy>").toString();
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
		page(node);
		xml.append('>');

		for (Map.Entry<Integer, AccessibilityNodeInfo> inner : shown(node, depth).entrySet()) {
			node(inner.getValue(), inner.getKey(), depth + 1);
		}

		xml.append("</node>");
	}

	private void tick(AccessibilityNodeInfo node) {
		boolean unknown = isOnPage(node) && !node.isCheckable() && TICKED.contains(type(node));
		attribute("checkable", unknown || node.isCheckable());
		attribute("checked", unknown ? UNKNOWN : String.valueOf(node.isChecked()));
	}

	private void page(AccessibilityNodeInfo node) {
		boolean hides = node.equals(hidden);

		if (hides || type(node).equals("android.webkit.WebView")) {
			attribute("hidden-page", hides ? "true" : HiddenPage.isDoubtful(node) ? "doubtful" : "false");
			attribute("devtools", Sockets.of(String.valueOf(node.getPackageName())));
		}
	}

	private static String type(AccessibilityNodeInfo node) {
		return String.valueOf(node.getClassName());
	}

	/** Whether Chromium tells of this element. */
	private static boolean isOnPage(AccessibilityNodeInfo node) {
		return node.getExtras().containsKey("AccessibilityNodeInfo.chromeRole");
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
		boolean said = range != null && range.getMax() > range.getMin();

		if (said) {
			attribute(
				"range", range.getMin() + "," + range.getMax() + "," + range.getCurrent());
		} else if (isOnPage(node) && type(node).equals("android.widget.SeekBar")) {
			attribute("range", UNKNOWN);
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
