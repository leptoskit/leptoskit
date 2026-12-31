// Local infrastructure for the packaged-console browser check: a loopback
// SMTP sink, a self-signed TLS terminator, the control plane's environment,
// and small Chrome/CDP and HTTP helpers. It never touches production.

import { assert } from "../../leptoskit_app/tests/browser.mjs";

/// The only address the disposable local control plane sends mail to.
export const EMAIL = "ana@example.test";

export const HTTP_OK = 200;
export const HTTP_NOT_MODIFIED = 304;
export const HTTP_BAD_REQUEST = 400;
export const HTTP_UNAUTHORIZED = 401;
export const HTTP_NOT_FOUND = 404;

const READY_TIMEOUT_MS = 90_000;
const READY_POLL_INTERVAL_MS = 250;
const HTTP_TIMEOUT_MS = 1_000;
const PAGE_TIMEOUT_MS = 30_000;
const PAGE_POLL_INTERVAL_MS = 100;
const QUIET_MS = 1_000;
const EVENTUALLY_TIMEOUT_MS = 15_000;
const EVENTUALLY_INTERVAL_MS = 150;

const SIGN_IN_MAIL_TIMEOUT_MS = 20_000;
const MAIL_POLL_INTERVAL_MS = 50;
const DEVICE_POLL_DELAY_MS = 6_000;
const DEVICE_TOKEN_TIMEOUT_MS = 30_000;
const DEVICE_TOKEN_INTERVAL_MS = 6_000;

/// Checks that a packaged asset was delivered, from every status it answered
/// in order. The first load has nothing cached, so it must answer 200. A
/// later one may answer 304, which says the delivered copy is still good.
export function assertDelivered(path, statuses) {
	const [first, ...later] = statuses;
	assert(
		first === HTTP_OK &&
			later.every((status) =>
				status === HTTP_OK || status === HTTP_NOT_MODIFIED
			),
		`${path} answered ${statuses.join(", ") || "no request"}`,
	);
}

/// The page's visible words. The console keeps some words together with
/// no-break spaces, which read as spaces here.
export const WORDS = `document.body.innerText.replaceAll("\\u00a0", " ")`;

/// The test catalogue's one plan, the one every organisation starts on.
export const CATALOGUE = JSON.stringify({
	currency: "usd",
	plans: [{
		id: "hobby",
		name: "Hobby",
		monthly: 0,
		allowances: { build_minutes_linux: 2 },
		limits: { organizations: 2, projects: 1, custom_domains: 0 },
	}],
	meters: { build_minutes_linux: { minor: 10 } },
});

/// Marks the console's Wasm as instantiated, so the test knows hydration has
/// had its chance before it presses anything. Installed before any page
/// script runs.
export const WASM_PROBE = `(() => {
	const streaming = WebAssembly.instantiateStreaming;
	WebAssembly.instantiateStreaming = async (...args) => {
		const result = await streaming.apply(WebAssembly, args);
		globalThis.__leptoskit_console_wasm = true;
		return result;
	};
	const instantiate = WebAssembly.instantiate;
	WebAssembly.instantiate = async (...args) => {
		const result = await instantiate.apply(WebAssembly, args);
		globalThis.__leptoskit_console_wasm = true;
		return result;
	};
})();`;

/// Test-only key rings, shaped as the server's variables require.
const AUTH_KEYS = "k1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const VAULT_KEYS = "v1:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBA";

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/// Where the test is, when the run asks to see it.
export function step(message) {
	if (Deno.env.get("LEPTOSKIT_CLOUD_BROWSER_VERBOSE")) console.log(message);
}

/// The sign-in code in a message's Subject, or anywhere when the Subject is
/// folded.
export function codeIn(raw) {
	const subject = raw
		.split(/\r?\n(?![ \t])/)
		.find((line) => /^subject:/i.test(line));
	const match = (subject ?? raw).match(/\b([A-Z0-9]{4}-[A-Z0-9]{4})\b/);

	return match?.[1] ?? null;
}

function closeConnection(connection) {
	try {
		connection.close();
	} catch (error) {
		if (!(error instanceof Deno.errors.BadResource)) {
			step(`closing a connection failed: ${error.message}`);
		}
	}
}

async function closeWriter(writer) {
	try {
		await writer.close();
	} catch (error) {
		if (!(error instanceof Deno.errors.BadResource)) {
			step(`closing a mail writer failed: ${error.message}`);
		}
	}
}

function writeLine(writer, encoder, line) {
	return writer.write(encoder.encode(`${line}\r\n`));
}

function writeRaw(writer, encoder, text) {
	return writer.write(encoder.encode(text));
}

class LineReader {
	#reader;
	#buffer = "";

	constructor(reader) {
		this.#reader = reader;
	}

	async next() {
		for (;;) {
			const end = this.#buffer.indexOf("\r\n");

			if (end >= 0) {
				const found = this.#buffer.slice(0, end);
				this.#buffer = this.#buffer.slice(end + 2);

				return found;
			}

			const { value, done } = await this.#reader.read();

			if (done) return null;

			this.#buffer += value;
		}
	}
}

/// A local SMTP sink: the control plane's mail, kept in this process. It is
/// never a real address, and the server only ever talks to loopback.
export class Inbox {
	messages = [];
	#listener;
	#open = new Set();

	static start() {
		const inbox = new Inbox();
		inbox.#listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
		inbox.port = inbox.#listener.addr.port;
		inbox.#serve();

		return inbox;
	}

	async #serve() {
		for await (const connection of this.#listener) {
			this.#open.add(connection);
			this.#handle(connection)
				.catch((error) => {
					step(`inbox connection failed: ${error.message}`);
					closeConnection(connection);
				})
				.finally(() => this.#open.delete(connection));
		}
	}

	async #handle(connection) {
		const reader = new LineReader(
			connection.readable.pipeThrough(new TextDecoderStream()).getReader(),
		);
		const writer = connection.writable.getWriter();
		const encoder = new TextEncoder();
		const state = {
			reader,
			writer,
			encoder,
			from: "",
			to: "",
			data: "",
			readingData: false,
			send: (line) => writeLine(writer, encoder, line),
		};
		await state.send("220 localhost ESMTP");

		try {
			await this.#converse(state);
		} finally {
			await closeWriter(writer);
			closeConnection(connection);
		}
	}

	async #converse(state) {
		for (;;) {
			const text = await state.reader.next();

			if (text === null) return;

			const keepGoing = await this.#receive(state, text);

			if (!keepGoing) return;
		}
	}

	async #receive(state, text) {
		if (state.readingData) return this.#receiveData(state, text);

		return this.#receiveCommand(state, text);
	}

	async #receiveData(state, text) {
		if (text !== ".") {
			state.data += `${text}\r\n`;

			return true;
		}

		state.readingData = false;
		this.messages.push({
			from: state.from,
			to: state.to,
			raw: state.data,
			code: codeIn(state.data),
		});
		state.data = "";
		await state.send("250 2.0.0 queued");

		return true;
	}

	async #receiveCommand(state, text) {
		const upper = text.toUpperCase();

		if (upper.startsWith("EHLO") || upper.startsWith("HELO")) {
			await writeRaw(
				state.writer,
				state.encoder,
				"250-localhost\r\n250-8BITMIME\r\n250 SIZE 10485760\r\n",
			);

			return true;
		}

		if (upper.startsWith("MAIL FROM:")) {
			state.from = text.slice("MAIL FROM:".length).trim();
			await state.send("250 2.1.0 ok");

			return true;
		}

		if (upper.startsWith("RCPT TO:")) {
			state.to = text.slice("RCPT TO:".length).trim().replace(/^<|>$/g, "");
			await state.send("250 2.1.5 ok");

			return true;
		}

		if (upper === "DATA") {
			state.readingData = true;
			await state.send("354 end with <CRLF>.<CRLF>");

			return true;
		}

		if (upper === "QUIT") {
			await state.send("221 2.0.0 bye");

			return false;
		}

		await state.send("250 2.0.0 ok");

		return true;
	}

	/// Waits for the sign-in mail to `address` and returns its code.
	async codeFor(address, timeout = SIGN_IN_MAIL_TIMEOUT_MS) {
		const deadline = Date.now() + timeout;

		while (Date.now() < deadline) {
			// The newest mail: an earlier code stops working when a later one
			// is sent.
			const message = this.messages.findLast((mail) =>
				mail.to === address && mail.code
			);

			if (message) return message.code;

			await sleep(MAIL_POLL_INTERVAL_MS);
		}

		throw new Error(
			`no sign-in mail reached ${address}; the control plane sent ${this.messages.length} message(s)`,
		);
	}

	close() {
		try {
			this.#listener.close();
		} catch (error) {
			if (!(error instanceof Deno.errors.BadResource)) {
				step(`closing the mail sink failed: ${error.message}`);
			}
		}

		for (const connection of this.#open) {
			closeConnection(connection);
		}
	}
}

/// A self-signed certificate for 127.0.0.1. Chrome is told to ignore it; the
/// test origin is loopback and disposable.
export async function certificate(directory) {
	const config = `${directory}/openssl.cnf`;
	await Deno.writeTextFile(
		config,
		[
			"[req]",
			"distinguished_name = dn",
			"x509_extensions = v3",
			"prompt = no",
			"[dn]",
			"CN = localhost",
			"[v3]",
			"subjectAltName = DNS:localhost,IP:127.0.0.1",
			"basicConstraints = CA:TRUE",
			"",
		].join("\n"),
	);
	const key = `${directory}/key.pem`;
	const cert = `${directory}/cert.pem`;
	const made = await run("openssl", [
		"req",
		"-x509",
		"-newkey",
		"rsa:2048",
		"-nodes",
		"-keyout",
		key,
		"-out",
		cert,
		"-days",
		"1",
		"-config",
		config,
	]);
	assert(made.success, `openssl could not make a certificate: ${made.stderr}`);

	return {
		cert: await Deno.readTextFile(cert),
		key: await Deno.readTextFile(key),
	};
}

async function tunnel(browser, upstream) {
	try {
		await browser.handshake();
	} catch (error) {
		if (!(error instanceof Deno.errors.BadResource)) {
			step(`TLS handshake failed: ${error.message}`);
		}

		closeConnection(browser);

		return null;
	}

	try {
		return await Deno.connect({ hostname: "127.0.0.1", port: upstream });
	} catch (error) {
		step(`connecting to the control plane failed: ${error.message}`);
		closeConnection(browser);

		return null;
	}
}

async function relay(source, target, fail) {
	try {
		await source.pipeTo(target);
	} catch (error) {
		fail(error);
	}
}

async function proxyConnection(browser, upstream, open) {
	const control = await tunnel(browser, upstream);

	if (!control) return;

	open.add(browser);
	open.add(control);
	const done = () => {
		open.delete(browser);
		open.delete(control);
	};
	const fail = (error) => {
		step(`proxy stream ended: ${error.message}`);
		done();
	};
	void relay(browser.readable, control.writable, fail).finally(done);

	void relay(control.readable, browser.writable, fail).finally(done);
}

/// Terminates TLS for the browser and forwards the plaintext stream to the
/// control plane unchanged, so its `Host` header is the origin the console
/// signed its cookies for. `Deno.serveTls` would rewrite `Host` to the
/// upstream address.
export function tlsProxy(cert, key, upstream) {
	const listener = Deno.listenTls({
		hostname: "127.0.0.1",
		port: 0,
		cert,
		key,
	});
	const open = new Set();
	void (async () => {
		for await (const browser of listener) {
			// `listenTls` hands over the connection before the TLS
			// handshake; read only after it completes.
			await proxyConnection(browser, upstream, open);
		}
	})();

	return {
		port: listener.addr.port,
		close() {
			listener.close();

			for (const connection of open) {
				closeConnection(connection);
			}
		},
	};
}

/// The environment the server reads, as the image's own entrypoint does.
export function environment({ origin, bind, database, catalogue, site, smtp }) {
	return {
		LEPTOSKIT_CLOUD_DATABASE_URL: `sqlite://${database}`,
		LEPTOSKIT_CLOUD_ORIGIN: origin,
		LEPTOSKIT_CLOUD_AUTH_KEYS: AUTH_KEYS,
		LEPTOSKIT_CLOUD_VAULT_KEYS: VAULT_KEYS,
		LEPTOSKIT_CLOUD_SMTP_URL: `smtp://127.0.0.1:${smtp}`,
		LEPTOSKIT_CLOUD_MAIL_FROM: "LeptosKit Cloud <cloud@example.test>",
		LEPTOSKIT_CLOUD_BIND: bind,
		LEPTOSKIT_CLOUD_APPS_DOMAIN: "apps.example.test",
		LEPTOSKIT_CLOUD_REGISTRY: "registry.example.test/leptoskit",
		LEPTOSKIT_CLOUD_PRICE_CATALOGUE: catalogue,
		// Never contacted: nothing here uploads, and nothing expires.
		LEPTOSKIT_CLOUD_S3_ENDPOINT: "http://127.0.0.1:9",
		// An address, not a bucket's own hostname.
		LEPTOSKIT_CLOUD_S3_PATH_STYLE: "true",
		LEPTOSKIT_CLOUD_S3_SOURCES_BUCKET: "sources",
		LEPTOSKIT_CLOUD_S3_LOGS_BUCKET: "logs",
		LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID: "AKIDEXAMPLE",
		LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY: "test-secret",
		LEPTOSKIT_CLOUD_DB_MAX_CONNECTIONS: "2",
		...(site ? { LEPTOSKIT_CLOUD_SITE: site } : {}),
	};
}

async function ready(port) {
	try {
		const response = await fetch(`http://127.0.0.1:${port}/readyz`, {
			signal: AbortSignal.timeout(HTTP_TIMEOUT_MS),
		});

		return response.ok;
	} catch (error) {
		if (error instanceof TypeError || error instanceof DOMException) {
			return false;
		}

		throw error;
	}
}

export async function waitReady(port, logs, timeout = READY_TIMEOUT_MS) {
	const deadline = Date.now() + timeout;

	while (Date.now() < deadline) {
		const ok = await ready(port);

		if (ok) return;

		await sleep(READY_POLL_INTERVAL_MS);
	}

	throw new Error(
		`the control plane never answered /readyz on 127.0.0.1:${port}; its output:\n${await logs()}`,
	);
}

async function pageProbe(page, expression) {
	try {
		return {
			value: await page.evaluate(`(() => (${expression}))()`),
			error: "",
		};
	} catch (error) {
		return { value: null, error: error.message };
	}
}

/// Waits, across a page that may navigate, until `expression` is truthy.
export async function waitInPage(
	page,
	expression,
	description,
	timeout = PAGE_TIMEOUT_MS,
) {
	const deadline = Date.now() + timeout;
	let last = "";

	while (Date.now() < deadline) {
		const probe = await pageProbe(page, expression);

		if (probe.value) return probe.value;

		if (probe.error) last = probe.error;

		await sleep(PAGE_POLL_INTERVAL_MS);
	}

	const shown = await page.evaluate(
		"`${location.href}\\n${document.body?.innerText?.slice(0, 2000) ?? ''}`",
	).catch((error) => `(the page could not be read: ${error.message})`);

	throw new Error(
		`timed out waiting for ${description}${
			last ? ` (${last})` : ""
		}\nthe page shows:\n${shown}`,
	);
}

/// Waits until the page has loaded the console's Wasm and its hydration
/// listeners, so an interaction cannot hit an inert server-rendered control.
export async function waitHydrated(page) {
	await waitInPage(
		page,
		"window.__leptoskit_console_wasm === true",
		"the console's Wasm to hydrate",
	);
	await page.evaluate("new Promise((resolve) => setTimeout(resolve, 0))");
}

/// Waits until the page has had no request open for `QUIET_MS`, so an answer that starts another request is covered too.
export async function waitForQuiet(page, requests) {
	// The queries start just after hydration; give them time to.
	await sleep(QUIET_MS);

	const deadline = Date.now() + PAGE_TIMEOUT_MS;

	while (Date.now() < deadline) {
		// A round trip, so events Chrome already sent are counted.
		await page.evaluate("0");

		const quiet = Date.now() - requests.changed >= QUIET_MS;

		if (quiet && requests.pending.size === 0) return;

		await sleep(PAGE_POLL_INTERVAL_MS);
	}

	throw new Error(
		`the page still had ${requests.pending.size} request(s) open after ${PAGE_TIMEOUT_MS} ms`,
	);
}

/// Presses the visible control whose text is exactly `label`. A button that
/// never responds is the symptom of a page that never hydrated.
export async function clickText(page, label, { last = false } = {}) {
	await waitHydrated(page);
	await page.until(
		`() => {
			const controls = [...document.querySelectorAll("button, a, [role=button]")]
				.filter((element) =>
					element.textContent.replaceAll("\\u00a0", " ").trim() === ${
			JSON.stringify(label)
		} &&
					element.getBoundingClientRect().width > 0
				);
			const control = controls${last ? "[controls.length - 1]" : "[0]"};
			if (!control) return false;
			control.setAttribute("data-browser-test-control", "1");
			control.scrollIntoView({ block: "center", behavior: "instant" });
			return true;
		}`,
		`a visible control labelled ${label}`,
	);
	await page.click('[data-browser-test-control="1"]');
	await page.evaluate(
		`document.querySelector('[data-browser-test-control="1"]')?.removeAttribute("data-browser-test-control")`,
	);
}

/// Fills `selector` with `text`, clearing what it held first. The `input`
/// event keeps the app's signal in step with the DOM, as typing does.
export async function fill(page, selector, text) {
	await waitHydrated(page);
	await page.click(selector);
	await page.evaluate(`(() => {
		const input = document.querySelector(${JSON.stringify(selector)});
		input.focus();
		const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
		set.call(input, "");
		input.dispatchEvent(new Event("input", { bubbles: true }));
	})()`);

	if (text) await page.send("Input.insertText", { text });
}

/// Waits for `text` to be visible anywhere on the page.
export async function waitForText(
	page,
	text,
	description,
	timeout = PAGE_TIMEOUT_MS,
) {
	await waitInPage(
		page,
		`${WORDS}.includes(${JSON.stringify(text)})`,
		description,
		timeout,
	);
}

async function pollCheck(check) {
	try {
		const value = await check();

		return value ? { value } : { error: JSON.stringify(value) };
	} catch (error) {
		return { error: error.message };
	}
}

/// Polls `check` outside the page, across navigations, until it returns a
/// truthy value.
export async function eventually(
	check,
	description,
	timeout = EVENTUALLY_TIMEOUT_MS,
	interval = EVENTUALLY_INTERVAL_MS,
) {
	const deadline = Date.now() + timeout;
	let last = "";

	while (Date.now() < deadline) {
		const probe = await pollCheck(check);

		if ("value" in probe) return probe.value;

		last = probe.error;

		await sleep(interval);
	}

	throw new Error(
		`timed out waiting for ${description}${last ? ` (last: ${last})` : ""}`,
	);
}

/// Signs in over HTTP and puts the session in Chrome, to isolate `/device`
/// from the sign-in sheet while diagnosing a package.
export async function signInOverHttp(page, origin, upstream, inbox) {
	const web = `http://127.0.0.1:${upstream}`;
	const headers = {
		"content-type": "application/json",
		origin,
	};
	const sent = await fetch(`${web}/auth/email/send`, {
		method: "POST",
		headers,
		body: JSON.stringify({ email: EMAIL }),
	});
	assert(sent.ok, `the email code was not sent: ${sent.status}`);

	const code = await inbox.codeFor(EMAIL);
	const verified = await fetch(`${web}/auth/email/verify`, {
		method: "POST",
		headers,
		body: JSON.stringify({ email: EMAIL, code }),
		redirect: "manual",
	});
	assert(verified.ok, `the emailed code was not accepted: ${verified.status}`);

	const cookie = verified.headers.get("set-cookie");
	assert(cookie, "sign-in answered no session cookie");

	const [name, value] = cookie.split(";")[0].split("=");
	const set = await page.send("Network.setCookie", {
		name,
		value,
		url: `${origin}/`,
		path: "/",
		secure: true,
		httpOnly: true,
		sameSite: "Lax",
	});
	assert(set.success, `Chrome refused the session cookie: ${set.reason}`);
}

/// A terminal's sign-in, made the way `lk cloud login` makes it: the code a
/// person types, and the device code only the terminal holds.
export async function deviceAuthorization(origin, upstream) {
	const web = `http://127.0.0.1:${upstream}`;
	const discovered = await (await fetch(`${web}/.well-known/leptoskit-cloud`))
		.json();
	const started = await fetch(`${web}/oauth/device_authorization`, {
		method: "POST",
		headers: {
			"content-type": "application/x-www-form-urlencoded",
			origin,
		},
		body: new URLSearchParams({
			client_id: discovered.cli_client_id,
			scope: discovered.scope,
		}),
	});
	assert(started.ok, `the device flow did not start: ${started.status}`);

	const answer = await started.json();
	assert(
		answer.user_code && answer.device_code,
		`the device flow returned no codes: ${answer}`,
	);

	return {
		web,
		clientId: discovered.cli_client_id,
		userCode: answer.user_code,
		deviceCode: answer.device_code,
	};
}

/// The terminal exchanging its device code, as `lk cloud login` polls it.
export async function deviceToken(flow) {
	const response = await fetch(`${flow.web}/oauth/token`, {
		method: "POST",
		headers: {
			"content-type": "application/x-www-form-urlencoded",
		},
		body: new URLSearchParams({
			grant_type: "urn:ietf:params:oauth:grant-type:device_code",
			device_code: flow.deviceCode,
			client_id: flow.clientId,
		}),
	});
	const body = await response.json().catch((error) => {
		step(`the token endpoint answered no JSON: ${error.message}`);

		return {};
	});

	return { status: response.status, body };
}

/// Fails unless the terminal is still waiting for the person's approval.
export async function terminalWaits(flow, when) {
	const pending = await deviceToken(flow);
	assert(
		pending.status === HTTP_BAD_REQUEST &&
			pending.body.error === "authorization_pending",
		`${when}, the terminal should wait for approval, but the token endpoint answered ${pending.status} ${
			JSON.stringify(pending.body)
		}`,
	);
}

/// Fails unless the terminal's token arrives once the person has approved.
export async function terminalSignedIn(flow, when) {
	// The device interval is five seconds: a faster poll is told to slow
	// down and pushes the next poll further out.
	await sleep(DEVICE_POLL_DELAY_MS);
	const issued = await eventually(
		async () => {
			const token = await deviceToken(flow);

			return token.status === HTTP_OK && token.body.access_token ? token : null;
		},
		`${when}, the terminal's token after approval`,
		DEVICE_TOKEN_TIMEOUT_MS,
		DEVICE_TOKEN_INTERVAL_MS,
	);
	assert(issued.body.access_token, `${when}: no access token was issued`);
}

export function freePort() {
	const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
	const port = listener.addr.port;
	listener.close();

	return port;
}

export async function run(command, args, options = {}) {
	const output = await new Deno.Command(command, {
		args,
		...options,
		stdin: "null",
		stdout: "piped",
		stderr: "piped",
	}).output();

	return {
		success: output.success,
		stdout: new TextDecoder().decode(output.stdout),
		stderr: new TextDecoder().decode(output.stderr),
	};
}
