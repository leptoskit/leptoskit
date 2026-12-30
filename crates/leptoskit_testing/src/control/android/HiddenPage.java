package dev.leptoskit;

import android.accessibilityservice.AccessibilityService;
import android.app.ActivityManager;
import android.app.UiAutomation;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.os.Build;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.accessibility.AccessibilityNodeInfo;
import java.io.File;
import java.io.IOException;
import java.io.PrintStream;
import java.util.HashSet;
import java.util.Scanner;
import java.util.Set;

/**
 * A web page whose elements Chromium keeps to itself. In a browser it always
 * does since version 158, unless an accessibility service is on. In a web view,
 * and before that version, it stops telling them five seconds after the first
 * look, and starts again when its app comes back to the front.
 */
final class HiddenPage {
	// How long a page that Chromium tells of gets to show its first element, and
	// how long one that was hidden gets to show itself again.
	private static final long ARRIVAL = 800;
	private static final long RETURN = 2500;

	// How long its app stays in the back. Chromium hides a page only after the
	// home screen has come in, so a second try gives it more time.
	private static final long[] AWAY = {0, 1000};

	// Notes the page for which it didn't help, because it is empty. A look at one
	// with elements forgets the note.
	private static final File BLANK = new File("/data/local/tmp/leptoskit-screen-blank");

	// Chromium 91, which the emulators of Android 11 and 12 come with, leaves out
	// an element that has changed between two looks. Version 109 is the next one
	// that was tried, and it doesn't.
	private static final int REMEMBERS = 109;
	private static final String WEB_VIEW = "com.google.android.webview";

	private HiddenPage() {}

	/**
	 * The window in front, with the elements of its page where there are any. This
	 * is for a page that LeptosKit can't ask itself.
	 */
	static AccessibilityNodeInfo shown(UiAutomation automation, AccessibilityNodeInfo front)
		throws Exception {
		if (Build.VERSION.SDK_INT < 29) {
			return front;
		}

		AccessibilityNodeInfo root = front;
		AccessibilityNodeInfo page = empty(root);

		// Chromium marks what it tells. A page can still be loading then, but one
		// that was opened just as Chromium stopped telling stays empty.
		if (page != null && page.getExtras().containsKey("AccessibilityNodeInfo.chromeRole")) {
			root = await(automation, root, ARRIVAL);
			page = empty(root);
		}

		if (page == null) {
			BLANK.delete();

			return root;
		}

		return name(root, page).equals(noted()) ? root : uncover(automation, root);
	}

	/** The page in this window that shows no element, or null. */
	static AccessibilityNodeInfo empty(AccessibilityNodeInfo root) {
		return empty(root, browsers().contains(String.valueOf(root.getPackageName())), 0);
	}

	private static AccessibilityNodeInfo empty(
		AccessibilityNodeInfo node, boolean browser, int depth) {
		int children = depth < Tree.MAX_DEPTH ? node.getChildCount() : 0;

		if (children == 0) {
			return isPage(node, browser) ? node : null;
		}

		for (int child = 0; child < children; child += 1) {
			AccessibilityNodeInfo inner = node.getChild(child);
			boolean seen = inner != null && inner.isVisibleToUser();
			AccessibilityNodeInfo page = seen ? empty(inner, browser, depth + 1) : null;

			if (page != null) {
				return page;
			}
		}

		return null;
	}

	private static boolean isPage(AccessibilityNodeInfo node, boolean browser) {
		String type = String.valueOf(node.getClassName());

		return type.equals("android.webkit.WebView")
			|| (browser
				&& type.equals("android.widget.FrameLayout")
				&& node.isFocusable()
				&& node.getContentDescription() != null);
	}

	/** Whether there is a web page in this element. */
	static boolean isPageIn(AccessibilityNodeInfo node, int depth) {
		if (String.valueOf(node.getClassName()).equals("android.webkit.WebView")) {
			return true;
		}

		int children = depth < Tree.MAX_DEPTH ? node.getChildCount() : 0;

		for (int child = 0; child < children; child += 1) {
			AccessibilityNodeInfo inner = node.getChild(child);

			if (inner != null && isPageIn(inner, depth + 1)) {
				return true;
			}
		}

		return false;
	}

	/**
	 * Whether the elements of this page may be out of date. Browsers that aren't
	 * Chrome count their versions differently, so some are doubted for nothing.
	 */
	static boolean isDoubtful(AccessibilityNodeInfo page) {
		String app = String.valueOf(page.getPackageName());
		String chromium = browsers().contains(app) ? app : WEB_VIEW;

		try {
			String version =
				Screen.context().getPackageManager().getPackageInfo(chromium, 0).versionName;

			return Integer.parseInt(version.split("\\.")[0]) < REMEMBERS;
		} catch (Exception unknown) {
			return false;
		}
	}

	/** The packages that open web pages. */
	private static Set<String> browsers() {
		Set<String> browsers = new HashSet<>();
		Intent browser = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_APP_BROWSER);

		try {
			PackageManager packages = Screen.context().getPackageManager();

			for (ResolveInfo app : packages.queryIntentActivities(browser, 0)) {
				browsers.add(app.activityInfo.packageName);
			}
		} catch (Exception unknown) {
			// Then only web pages inside of apps are found.
		}

		return browsers;
	}

	/** Goes to the home screen and back until the page shows its elements. */
	private static AccessibilityNodeInfo uncover(
		UiAutomation automation, AccessibilityNodeInfo hidden) throws Exception {
		CharSequence app = hidden.getPackageName();
		int task = frontTask();
		AccessibilityNodeInfo root = hidden;

		for (long away : AWAY) {
			automation.performGlobalAction(AccessibilityService.GLOBAL_ACTION_HOME);
			awaitFront(automation, app, false);
			Thread.sleep(away);
			toFront(task);
			awaitFront(automation, app, true);
			root = await(automation, Screen.root(automation), RETURN);

			if (empty(root) == null) {
				Screen.settle(automation);

				return Screen.root(automation);
			}
		}

		note(name(root, empty(root)));

		return root;
	}

	/** Waits until the page shows an element, but not forever. */
	private static AccessibilityNodeInfo await(
		UiAutomation automation, AccessibilityNodeInfo front, long patience) throws Exception {
		long end = SystemClock.uptimeMillis() + patience;
		AccessibilityNodeInfo root = front;

		while (empty(root) != null && SystemClock.uptimeMillis() < end) {
			Thread.sleep(100);
			// Forgets the elements it has read, which `clearCache` does only since
			// Android 14.
			automation.setServiceInfo(automation.getServiceInfo());
			root = Screen.root(automation);
		}

		return root;
	}

	/** Tells one page from another, also in the same window. */
	private static String name(AccessibilityNodeInfo root, AccessibilityNodeInfo page) {
		int title = String.valueOf(page.getText()).hashCode();

		return root.getPackageName() + " " + root.getWindowId() + " " + title;
	}

	private static void awaitFront(UiAutomation automation, CharSequence name, boolean there)
		throws Exception {
		for (int attempt = 0; attempt < 30; attempt += 1) {
			AccessibilityNodeInfo root = automation.getRootInActiveWindow();

			if (root != null && name.equals(root.getPackageName()) == there) {
				return;
			}

			Thread.sleep(50);
		}
	}

	private static String noted() {
		try (Scanner note = new Scanner(BLANK, "UTF-8")) {
			return note.hasNextLine() ? note.nextLine() : "";
		} catch (IOException none) {
			return "";
		}
	}

	private static void note(String page) throws IOException {
		try (PrintStream note = new PrintStream(BLANK, "UTF-8")) {
			note.println(page);
		}
	}

	private static int frontTask() throws Exception {
		ActivityManager activities =
			(ActivityManager) Screen.context().getSystemService(Context.ACTIVITY_SERVICE);

		return activities.getRunningTasks(1).get(0).taskId;
	}

	private static void toFront(int task) throws Exception {
		Object service =
			Class.forName("android.app.ActivityTaskManager").getMethod("getService").invoke(null);
		service
			.getClass()
			.getMethod(
				"moveTaskToFront",
				Class.forName("android.app.IApplicationThread"),
				String.class,
				int.class,
				int.class,
				Bundle.class)
			.invoke(service, null, "com.android.shell", task, 0, null);
	}
}
