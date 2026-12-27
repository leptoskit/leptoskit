package dev.leptoskit;

import android.net.LocalSocket;
import android.net.LocalSocketAddress;
import android.util.Base64;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** As much of the DevTools protocol as it takes to ask a page of Chromium one question. */
final class DevTools {
	// Long enough for a page that is busy; a tab in the background never answers.
	private static final int ANSWER_MS = 700;
	private static final int LONGEST_HEADERS = 16 * 1024;
	private static final int LONGEST_MESSAGE = 4 * 1024 * 1024;

	private static final Pattern LENGTH =
		Pattern.compile("content-length: *(\\d{1,7})\\b", Pattern.CASE_INSENSITIVE);

	// How a web socket frames its messages: RFC 6455, section 5.2.
	private static final int LAST_FRAME = 0x80;
	private static final int KIND = 0x0F;
	private static final int TEXT = 1;
	private static final int BINARY = 2;
	private static final int CLOSE = 8;
	private static final int MASKED = 0x80;
	private static final int SIZE = 0x7F;
	private static final int SHORT_SIZE = 126;
	private static final int LONG_SIZE = 127;
	private static final int HEADER = 2 + 8 + 4;

	private DevTools() {}

	/**
	 * Where to ask a browser's open tabs. Those with this title and this address
	 * come first, and after them the ones that were used last.
	 */
	static List<String> tabs(String socket, String title, String address)
		throws IOException, JSONException {
		List<String> tabs = new ArrayList<>();
		int named = 0;
		JSONArray list = list(socket);

		for (int at = 0; at < list.length(); at += 1) {
			JSONObject tab = list.getJSONObject(at);
			int path = tab.optString("webSocketDebuggerUrl").indexOf("/devtools");

			if (path < 0 || !tab.optString("type").equals("page")) {
				continue;
			}

			boolean first =
				tab.optString("title").equals(title) || isAt(tab.optString("url"), address);
			String place = tab.getString("webSocketDebuggerUrl").substring(path);
			tabs.add(first ? named : tabs.size(), place);
			named += first ? 1 : 0;
		}

		return tabs;
	}

	/** Whether this is the address that a browser's bar shows, which leaves out its start. */
	private static boolean isAt(String url, String shown) {
		return !shown.isEmpty() && url.replaceFirst("/$", "").endsWith(shown.replaceFirst("/$", ""));
	}

	private static JSONArray list(String socket) throws IOException, JSONException {
		try (LocalSocket line = connect(socket)) {
			send(line, "GET /json/list HTTP/1.1\r\nHost: localhost\r\n\r\n");
			DataInputStream in = new DataInputStream(line.getInputStream());
			Matcher length = LENGTH.matcher(headers(in));

			if (!length.find()) {
				throw new IOException("an answer without a length");
			}

			byte[] body = new byte[Integer.parseInt(length.group(1))];
			in.readFully(body);

			return new JSONArray(new String(body, StandardCharsets.UTF_8));
		}
	}

	/** Runs an expression in a tab. Null when that is its value, or it has none. */
	static Object evaluate(String socket, String tab, String expression)
		throws IOException, JSONException {
		JSONObject parameters =
			new JSONObject().put("expression", expression).put("returnByValue", true);
		JSONObject call =
			new JSONObject()
				.put("id", 1)
				.put("method", "Runtime.evaluate")
				.put("params", parameters);

		try (LocalSocket line = connect(socket)) {
			send(
				line,
				"GET " + tab + " HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n"
					+ "Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n"
					+ "Sec-WebSocket-Key: " + Base64.encodeToString(new byte[16], Base64.NO_WRAP)
					+ "\r\n\r\n");
			DataInputStream in = new DataInputStream(line.getInputStream());

			if (!headers(in).contains(" 101 ")) {
				throw new IOException("no web socket");
			}

			write(line.getOutputStream(), call.toString().getBytes(StandardCharsets.UTF_8));
			JSONObject answer = new JSONObject(read(in));

			while (answer.optInt("id") != 1) {
				answer = new JSONObject(read(in));
			}

			JSONObject result = answer.getJSONObject("result").getJSONObject("result");

			return result.isNull("value") ? null : result.get("value");
		}
	}

	private static LocalSocket connect(String name) throws IOException {
		LocalSocket line = new LocalSocket();

		try {
			line.connect(new LocalSocketAddress(name, LocalSocketAddress.Namespace.ABSTRACT));
			line.setSoTimeout(ANSWER_MS);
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

		while (headers.length() < LONGEST_HEADERS && headers.indexOf("\r\n\r\n") < 0) {
			headers.append((char) in.readUnsignedByte());
		}

		return headers.toString();
	}

	/** Sends one message. What a client sends has to be masked, if only with zeros. */
	private static void write(OutputStream out, byte[] message) throws IOException {
		out.write(
			ByteBuffer.allocate(HEADER + message.length)
				.put((byte) (LAST_FRAME | TEXT))
				.put((byte) (MASKED | LONG_SIZE))
				.putLong(message.length)
				.putInt(0)
				.put(message)
				.array());
	}

	/** Reads one message, which may come in several frames. */
	private static String read(DataInputStream in) throws IOException {
		ByteArrayOutputStream message = new ByteArrayOutputStream();
		boolean whole = false;

		while (!whole) {
			int first = in.readUnsignedByte();
			byte[] part = new byte[size(in)];
			in.readFully(part);
			int kind = first & KIND;

			if (kind == CLOSE) {
				throw new IOException("the page hung up");
			}

			// Anything else is a ping.
			if (kind <= BINARY) {
				message.write(part);
				whole = (first & LAST_FRAME) != 0;
			}
		}

		return message.toString("UTF-8");
	}

	private static int size(DataInputStream in) throws IOException {
		long size = in.readUnsignedByte() & SIZE;

		if (size == SHORT_SIZE) {
			size = in.readUnsignedShort();
		} else if (size == LONG_SIZE) {
			size = in.readLong();
		}

		if (size < 0 || size > LONGEST_MESSAGE) {
			throw new IOException("too long an answer");
		}

		return (int) size;
	}
}
