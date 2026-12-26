// What `adb` alone can't do on an Android device: read a screen that never
// stands still, type text in any language, and tell the apps' names.
//
// `build.sh` compiles this into `screen.dex`, which LeptosKit puts on the device
// and starts with `app_process`, as the shell user and without installing
// anything. It works through the same accessibility interface as
// `uiautomator dump`, whose format it also writes.
package dev.leptoskit;

import android.accessibilityservice.AccessibilityService;
import android.accessibilityservice.AccessibilityServiceInfo;
import android.app.ActivityManager;
import android.app.UiAutomation;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.graphics.Point;
import android.graphics.Rect;
import android.graphics.Region;
import android.hardware.display.DisplayManager;
import android.os.Build;
import android.os.Bundle;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.SystemClock;
import android.util.Base64;
import android.view.Display;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.io.BufferedOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.PrintStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.HashSet;
import java.util.Scanner;
import java.util.Set;
import java.util.concurrent.TimeoutException;

public final class Screen {
	// A screen counts as still after this long without a change, and is read
	// after `PATIENCE` whether it is still or not.
	private static final long STILL = 400;
	private static final long PATIENCE = 3000;

	// How long a hidden web page gets to show itself again, and where the window
	// is noted in which it didn't.
	private static final long RETURN = 2500;
	private static final File BLANK = new File("/data/local/tmp/leptoskit-screen-blank");

	public static void main(String[] args) {
		// The framework's own classes expect a process to have one.
		Looper.prepareMainLooper();
		int status = 1;

		try (PrintStream out =
			new PrintStream(new BufferedOutputStream(System.out), false, "UTF-8")) {
			String command = args.length > 0 ? args[0] : "";
			String argument = args.length > 1 ? decoded(args[1]) : "";

			switch (command) {
				case "tree":
					tree(out);
					break;
				case "type":
					type(argument, false);
					break;
				case "replace":
					type(argument, true);
					break;
				case "apps":
					apps(out);
					break;
				default:
					throw new IllegalArgumentException("unknown command " + command);
			}

			status = 0;
		} catch (Throwable error) {
			Throwable cause = error;

			while (cause.getCause() != null) {
				cause = cause.getCause();
			}

			System.err.println("screen: " + String.valueOf(cause).split("\n")[0]);
		}

		// Threads of the framework would keep the process alive.
		System.exit(status);
	}

	private static String decoded(String argument) {
		return new String(Base64.decode(argument, Base64.DEFAULT), StandardCharsets.UTF_8);
	}

	/** The part of the screen that a window takes touches on. */
	private static Rect touchable(AccessibilityWindowInfo window) {
		Rect bounds = new Rect();

		if (Build.VERSION.SDK_INT >= 33) {
			Region region = new Region();
			window.getRegionInScreen(region);
			region.getBounds(bounds);
		} else {
			window.getBoundsInScreen(bounds);
		}

		return bounds;
	}

	/**
	 * Connects to the accessibility interface the way `uiautomator` does. It
	 * serves one program at a time, so another one may have to finish first.
	 */
	private static UiAutomation connect() throws Exception {
		for (int attempt = 0; ; attempt += 1) {
			try {
				return connectOnce();
			} catch (Exception taken) {
				if (attempt == 15) {
					throw taken;
				}

				Thread.sleep(200);
			}
		}
	}

	private static UiAutomation connectOnce() throws Exception {
		HandlerThread thread = new HandlerThread("screen");
		thread.start();
		Class<?> connection = Class.forName("android.app.IUiAutomationConnection");
		Constructor<?> constructor =
			UiAutomation.class.getDeclaredConstructor(Looper.class, connection);
		constructor.setAccessible(true);
		UiAutomation automation =
			(UiAutomation)
				constructor.newInstance(
					thread.getLooper(),
					Class.forName("android.app.UiAutomationConnection")
						.getDeclaredConstructor()
						.newInstance());

		if (Build.VERSION.SDK_INT >= 24) {
			// A screen reader that is on stays on.
			Method connect = UiAutomation.class.getDeclaredMethod("connect", int.class);
			connect.setAccessible(true);
			connect.invoke(automation, UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
		} else {
			Method connect = UiAutomation.class.getDeclaredMethod("connect");
			connect.setAccessible(true);
			connect.invoke(automation);
		}

		AccessibilityServiceInfo info = automation.getServiceInfo();
		info.flags |=
			AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS
				| AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS;
		automation.setServiceInfo(info);

		return automation;
	}

	private static void settle(UiAutomation automation) {
		try {
			automation.waitForIdle(STILL, PATIENCE);
		} catch (TimeoutException moving) {
			// A clock, a video, or a spinner: what it shows now is good enough.
		}
	}

	private static AccessibilityNodeInfo root(UiAutomation automation) throws Exception {
		for (int attempt = 0; attempt < 20; attempt += 1) {
			AccessibilityNodeInfo root = automation.getRootInActiveWindow();

			if (root != null) {
				return root;
			}

			Thread.sleep(100);
		}

		throw new IllegalStateException("no window is in front");
	}

	private static void tree(PrintStream out) throws Exception {
		UiAutomation automation = connect();
		settle(automation);
		AccessibilityNodeInfo root = root(automation);

		if (hidesPage(root)) {
			root = uncover(automation, root);
		}

		Display display =
			((DisplayManager) context().getSystemService(Context.DISPLAY_SERVICE))
				.getDisplay(Display.DEFAULT_DISPLAY);
		Point size = new Point();
		display.getRealSize(size);

		Tree tree = new Tree(new Rect(0, 0, size.x, size.y), display.getRotation());
		AccessibilityWindowInfo front = root.getWindow();
		tree.add(root);

		for (AccessibilityWindowInfo window : automation.getWindows()) {
			if (window.getType() == AccessibilityWindowInfo.TYPE_INPUT_METHOD) {
				tree.keyboard(touchable(window));
			} else if (window.getType() == AccessibilityWindowInfo.TYPE_APPLICATION
				&& front != null
				&& window.getLayer() > front.getLayer()
				&& window.getRoot() != null) {
				// A list of suggestions lies over the app without being in front.
				tree.add(window.getRoot());
			}
		}

		out.println(tree.written());
	}

	/**
	 * Whether a web page is in front whose elements Chromium keeps to itself. It
	 * stops telling them five seconds after the first look, unless a screen
	 * reader is on, and starts again when its app comes back to the front.
	 */
	private static boolean hidesPage(AccessibilityNodeInfo root) {
		return Build.VERSION.SDK_INT >= 29
			&& hiddenPage(root, browsers().contains(String.valueOf(root.getPackageName())), 0);
	}

	private static boolean hiddenPage(AccessibilityNodeInfo node, boolean browser, int depth) {
		int children = depth < Tree.MAX_DEPTH ? node.getChildCount() : 0;

		if (children == 0) {
			String type = String.valueOf(node.getClassName());
			boolean page =
				type.equals("android.webkit.WebView")
					|| (browser
						&& type.equals("android.widget.FrameLayout")
						&& node.isFocusable()
						&& node.getContentDescription() != null);

			// Chromium marks what it tells about a page, an empty one too.
			return page && !node.getExtras().containsKey("AccessibilityNodeInfo.chromeRole");
		}

		for (int child = 0; child < children; child += 1) {
			AccessibilityNodeInfo inner = node.getChild(child);

			if (inner != null && inner.isVisibleToUser() && hiddenPage(inner, browser, depth + 1)) {
				return true;
			}
		}

		return false;
	}

	/** The packages that open web pages. */
	private static Set<String> browsers() {
		Set<String> browsers = new HashSet<>();
		Intent browser = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_APP_BROWSER);

		try {
			for (ResolveInfo app : context().getPackageManager().queryIntentActivities(browser, 0)) {
				browsers.add(app.activityInfo.packageName);
			}
		} catch (Exception unknown) {
			// Then only web pages inside of apps are found.
		}

		return browsers;
	}

	/** Goes to the home screen and straight back, once for a window it doesn't help. */
	private static AccessibilityNodeInfo uncover(
		UiAutomation automation, AccessibilityNodeInfo hidden) throws Exception {
		String window = hidden.getPackageName() + " " + hidden.getWindowId();

		if (window.equals(noted())) {
			return hidden;
		}

		int task = frontTask();
		automation.performGlobalAction(AccessibilityService.GLOBAL_ACTION_HOME);
		awaitFront(automation, hidden.getPackageName(), false);
		toFront(task);
		awaitFront(automation, hidden.getPackageName(), true);

		long end = SystemClock.uptimeMillis() + RETURN;
		AccessibilityNodeInfo root = root(automation);

		while (hidesPage(root) && SystemClock.uptimeMillis() < end) {
			Thread.sleep(100);
			automation.clearCache();
			root = root(automation);
		}

		if (hidesPage(root)) {
			note(root.getPackageName() + " " + root.getWindowId());
		} else {
			settle(automation);
			root = root(automation);
		}

		return root;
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

	private static void note(String window) throws IOException {
		try (PrintStream note = new PrintStream(BLANK, "UTF-8")) {
			note.println(window);
		}
	}

	private static int frontTask() throws Exception {
		ActivityManager activities =
			(ActivityManager) context().getSystemService(Context.ACTIVITY_SERVICE);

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

	/** Puts text into the focused input, after what it holds or in its place. */
	private static void type(String text, boolean replace) throws Exception {
		AccessibilityNodeInfo input = focused(connect());

		String before = "";
		boolean empty =
			input.getText() == null
				|| (Build.VERSION.SDK_INT >= 26 && input.isShowingHintText());

		if (!replace && !empty) {
			before = input.getText().toString();
		}

		Bundle arguments = new Bundle();
		arguments.putCharSequence(
			AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, before + text);

		if (!input.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, arguments)) {
			throw new IllegalStateException("the focused input takes no text");
		}
	}

	/** The focused input. It may only just have been touched. */
	private static AccessibilityNodeInfo focused(UiAutomation automation) throws Exception {
		for (int attempt = 0; attempt < 10; attempt += 1) {
			AccessibilityNodeInfo input =
				root(automation).findFocus(AccessibilityNodeInfo.FOCUS_INPUT);

			if (input != null && input.isEditable()) {
				return input;
			}

			Thread.sleep(100);
		}

		throw new IllegalStateException("no input has the focus");
	}

	/** Prints every app with an icon: its package, a tab, and its name. */
	private static void apps(PrintStream out) throws Exception {
		PackageManager packages = context().getPackageManager();
		Intent launcher = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);

		for (ResolveInfo app : packages.queryIntentActivities(launcher, 0)) {
			String name = String.valueOf(app.loadLabel(packages)).replaceAll("\\s+", " ");
			out.println(app.activityInfo.packageName + "\t" + name);
		}
	}

	private static Context context;

	/** The context of the system itself: this process belongs to no app. */
	private static Context context() throws Exception {
		if (context != null) {
			return context;
		}

		Class<?> type = Class.forName("android.app.ActivityThread");
		Constructor<?> constructor = type.getDeclaredConstructor();
		constructor.setAccessible(true);
		Object thread = constructor.newInstance();
		Field current = type.getDeclaredField("sCurrentActivityThread");
		current.setAccessible(true);
		current.set(null, thread);
		Field system = type.getDeclaredField("mSystemThread");
		system.setAccessible(true);
		system.setBoolean(thread, true);
		Method method = type.getDeclaredMethod("getSystemContext");
		method.setAccessible(true);
		context = (Context) method.invoke(thread);

		return context;
	}
}
