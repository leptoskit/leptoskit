// Loopback browser smoke for an immutable LeptosKit Cloud control image.
//
// Used by `setup/scripts/cloud_candidate_browser_smoke.sh` whenever the full
// `crates/leptoskit_cloud_app/tests/console_image_browser.mjs` journey is not
// yet present in the checkout. Nothing touches production: the container runs
// in production mode against a temporary SQLite file on loopback with
// synthetic test-only keys and is torn down unconditionally when the test
// ends. The server's logical origin is HTTPS, while its real networking stays
// on HTTP loopback.

import {
	assert,
	launch,
	Page,
	removeProfile,
} from "../../crates/leptoskit_app/tests/browser.mjs";

const IMAGE = Deno.env.get("LEPTOSKIT_CLOUD_CONTROL_IMAGE");
const LOGICAL_ORIGIN = "https://cloud.example.test";
const DATA_DIR = "/data";
const AUTH_KEYS = "k1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const VAULT_KEYS = "v1:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBA";
const S3_ACCESS_KEY_ID = "AKIDEXAMPLE";
const S3_SECRET_ACCESS_KEY = "test-secret";
const CATALOGUE = JSON.stringify({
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
const MAX_DIAGNOSTIC_CHARS = 4000;
const SECRET_DIAGNOSTIC_VALUES = [
	AUTH_KEYS,
	VAULT_KEYS,
	AUTH_KEYS.slice(AUTH_KEYS.indexOf(":") + 1),
	VAULT_KEYS.slice(VAULT_KEYS.indexOf(":") + 1),
	S3_ACCESS_KEY_ID,
	S3_SECRET_ACCESS_KEY,
];

const PKG = "/_leptoskit/pkg/leptoskit_cloud_app";
const WASM_PROBE = `(() => {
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

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function freePort() {
	const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
	const port = listener.addr.port;
	listener.close();

	return port;
}

async function run(command, args) {
	const output = await new Deno.Command(command, {
		args,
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

function boundedSafeDiagnostic(text) {
	let safe = text;
	for (const secret of SECRET_DIAGNOSTIC_VALUES) {
		safe = safe.split(secret).join("[redacted]");
	}
	if (safe.length > MAX_DIAGNOSTIC_CHARS) {
		const omitted = safe.length - MAX_DIAGNOSTIC_CHARS;
		safe = `[truncated ${omitted} chars]\n${safe.slice(-MAX_DIAGNOSTIC_CHARS)}`;
	}
	return safe;
}

function combinedOutput(result) {
	return [result.stdout, result.stderr]
		.filter((part) => part.trim() !== "")
		.join("\n")
		.trim();
}

async function containerLogTail(containerName) {
	const logs = await run("docker", [
		"logs",
		"--tail",
		"80",
		containerName,
	]);
	return boundedSafeDiagnostic(combinedOutput(logs));
}

async function containerRunning(containerName) {
	const inspected = await run("docker", [
		"inspect",
		"--format",
		"{{.State.Status}} {{.State.ExitCode}}",
		containerName,
	]);
	if (!inspected.success) {
		return {
			running: false,
			status: `inspect failed: ${
				boundedSafeDiagnostic(combinedOutput(inspected))
			}`,
			exitCode: "unknown",
		};
	}
	const [status, exitCode = "unknown"] = inspected.stdout.trim().split(/\s+/);
	return { running: status === "running", status, exitCode };
}

async function waitReady(origin, containerName, timeout = 90_000) {
	const deadline = Date.now() + timeout;
	let state = { status: "unknown", exitCode: "unknown" };
	while (Date.now() < deadline) {
		state = await containerRunning(containerName);
		if (!state.running) {
			const tail = await containerLogTail(containerName);
			throw new Error(
				`control container ${containerName} stopped before ${origin}/readyz was ready (${state.status}, exit code ${state.exitCode}):\n${tail}`,
			);
		}
		try {
			const response = await fetch(`${origin}/readyz`, {
				signal: AbortSignal.timeout(1_000),
			});
			await response.text();
			if (response.ok) return;
		} catch {
			// Container not listening yet.
		}
		await sleep(250);
	}
	const tail = await containerLogTail(containerName);
	throw new Error(
		`control container never answered /readyz on ${origin} within ${timeout}ms (${state.status}, exit code ${state.exitCode}):\n${tail}`,
	);
}

Deno.test("packaged control image serves hydrated console assets in headless Chrome", async () => {
	assert(
		IMAGE && /@sha256:[a-f0-9]{64}$/.test(IMAGE),
		`LEPTOSKIT_CLOUD_CONTROL_IMAGE must name an immutable @sha256 digest, got: ${IMAGE}`,
	);

	const tempDir = await Deno.makeTempDir({ prefix: "cloud-candidate-smoke-" });
	const profile = `${tempDir}/chrome-profile`;
	const dataDir = `${tempDir}/data`;
	await Deno.mkdir(dataDir, { recursive: true });
	await Deno.chmod(dataDir, 0o777);
	const catalogueFile = `${dataDir}/catalogue.json`;
	await Deno.writeTextFile(catalogueFile, CATALOGUE);
	await Deno.chmod(catalogueFile, 0o644);

	const port = freePort();
	const origin = `http://127.0.0.1:${port}`;
	const containerName = `lk-cloud-smoke-${crypto.randomUUID().slice(0, 12)}`;
	const env = {
		LEPTOSKIT_CLOUD_DATABASE_URL: `sqlite://${DATA_DIR}/control.sqlite`,
		LEPTOSKIT_CLOUD_ORIGIN: LOGICAL_ORIGIN,
		LEPTOSKIT_CLOUD_AUTH_KEYS: AUTH_KEYS,
		LEPTOSKIT_CLOUD_VAULT_KEYS: VAULT_KEYS,
		LEPTOSKIT_CLOUD_SMTP_URL: "smtp://127.0.0.1:9",
		LEPTOSKIT_CLOUD_MAIL_FROM: "LeptosKit Cloud <cloud@example.test>",
		LEPTOSKIT_CLOUD_BIND: `127.0.0.1:${port}`,
		LEPTOSKIT_CLOUD_APPS_DOMAIN: "apps.example.test",
		LEPTOSKIT_CLOUD_REGISTRY: "registry.example.test/leptoskit",
		LEPTOSKIT_CLOUD_PRICE_CATALOGUE: `${DATA_DIR}/catalogue.json`,
		LEPTOSKIT_CLOUD_S3_ENDPOINT: "http://127.0.0.1:9",
		LEPTOSKIT_CLOUD_S3_PATH_STYLE: "true",
		LEPTOSKIT_CLOUD_S3_SOURCES_BUCKET: "sources",
		LEPTOSKIT_CLOUD_S3_LOGS_BUCKET: "logs",
		LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID: S3_ACCESS_KEY_ID,
		LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY: S3_SECRET_ACCESS_KEY,
		LEPTOSKIT_CLOUD_DB_MAX_CONNECTIONS: "2",
	};

	const envArgs = Object.entries(env).flatMap(([key, value]) => [
		"-e",
		`${key}=${value}`,
	]);

	let browser;
	let page;
	try {
		const migrate = await run("docker", [
			"run",
			"--rm",
			"--network",
			"host",
			"-v",
			`${dataDir}:/data`,
			...envArgs,
			IMAGE,
			"migrate",
		]);
		assert(
			migrate.success,
			`control migrate failed:\n${
				boundedSafeDiagnostic(combinedOutput(migrate))
			}`,
		);

		// Keep the server container until the explicit finally cleanup, so an
		// early exit still leaves its status and bounded logs available.
		const started = await run("docker", [
			"run",
			"-d",
			"--name",
			containerName,
			"--network",
			"host",
			"-v",
			`${dataDir}:/data`,
			...envArgs,
			IMAGE,
			"serve",
		]);
		assert(
			started.success,
			`control serve failed to start:\n${
				boundedSafeDiagnostic(combinedOutput(started))
			}`,
		);

		await waitReady(origin, containerName);

		// Verify packaged client loader & Wasm binary directly.
		const jsResp = await fetch(`${origin}${PKG}.js`);
		assert(
			jsResp.ok,
			`expected 200 for ${PKG}.js, got ${jsResp.status}`,
		);
		const jsBody = await jsResp.text();
		assert(
			jsBody.length > 0 && jsBody.includes("export"),
			`${PKG}.js is empty or not an ES module`,
		);

		const wasmResp = await fetch(`${origin}${PKG}_bg.wasm`);
		assert(
			wasmResp.ok,
			`expected 200 for ${PKG}_bg.wasm, got ${wasmResp.status}`,
		);
		const wasmBytes = new Uint8Array(await wasmResp.arrayBuffer());
		assert(
			wasmBytes.length >= 4 &&
				wasmBytes[0] === 0x00 &&
				wasmBytes[1] === 0x61 &&
				wasmBytes[2] === 0x73 &&
				wasmBytes[3] === 0x6d,
			`${PKG}_bg.wasm did not start with WebAssembly magic header`,
		);

		// Drive headless Chrome to confirm SSR, Wasm hydration, zero asset/page
		// errors, and interactive client-side validation on the sign-in sheet.
		browser = await launch(profile);
		page = await Page.connect(browser.endpoint);
		await page.send("Page.enable");
		await page.send("Network.enable");
		await page.send("Runtime.enable");
		await page.send("Page.addScriptToEvaluateOnNewDocument", {
			source: WASM_PROBE,
		});

		const LIVE_EVENTS_URL = `${origin}/live/events`;
		const LIVE_FRAMES_PREFIX = `${origin}/live/frames?`;
		const failedResponses = [];
		const pageErrors = [];
		const interceptionErrors = [];
		const liveEventsStatuses = [];
		const liveFramesStatuses = [];
		const requestMethods = new Map();
		page.on("Network.requestWillBeSent", ({ requestId, request }) => {
			requestMethods.set(requestId, request.method);
		});
		page.on("Network.responseReceived", ({ requestId, response }) => {
			const method = requestMethods.get(requestId);
			requestMethods.delete(requestId);
			if (method === "GET" && response.url === LIVE_EVENTS_URL) {
				liveEventsStatuses.push(response.status);
			}
			if (method === "POST" && response.url.startsWith(LIVE_FRAMES_PREFIX)) {
				liveFramesStatuses.push(response.status);
			}
			if (response.status >= 400) {
				failedResponses.push(`${response.status} ${response.url}`);
			}
		});
		page.on("Runtime.exceptionThrown", ({ exceptionDetails }) => {
			pageErrors.push(
				exceptionDetails.exception?.description ?? exceptionDetails.text,
			);
		});
		await page.send("Fetch.enable", {
			patterns: [{
				urlPattern: `${origin}/live/frames\\?*`,
				requestStage: "Request",
			}],
		});
		page.on("Fetch.requestPaused", async (params) => {
			const requestId = params?.requestId;
			const request = params?.request;
			try {
				if (!requestId || !request?.url || !request?.method) {
					throw new Error("paused request is missing request fields");
				}
				const headers = Object.entries(request.headers ?? {});
				const origins = headers.filter(([name]) =>
					name.toLowerCase() === "origin"
				);
				if (
					request.method !== "POST" ||
					!request.url.startsWith(LIVE_FRAMES_PREFIX) ||
					origins.length !== 1 ||
					origins[0][1] !== origin
				) {
					throw new Error(
						`unexpected paused request ${request.method} ${request.url} with Origin ${
							JSON.stringify(origins.map(([, value]) => value))
						}`,
					);
				}
				await page.send("Fetch.continueRequest", {
					requestId,
					headers: headers.map(([name, value]) => ({
						name,
						value: name.toLowerCase() === "origin" ? LOGICAL_ORIGIN : value,
					})),
				});
			} catch (error) {
				interceptionErrors.push(
					error instanceof Error ? error.message : String(error),
				);
				if (requestId) {
					await page.send("Fetch.continueRequest", { requestId }).catch(
						(continueError) => {
							interceptionErrors.push(
								continueError instanceof Error
									? continueError.message
									: String(continueError),
							);
						},
					);
				}
			}
		});

		await page.send("Page.navigate", { url: `${origin}/sign-in` });
		await page.until(
			`() => globalThis.__leptoskit_console_wasm === true && Boolean(document.querySelector("#sign-in-email"))`,
			"console Wasm hydration and #sign-in-email render",
			30_000,
		);

		// Confirm client-side hydration responds to input + submit without any
		// network mutation (invalid email triggers local validation message).
		await page.click("#sign-in-email");
		await page.send("Input.insertText", { text: "not-an-email" });
		await page.until(
			`() => {
				const btn = [...document.querySelectorAll("button")].find((el) =>
					el.textContent.trim() === "Email me a code" &&
					el.getBoundingClientRect().width > 0
				);
				if (!btn) return false;
				btn.setAttribute("data-smoke-btn", "1");
				return true;
			}`,
			"sign-in submit button",
		);
		await page.click('[data-smoke-btn="1"]');
		// The console keeps a sentence's last words together with a no-break
		// space, which reads as any other space here.
		await page.until(
			`() => document.body.innerText.replace(/\\s+/g, " ").includes("That doesn't look like an email address.")`,
			"hydrated invalid-email validation message",
			15_000,
		);

		// Wait for the live transport's actual responses before checking for
		// HTTP errors, so the smoke can't finish before the frames POST is
		// observed. The event stream never finishes its body; only the
		// response status is observed.
		const liveDeadline = Date.now() + 15_000;
		while (
			liveEventsStatuses.length === 0 || liveFramesStatuses.length === 0
		) {
			assert(
				Date.now() < liveDeadline,
				`timed out waiting for live responses (events: ${
					JSON.stringify(liveEventsStatuses)
				}, frames: ${
					JSON.stringify(liveFramesStatuses)
				}, interception errors: ${
					JSON.stringify(interceptionErrors)
				}, failed responses: ${JSON.stringify(failedResponses)})`,
			);
			await sleep(50);
		}

		assert(
			interceptionErrors.length === 0,
			`live frames interception errors: ${interceptionErrors.join("; ")}`,
		);
		assert(
			liveEventsStatuses.every((status) => status === 200),
			`expected 200 for GET ${LIVE_EVENTS_URL} stream, got ${
				JSON.stringify(liveEventsStatuses)
			}`,
		);
		assert(
			liveFramesStatuses.every((status) => status === 202),
			`expected 202 for POST ${LIVE_FRAMES_PREFIX}*, got ${
				JSON.stringify(liveFramesStatuses)
			}`,
		);

		assert(
			failedResponses.length === 0,
			`unexpected HTTP errors during console smoke: ${
				failedResponses.join(", ")
			}`,
		);
		assert(
			pageErrors.length === 0,
			`unexpected JS/Wasm errors during console smoke: ${
				pageErrors.join("; ")
			}`,
		);
	} finally {
		if (page) await page.close().catch(() => {});
		if (browser) {
			try {
				browser.process.kill("SIGTERM");
			} catch {
				// Already exited.
			}
			await browser.process.status.catch(() => {});
		}
		await run("docker", ["rm", "-f", containerName]).catch(() => {});
		await removeProfile(profile).catch(() => {});
		await Deno.remove(tempDir, { recursive: true }).catch(() => {});
	}
});
