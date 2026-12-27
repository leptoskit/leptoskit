package dev.leptoskit;

import android.graphics.Rect;
import android.os.SystemClock;
import android.view.accessibility.AccessibilityNodeInfo;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * What a web page says about itself. `page.js` asks it, for all that Chromium
 * leaves out of the accessibility tree while no screen reader is on: whether a
 * box is ticked, how far a slider goes, and in newer versions everything.
 */
final class Page {
	/** One element, with the attributes that `uiautomator dump` would give it. */
	static final class Element {
		final int depth;
		final Rect place;
		final JSONObject attributes;

		private Element(JSONArray told) throws JSONException {
			JSONArray sides = told.getJSONArray(1);
			depth = told.getInt(0);
			place = new Rect(sides.getInt(0), sides.getInt(1), sides.getInt(2), sides.getInt(3));
			attributes = told.getJSONObject(2);
		}
	}

	private static final Set<String> TICKED =
		new HashSet<>(
			Arrays.asList(
				"android.widget.CheckBox",
				"android.widget.RadioButton",
				"android.widget.Switch",
				"android.widget.ToggleButton"));

	// A page counts as still when it says the same thing twice, this far apart.
	private static final long STILL_MS = 300;
	private static final long PATIENCE_MS = 3000;

	/** The text of `page.js`. */
	static String reader = "null";

	final String title;
	final boolean scrollable;
	final int height;
	final List<Element> elements = new ArrayList<>();
	private final boolean ready;
	private final String told;

	private Page(JSONObject answer) throws JSONException {
		told = answer.toString();
		title = answer.getString("title");
		scrollable = answer.getBoolean("scrollable");
		height = answer.getInt("height");
		ready = answer.getBoolean("ready");
		JSONArray list = answer.getJSONArray("elements");

		for (int at = 0; at < list.length(); at += 1) {
			elements.add(new Element(list.getJSONArray(at)));
		}
	}

	/** Asks a page once. Null when it can't be asked. */
	static Page read(Browser browser) {
		Object answer = browser.ask(reader);

		try {
			return answer instanceof JSONObject ? new Page((JSONObject) answer) : null;
		} catch (JSONException unexpected) {
			return null;
		}
	}

	/** Asks a page until it has loaded and stands still, but not forever. */
	static Page readStill(Browser browser) throws InterruptedException {
		long end = SystemClock.uptimeMillis() + PATIENCE_MS;
		Page page = read(browser);

		while (page != null && SystemClock.uptimeMillis() < end) {
			Thread.sleep(STILL_MS);
			Page next = read(browser);

			if (next != null && next.ready && next.told.equals(page.told)) {
				return next;
			}

			page = next == null ? page : next;
		}

		return page;
	}

	/** What the page says about a control that Chromium says too little of, or an empty text. */
	String about(AccessibilityNodeInfo control, Rect corner, String attribute) {
		Rect place = new Rect();
		control.getBoundsInScreen(place);
		place.offset(-corner.left, -corner.top);
		String best = "";
		int least = Math.max(place.width(), place.height()) / 2;

		for (Element element : elements) {
			String says = element.attributes.optString(attribute);
			int off = distance(element.place, place);

			if (!says.isEmpty() && off < least) {
				least = off;
				best = says;
			}
		}

		return best;
	}

	/** How far apart the sides of two places are at most. */
	private static int distance(Rect one, Rect other) {
		int across =
			Math.max(Math.abs(one.left - other.left), Math.abs(one.right - other.right));
		int down = Math.max(Math.abs(one.top - other.top), Math.abs(one.bottom - other.bottom));

		return Math.max(across, down);
	}

	/** Whether this is a box, a radio button or a switch that Chromium says too little of. */
	static boolean hidesTick(AccessibilityNodeInfo node) {
		return TICKED.contains(String.valueOf(node.getClassName()))
			&& !node.isCheckable()
			&& isOnPage(node);
	}

	/** Whether this is a slider that Chromium says too little of. */
	static boolean hidesRange(AccessibilityNodeInfo node) {
		AccessibilityNodeInfo.RangeInfo range = node.getRangeInfo();

		return "android.widget.SeekBar".equals(String.valueOf(node.getClassName()))
			&& (range == null || range.getMax() <= range.getMin())
			&& isOnPage(node);
	}

	private static boolean isOnPage(AccessibilityNodeInfo node) {
		return node.getExtras().containsKey("AccessibilityNodeInfo.chromeRole");
	}
}
