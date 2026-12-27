package dev.leptoskit;

import android.os.SystemClock;
import android.view.accessibility.AccessibilityNodeInfo;
import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Scanner;
import java.util.Set;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.json.JSONException;

/**
 * The tab of a browser, or the web view of an app, that is on the screen. It
 * answers over the socket that `chrome://inspect` uses.
 */
final class Browser {
	private static final long PATIENCE_MS = 2500;

	// Where Linux lists the open sockets, and how Chromium names the ones it
	// listens on: a browser's, or with a process number a web view's.
	private static final File SOCKETS = new File("/proc/net/unix");
	private static final Pattern SOCKET = Pattern.compile("@(\\S*devtools_remote(?:_(\\d+))?)$");

	private final List<String[]> tabs;

	private Browser(List<String[]> tabs) {
		this.tabs = tabs;
	}

	/** The browser that shows this page, in the window with this outermost element. */
	static Browser of(AccessibilityNodeInfo page, AccessibilityNodeInfo root) {
		String app = String.valueOf(page.getPackageName());
		String title = String.valueOf(page.getText());
		String address = address(root, app);
		List<String[]> tabs = new ArrayList<>();

		for (String socket : sockets(app)) {
			try {
				for (String tab : DevTools.tabs(socket, title, address)) {
					tabs.add(new String[] {socket, tab});
				}
			} catch (IOException | JSONException closed) {
				// This one lets nobody ask.
				System.err.println("screen: " + socket + ": " + closed);
				continue;
			}
		}

		return new Browser(tabs);
	}

	/** What the browser's own bar gives as the page's address. */
	private static String address(AccessibilityNodeInfo root, String app) {
		for (AccessibilityNodeInfo bar : root.findAccessibilityNodeInfosByViewId(app + ":id/url_bar")) {
			return String.valueOf(bar.getText());
		}

		return "";
	}

	/**
	 * Runs an expression in one tab after the other, until the one on the screen
	 * answers: every other one answers null, or nothing at all.
	 */
	Object ask(String expression) {
		long end = SystemClock.uptimeMillis() + PATIENCE_MS;

		for (String[] tab : new ArrayList<>(tabs)) {
			if (SystemClock.uptimeMillis() > end) {
				break;
			}

			try {
				Object answer = DevTools.evaluate(tab[0], tab[1], expression);

				if (answer != null) {
					// The next question goes to this one first.
					tabs.remove(tab);
					tabs.add(0, tab);

					return answer;
				}
			} catch (IOException | JSONException silent) {
				// A tab in the background doesn't answer. The next one may.
				System.err.println("screen: " + tab[1] + ": " + silent);
				continue;
			}
		}

		return null;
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
