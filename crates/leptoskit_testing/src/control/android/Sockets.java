package dev.leptoskit;

import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Scanner;
import java.util.Set;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * The sockets that `chrome://inspect` uses to talk to a browser or a web view.
 * A phone lets only `adb` connect to them, so LeptosKit asks the page itself.
 */
final class Sockets {
	// Where Linux lists the open sockets, and how Chromium names the ones it
	// listens on: a browser's, or with a process number a web view's.
	private static final File OPEN = new File("/proc/net/unix");
	private static final Pattern NAME =
		Pattern.compile("@((?!stetho)\\S*devtools_remote(?:_(\\d+))?)$");

	private Sockets() {}

	/** The names of the sockets that an app's Chromium listens on. */
	static String of(String app) {
		Set<String> names = new LinkedHashSet<>();

		for (String line : lines(OPEN, "\n")) {
			Matcher name = NAME.matcher(line);

			if (name.find() && belongs(name.group(2), app)) {
				names.add(name.group(1));
			}
		}

		return String.join(" ", names);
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
