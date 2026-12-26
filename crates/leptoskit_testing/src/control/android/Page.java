package dev.leptoskit;

import android.graphics.Rect;
import android.os.SystemClock;
import android.view.accessibility.AccessibilityNodeInfo;
import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Scanner;
import java.util.Set;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.json.JSONArray;
import org.json.JSONException;

/**
 * What Chromium leaves out of a web page's accessibility tree while no screen
 * reader is on: whether a box is ticked, and how far a slider goes. The page
 * itself is asked, over the socket that `chrome://inspect` uses.
 */
final class Page {
	private static final Set<String> TICKED =
		new HashSet<>(
			Arrays.asList(
				"android.widget.CheckBox",
				"android.widget.RadioButton",
				"android.widget.Switch",
				"android.widget.ToggleButton"));

	private static final long PATIENCE_MS = 2500;

	// Where Linux lists the open sockets, and how Chromium names the ones it
	// listens on: a browser's, or with a process number a web view's.
	private static final File SOCKETS = new File("/proc/net/unix");
	private static final Pattern SOCKET = Pattern.compile("@(\\S*devtools_remote(?:_(\\d+))?)$");

	// Takes the places of the elements, in pixels from the page's corner, and
	// returns what is there: "true", "false", "mixed", or "min,max,value". A tab
	// that isn't shown returns null.
	private static final String QUESTION =
		"(function (places, width, height) {"
			+ "if (document.visibilityState !== 'visible') return null;"
			+ "var view = window.visualViewport;"
			+ "var scale = window.devicePixelRatio * view.scale;"
			+ "var known = [];"
			+ "function state(one) {"
			+ "if (one.type === 'checkbox' || one.type === 'radio')"
			+ "return one.indeterminate ? 'mixed' : String(one.checked);"
			+ "if (one.type === 'range') return [one.min || 0, one.max || 100, one.value].join();"
			+ "var said = one.getAttribute('aria-checked') || one.getAttribute('aria-pressed');"
			+ "if (said) return said;"
			+ "return one.getAttribute('role') === 'slider' && one.getAttribute('aria-valuenow')"
			+ "? [one.getAttribute('aria-valuemin') || 0, one.getAttribute('aria-valuemax') || 100,"
			+ "one.getAttribute('aria-valuenow')].join() : null;"
			+ "}"
			+ "(function look(root, left, top) {"
			+ "root.querySelectorAll('*').forEach(function (one) {"
			+ "if (one.shadowRoot) look(one.shadowRoot, left, top);"
			+ "var said = state(one), inner = one.tagName === 'IFRAME' && one.contentDocument;"
			+ "if (!said && !inner) return;"
			+ "var box = one.getBoundingClientRect();"
			+ "if (inner) look(inner, left + box.left + one.clientLeft, top + box.top + one.clientTop);"
			+ "else known.push([said, [box.left + left, box.top + top, box.right + left,"
			+ "box.bottom + top].map(function (at, side) {"
			+ "return Math.min(Math.max(at * scale, 0), side % 2 ? height : width); })]);"
			+ "});"
			+ "})(document, -view.offsetLeft, -view.offsetTop);"
			+ "return places.map(function (place) {"
			+ "var best = null, least = 4 * scale;"
			+ "known.forEach(function (one) {"
			+ "var off = Math.max.apply(null, one[1].map(function (at, side) {"
			+ "return Math.abs(at - place[side]); }));"
			+ "if (off < least) { least = off; best = one[0]; }"
			+ "});"
			+ "return best;"
			+ "});"
			+ "})";

	private Page() {}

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

	/** What the page says about each of these controls, where it says anything. */
	static Map<AccessibilityNodeInfo, String> ask(
		AccessibilityNodeInfo page, List<AccessibilityNodeInfo> controls) {
		Map<AccessibilityNodeInfo, String> told = new HashMap<>();
		JSONArray answers = answers(page, question(page, controls));

		for (int at = 0; at < answers.length(); at += 1) {
			if (!answers.isNull(at)) {
				told.put(controls.get(at), answers.optString(at));
			}
		}

		return told;
	}

	private static String question(
		AccessibilityNodeInfo page, List<AccessibilityNodeInfo> controls) {
		Rect view = new Rect();
		page.getBoundsInScreen(view);
		JSONArray places = new JSONArray();

		for (AccessibilityNodeInfo control : controls) {
			Rect place = new Rect();
			control.getBoundsInScreen(place);
			place.offset(-view.left, -view.top);
			places.put(
				new JSONArray()
					.put(place.left)
					.put(place.top)
					.put(place.right)
					.put(place.bottom));
		}

		return QUESTION + "(" + places + "," + view.width() + "," + view.height() + ")";
	}

	/** Asks one tab after the other, until the one on the screen answers. */
	private static JSONArray answers(AccessibilityNodeInfo page, String question) {
		long end = SystemClock.uptimeMillis() + PATIENCE_MS;

		for (String[] tab : tabs(page)) {
			if (SystemClock.uptimeMillis() > end) {
				break;
			}

			try {
				JSONArray answers = DevTools.evaluate(tab[0], tab[1], question);

				if (answers != null) {
					return answers;
				}
			} catch (IOException | JSONException silent) {
				// A tab in the background doesn't answer. The next one may.
				continue;
			}
		}

		return new JSONArray();
	}

	/** The socket and the address of every tab that may be this page, likely ones first. */
	private static List<String[]> tabs(AccessibilityNodeInfo page) {
		List<String[]> tabs = new ArrayList<>();

		for (String socket : sockets(String.valueOf(page.getPackageName()))) {
			try {
				for (String tab : DevTools.tabs(socket, String.valueOf(page.getText()))) {
					tabs.add(new String[] {socket, tab});
				}
			} catch (IOException | JSONException closed) {
				// This one lets nobody ask, so the state stays unknown.
				continue;
			}
		}

		return tabs;
	}

	/** The sockets that an app's Chromium listens on. */
	private static Set<String> sockets(String app) {
		Set<String> sockets = new LinkedHashSet<>();

		for (String line : lines(SOCKETS, "\n")) {
			Matcher socket = SOCKET.matcher(line);

			if (socket.find() && belongs(socket.group(2), app)) {
				sockets.add(socket.group(1));
			}
		}

		return sockets;
	}

	/** Whether a process is this app's. A browser's socket doesn't name its process. */
	private static boolean belongs(String process, String app) {
		if (process == null) {
			return true;
		}

		List<String> command = lines(new File("/proc/" + process + "/cmdline"), "\0");

		return !command.isEmpty() && command.get(0).split(":")[0].equals(app);
	}

	private static List<String> lines(File file, String end) {
		List<String> lines = new ArrayList<>();

		try (Scanner scanner = new Scanner(file, "UTF-8").useDelimiter(end)) {
			while (scanner.hasNext()) {
				lines.add(scanner.next());
			}
		} catch (IOException hidden) {
			// Android keeps it from the shell, or the process is gone.
			return lines;
		}

		return lines;
	}
}
