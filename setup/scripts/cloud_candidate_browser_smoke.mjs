// Loopback browser smoke for an immutable LeptosKit Cloud control image.
//
// Used by `setup/scripts/cloud_candidate_browser_smoke.sh` whenever the full
// `crates/leptoskit_cloud_app/tests/console_image_browser.mjs` journey is not
// yet present in the checkout. Nothing touches production: the container runs
// against a temporary SQLite file on loopback with synthetic test-only keys
// and is torn down unconditionally when the test ends.

import {
	assert,
	launch,
	Page,
	removeProfile,
} from "../../crates/leptoskit_app/tests/browser.mjs";

const IMAGE = Deno.env.get("LEPTOSKIT_CLOUD_CONTROL_IMAGE");
const AUTH_KEYS = "k1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const VAULT_KEYS = "v1:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBA";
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

async function waitReady(port, containerName, timeout = 90_000) {
	const deadline = Date.now() + timeout;
	while (Date.now() < deadline) {
		try {
			const response = await fetch(`http://127.0.0.1:${port}/readyz`, {
				signal: AbortSignal.timeout(1_000),
			});
			if (response.ok) return;
		} catch {
			// Container not listening yet.
		}
		await sleep(250);
	}
	const logs = await run("docker", ["logs", containerName]);
	throw new Error(
		`control image never answered /readyz on 127.0.0.1:${port}:\n${logs.stdout}\n${logs.stderr}`,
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

	const port = freePort();
	const origin = `http://127.0.0.1:${port}`;
	const containerName = `lk-cloud-smoke-${crypto.randomUUID().slice(0, 12)}`;
	const env = {
		LEPTOSKIT_CLOUD_DATABASE_URL: "sqlite:///data/control.sqlite?mode=rwc",
		LEPTOSKIT_CLOUD_ORIGIN: origin,
		LEPTOSKIT_CLOUD_AUTH_KEYS: AUTH_KEYS,
		LEPTOSKIT_CLOUD_VAULT_KEYS: VAULT_KEYS,
		LEPTOSKIT_CLOUD_SMTP_URL: "smtp://127.0.0.1:9",
		LEPTOSKIT_CLOUD_MAIL_FROM: "LeptosKit Cloud <cloud@example.test>",
		LEPTOSKIT_CLOUD_BIND: `127.0.0.1:${port}`,
		LEPTOSKIT_CLOUD_APPS_DOMAIN: "apps.example.test",
		LEPTOSKIT_CLOUD_REGISTRY: "registry.example.test/leptoskit",
		LEPTOSKIT_CLOUD_PRICE_CATALOGUE: CATALOGUE,
		LEPTOSKIT_CLOUD_S3_ENDPOINT: "http://127.0.0.1:9",
		LEPTOSKIT_CLOUD_S3_PATH_STYLE: "true",
		LEPTOSKIT_CLOUD_S3_SOURCES_BUCKET: "sources",
		LEPTOSKIT_CLOUD_S3_LOGS_BUCKET: "logs",
		LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID: "AKIDEXAMPLE",
		LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY: "test-secret",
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
			`control migrate failed:\n${migrate.stdout}\n${migrate.stderr}`,
		);

		const started = await run("docker", [
			"run",
			"-d",
			"--rm",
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
			`control serve failed to start:\n${started.stdout}\n${started.stderr}`,
		);

		await waitReady(port, containerName);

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

		const failedResponses = [];
		const pageErrors = [];
		page.on("Network.responseReceived", ({ response }) => {
			if (response.status >= 400) {
				failedResponses.push(`${response.status} ${response.url}`);
			}
		});
		page.on("Runtime.exceptionThrown", ({ exceptionDetails }) => {
			pageErrors.push(
				exceptionDetails.exception?.description ?? exceptionDetails.text,
			);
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
		await page.until(
			`() => document.body.innerText.includes("That doesn't look like an email address.")`,
			"hydrated invalid-email validation message",
			15_000,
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
