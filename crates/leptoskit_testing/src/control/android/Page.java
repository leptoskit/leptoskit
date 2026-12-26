package dev.leptoskit;

import android.graphics.Rect;
import android.net.LocalSocket;
import android.net.LocalSocketAddress;
import android.os.SystemClock;
import android.util.Base64;
import android.view.accessibility.AccessibilityNodeInfo;
import java.io.DataInputStream;
import java.io.File;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Scanner;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * What Chromium leaves out of a web page's accessibility tree while no screen
 * reader is on: whether a box is ticked, and how far a slider goes. The page
 * itself is asked, over the socket that `chrome://inspect` uses.
 */
final class Page {
	// Long enough for a page that is busy; a tab in the background never answers.
	private static final int ANSWER = 700;
	private static final long PATIENCE = 2500;
	private static final int LONGEST = 1 << 20;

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
		if (node.isCheckable() || !isOnPage(node)) {
			return false;
		}
		switch (String.valueOf(node.getClassName())) {
			case "android.widget.CheckBox":
			case "android.widget.RadioButton":
			case "android.widget.Switch":
			case "android.widget.ToggleButton":
				return true;
			default:
				return false;
		}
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
		Rect corner = new Rect();
		page.getBoundsInScreen(corner);
		JSONArray places = new JSONArray();
		for (AccessibilityNodeInfo control : controls) {
			Rect bounds = new Rect();
			control.getBoundsInScreen(bounds);
			places.put(
				new JSONArray()
					.put(bounds.left - corner.left)
					.put(bounds.top - corner.top)
					.put(bounds.right - corner.left)
					.put(bounds.bottom - corner.top));
		}
		String question =
			QUESTION + "(" + places + "," + corner.width() + "," + corner.height() + ")";

		long end = SystemClock.uptimeMillis() + PATIENCE;
		for (String socket : sockets(String.valueOf(page.getPackageName()))) {
			for (String tab : tabs(socket, String.valueOf(page.getText()))) {
				if (SystemClock.uptimeMillis() > end) {
					return told;
				}
				try {
					JSONArray answer = evaluate(socket, tab, question);
					if (answer == null) {
						continue;
					}
					for (int at = 0; at < controls.size(); at += 1) {
						if (!answer.isNull(at)) {
							told.put(controls.get(at), answer.getString(at));
						}
					}
					return told;
				} catch (IOException | JSONException silent) {
					// A tab in the background; the next one may be the one on the screen.
				}
			}
		}
		return told;
	}

	/** The sockets that an app's Chromium listens on, a browser's or a web view's. */
	private static List<String> sockets(String app) {
		List<String> sockets = new ArrayList<>();
		Pattern name = Pattern.compile("@(\\S*devtools_remote(?:_(\\d+))?)$");
		try (Scanner lines = new Scanner(new File("/proc/net/unix"), "UTF-8")) {
			while (lines.hasNextLine()) {
				Matcher found = name.matcher(lines.nextLine());
				if (!found.find() || sockets.contains(found.group(1))) {
					continue;
				}
				String process = found.group(2);
				if (process == null ? !app.contains("webview") : runs(process, app)) {
					sockets.add(found.group(1));
				}
			}
		} catch (IOException hidden) {
			// Then the page can't be asked.
		}
		return sockets;
	}

	private static boolean runs(String process, String app) {
		try (Scanner line = new Scanner(new File("/proc/" + process + "/cmdline"), "UTF-8")) {
			return line.useDelimiter("\0").hasNext() && line.next().split(":")[0].equals(app);
		} catch (IOException gone) {
			return false;
		}
	}

	/** The addresses of the open tabs, those with this title first. */
	private static List<String> tabs(String socket, String title) {
		List<String> tabs = new ArrayList<>();
		try (LocalSocket line = connect(socket)) {
			send(line, "GET /json/list HTTP/1.1\r\nHost: localhost\r\n\r\n");
			DataInputStream in = new DataInputStream(line.getInputStream());
			byte[] body = new byte[length(headers(in))];
			in.readFully(body);
			JSONArray list = new JSONArray(new String(body, StandardCharsets.UTF_8));
			int named = 0;
			for (int at = 0; at < list.length(); at += 1) {
				JSONObject tab = list.getJSONObject(at);
				String address = tab.optString("webSocketDebuggerUrl");
				if (!tab.optString("type").equals("page") || address.isEmpty()) {
					continue;
				}
				String path = address.substring(address.indexOf("/devtools"));
				if (tab.optString("title").equals(title)) {
					tabs.add(named, path);
					named += 1;
				} else {
					tabs.add(path);
				}
			}
		} catch (IOException | JSONException closed) {
			// Then the page can't be asked.
		}
		return tabs;
	}

	private static JSONArray evaluate(String socket, String tab, String question)
		throws IOException, JSONException {
		try (LocalSocket line = connect(socket)) {
			String key = Base64.encodeToString(new byte[16], Base64.NO_WRAP);
			send(
				line,
				"GET " + tab + " HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n"
					+ "Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n"
					+ "Sec-WebSocket-Key: " + key + "\r\n\r\n");
			DataInputStream in = new DataInputStream(line.getInputStream());
			if (!headers(in).contains(" 101 ")) {
				throw new IOException("no web socket");
			}
			JSONObject call =
				new JSONObject()
					.put("id", 1)
					.put("method", "Runtime.evaluate")
					.put(
						"params",
						new JSONObject().put("expression", question).put("returnByValue", true));
			write(line.getOutputStream(), call.toString().getBytes(StandardCharsets.UTF_8));
			while (true) {
				JSONObject answer = new JSONObject(read(in));
				if (answer.optInt("id") == 1) {
					return answer.getJSONObject("result")
						.getJSONObject("result")
						.optJSONArray("value");
				}
			}
		}
	}

	private static LocalSocket connect(String name) throws IOException {
		LocalSocket line = new LocalSocket();
		try {
			line.connect(new LocalSocketAddress(name, LocalSocketAddress.Namespace.ABSTRACT));
			line.setSoTimeout(ANSWER);
		} catch (IOException refused) {
			line.close();
			throw refused;
		}
		return line;
	}

	private static void send(LocalSocket line, String request) throws IOException {
		line.getOutputStream().write(request.getBytes(StandardCharsets.UTF_8));
	}

	private static String headers(DataInputStream in) throws IOException {
		StringBuilder headers = new StringBuilder();
		while (headers.length() < 16 * 1024 && headers.indexOf("\r\n\r\n") < 0) {
			headers.append((char) in.readUnsignedByte());
		}
		return headers.toString();
	}

	private static int length(String headers) throws IOException {
		Matcher length =
			Pattern.compile("content-length: *(\\d{1,7})\\b", Pattern.CASE_INSENSITIVE)
				.matcher(headers);
		if (!length.find()) {
			throw new IOException("an answer without a length");
		}
		return Integer.parseInt(length.group(1));
	}

	/** Sends one message. What a client sends has to be masked, if only with zeros. */
	private static void write(OutputStream out, byte[] message) throws IOException {
		byte[] frame = new byte[message.length + 14];
		frame[0] = (byte) 0x81;
		frame[1] = (byte) 0xFF;
		for (int at = 0; at < 4; at += 1) {
			frame[9 - at] = (byte) (message.length >>> (8 * at));
		}
		System.arraycopy(message, 0, frame, 14, message.length);
		out.write(frame);
	}

	/** Reads one message, which may come in several frames. */
	private static String read(DataInputStream in) throws IOException {
		StringBuilder message = new StringBuilder();
		while (true) {
			int kind = in.readUnsignedByte();
			long length = in.readUnsignedByte() & 0x7F;
			if (length == 126) {
				length = in.readUnsignedShort();
			} else if (length == 127) {
				length = in.readLong();
			}
			if (length < 0 || length > LONGEST) {
				throw new IOException("too long an answer");
			}
			byte[] part = new byte[(int) length];
			in.readFully(part);
			if ((kind & 0x0F) == 8) {
				throw new IOException("the page hung up");
			}
			if ((kind & 0x0F) <= 2) {
				message.append(new String(part, StandardCharsets.UTF_8));
				if ((kind & 0x80) != 0) {
					return message.toString();
				}
			}
		}
	}
}
