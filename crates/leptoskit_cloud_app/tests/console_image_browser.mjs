// The packaged control image's console, in headless Chrome: a disposable
// control plane starts with local mail and a temporary SQLite database, and
// a synthetic person journeys through the console the way a reader does.
// Sign in through the sheet, with a wrong address and a wrong code on the
// way. Recover and reach `/device`. A wrong terminal code expires and a
// right one asks for explicit approval, which the terminal's own token
// exchange must wait for. Projects opens the organisation. A starter project
// is created, its card turns, its page and environment open, and a reload
// keeps the session. Sign out returns to a signed-out console, and a direct
// `/device?user_code=…` link still asks before it approves.
//
// The console's packaged Wasm also has to be the `wasm-bindgen --target web`
// output: a raw `leptoskit_cloud_app.wasm` (what the image copied before the
// packaging fix) answers 404 for `leptoskit_cloud_app.js` and
// `leptoskit_cloud_app_bg.wasm`, the page never hydrates, and every control
// above is inert.
//
// Nothing here reaches production: mail is a sink in this process, the
// database is removed when the test ends, and the control plane listens only
// on loopback. No credential is real and no deployment is made.
//
// Against the published image on Linux, set LEPTOSKIT_CLOUD_CONTROL_IMAGE to
// the digest-pinned control image (or a local image's `sha256:` ID) and run this file with deno test and the
// env, read, net, run, and write permissions. The image needs host networking
// so it can reach this process's mail sink. For a local build, set
// LEPTOSKIT_CLOUD_CONTROL_BIN and LEPTOSKIT_CLOUD_SITE instead.
//
// `LEPTOSKIT_CLOUD_SIGN_IN=api` makes the session over HTTP and sets its
// cookie before the browser opens `/device`. It exists to isolate a broken
// `/device` Continue from a broken sign-in sheet while diagnosing a failed
// package. The default `ui` signs in through the page, as a person does.
//
// `CHROME` names the browser executable. See
// `crates/leptoskit_app/tests/browser.mjs`.

import {
	assert,
	launch,
	Page,
	removeProfile,
} from "../../leptoskit_app/tests/browser.mjs";
import {
	assertDelivered,
	CATALOGUE,
	certificate,
	clickText,
	deviceAuthorization,
	EMAIL,
	environment,
	eventually,
	fill,
	freePort,
} from "./console_image_harness.mjs";
import {
	HTTP_BAD_REQUEST,
	HTTP_NOT_FOUND,
	HTTP_OK,
	HTTP_UNAUTHORIZED,
	Inbox,
	run,
	signInOverHttp,
	sleep,
	step,
} from "./console_image_harness.mjs";
import {
	terminalSignedIn,
	terminalWaits,
	tlsProxy,
	waitForQuiet,
	waitForText,
	waitHydrated,
	waitInPage,
	waitReady,
	WASM_PROBE,
	WORDS,
} from "./console_image_harness.mjs";

const IMAGE = Deno.env.get("LEPTOSKIT_CLOUD_CONTROL_IMAGE");
const BINARY = Deno.env.get("LEPTOSKIT_CLOUD_CONTROL_BIN");
const SITE = Deno.env.get("LEPTOSKIT_CLOUD_SITE");
const SIGN_IN = Deno.env.get("LEPTOSKIT_CLOUD_SIGN_IN") ?? "ui";

const LOAD_TIMEOUT_MS = 30_000;
/// A registry digest, or the ID of an image built on this machine: either
/// names one image for good.
const IMAGE_DIGEST = /^([^\s@]+@)?sha256:[a-f0-9]{64}$/;

/// The console's client as the shell loader names it
/// (`crates/leptoskit_web/src/html.rs`).
const PKG = "/_leptoskit/pkg/leptoskit_cloud_app";
const REQUIRED_ASSETS = [`${PKG}.js`, `${PKG}_bg.wasm`];

/// The answers to the deliberately wrong codes. Each is asserted through the
/// sheet's visible error, so they are not package failures.
const EXPECTED_FAILURES = new Set([
	`${HTTP_BAD_REQUEST} /auth/email/verify`,
	`${HTTP_NOT_FOUND} /oauth/device`,
]);

/// A signed-out visit asks who is signed in and is told no one, quietly
/// (`Console::new`). Whether it asks at all depends on how long the page took
/// to go live, so only this request, sent while signed out, may answer 401.
const WHO_AM_I = "/rpc/whoami";

const WRONG_CODE_STATUS = new RegExp(`(${HTTP_BAD_REQUEST}|${HTTP_NOT_FOUND})`);

/// The approval sheet, and the code it shows.
const APPROVAL_SHEET = `(() => {
	if (location.pathname !== "/device") return null;
	if (!new URLSearchParams(location.search).has("user_code")) return null;
	if (!${WORDS}.includes("Does your terminal show this code?")) return null;
	if (!${WORDS}.includes("Approve this terminal")) return null;
	return document.querySelector("[data-testid=device-code]")?.textContent ?? "";
})()`;

/// The time left before another emailed code can be sent, such as `0:24`.
const TIME_LEFT =
	`(${WORDS}.match(/You can send a new one in\\s+(\\d+:\\d\\d)/)?.[1] ?? null)`;

/// Whether a page error is the browser reporting one of those wrong-code
/// answers rather than a failure of the package.
function expectedPageError(error) {
	return WRONG_CODE_STATUS.test(error) &&
		(error.includes("/auth/email/verify") ||
			error.includes("/oauth/device"));
}

function validateConfiguration() {
	assert(
		IMAGE || BINARY,
		"set LEPTOSKIT_CLOUD_CONTROL_IMAGE (or LEPTOSKIT_CLOUD_CONTROL_BIN with LEPTOSKIT_CLOUD_SITE) to the packaged console",
	);
	assert(
		!BINARY || SITE,
		"set LEPTOSKIT_CLOUD_SITE to the client build the binary serves",
	);
	assert(
		SIGN_IN === "ui" || SIGN_IN === "api",
		`LEPTOSKIT_CLOUD_SIGN_IN is ui or api, not ${SIGN_IN}`,
	);

	if (IMAGE) {
		assert(
			Deno.build.os === "linux",
			"the image test runs on Linux, where host networking reaches this process's mail sink; use LEPTOSKIT_CLOUD_CONTROL_BIN elsewhere",
		);
		assert(
			IMAGE_DIGEST.test(IMAGE),
			`the control image must be pinned by digest, not ${IMAGE}`,
		);
	}
}

/// Signing in through the console's sheet, with a wrong address and a wrong
/// code first: each error stays visible, and each is recovered from.
async function signInThroughSheet(page, inbox) {
	step("signing in through the sheet, first wrongly");
	await waitInPage(
		page,
		`location.pathname === "/sign-in" && document.querySelector("#sign-in-email")`,
		"the sign-in sheet",
	);
	await fill(page, "#sign-in-email", "ana");
	await clickText(page, "Email me a code");
	await waitForText(
		page,
		"That doesn't look like an email address.",
		"the invalid-address error",
	);
	await fill(page, "#sign-in-email", EMAIL);
	await clickText(page, "Email me a code");

	const code = await inbox.codeFor(EMAIL);
	await waitInPage(
		page,
		`location.pathname === "/sign-in/email" && document.querySelector("#sign-in-code")`,
		"the emailed-code sheet",
	);
	// Pressed during its wait, the button says the time left instead of
	// sending. The time has to move: a timer the page dropped leaves it still.
	await clickText(page, "Send a new code");
	const wait = await waitInPage(page, TIME_LEFT, "the time until a new code");
	await waitInPage(
		page,
		`(${TIME_LEFT} ?? ${JSON.stringify(wait)}) !== ${JSON.stringify(wait)}`,
		"the resend countdown to tick",
	);
	await fill(page, "#sign-in-code", "AAAA-AAAA");
	await clickText(page, "Continue");
	await waitForText(page, "That code didn't match", "the wrong-code error");
	await fill(page, "#sign-in-code", code);
	await clickText(page, "Continue");
	await waitInPage(
		page,
		`location.pathname === "/device" && ${WORDS}.includes("Enter the code your terminal shows.")`,
		"the device code sheet after signing in",
	);
}

/// `/device`: a wrong code expires, the right one opens the approval sheet,
/// and the terminal gets its token only after the person presses Approve.
async function deviceThroughSheet(page, flow) {
	step("entering a wrong terminal code, then the right one");
	await fill(page, "#device-code-input", "ZZZZ-ZZZZ");
	await clickText(page, "Continue");
	await waitForText(
		page,
		"This code can't be used",
		"the expired-code sheet",
	);
	await clickText(page, "Enter a different code");
	await waitInPage(
		page,
		`location.pathname === "/device" && ${WORDS}.includes("Enter the code your terminal shows.")`,
		"the device code sheet",
	);
	await fill(page, "#device-code-input", flow.userCode);
	await clickText(page, "Continue");

	const shown = await waitInPage(
		page,
		APPROVAL_SHEET,
		"the approval sheet after pressing Continue on /device",
	);
	assert(
		shown === flow.userCode,
		`the approval sheet shows ${JSON.stringify(shown)}, not ${flow.userCode}`,
	);
	await terminalWaits(flow, "before the person approves");
	await clickText(page, "Approve this terminal");
	await waitForText(
		page,
		"Your terminal is signed in",
		"the approved sheet",
	);
	await terminalSignedIn(flow, "after the person approves");
}

/// Projects opens the organisation; a starter project is made through the
/// console's own RPC, its card turns, its page and environment open, and a
/// reload keeps the session.
async function projectThroughConsole(page) {
	step("opening the organisation and a starter project");
	const href = await page.evaluate(`(() => {
		const control = [...document.querySelectorAll("a")].findLast((element) =>
			element.textContent.trim() === "Projects" &&
			element.getBoundingClientRect().width > 0
		);
		return control?.getAttribute("href") ?? null;
	})()`);
	assert(
		href && /^\/[^/]+$/.test(href),
		`the approved sheet's Projects should link the organisation: ${href}`,
	);

	const organization = href.slice(1);
	const created = await page.evaluate(`(async () => {
		const response = await fetch("/rpc/create_project", {
			method: "POST",
			headers: {
				"content-type": "application/json",
				accept: "application/json",
			},
			body: JSON.stringify({
				organization: ${JSON.stringify(organization)},
				slug: "starter",
				name: "Starter",
			}),
		});
		return { status: response.status, text: await response.text() };
	})()`);
	assert(
		created.status === HTTP_OK,
		`creating the starter project failed: ${created.status} ${created.text}`,
	);

	await clickText(page, "Projects", { last: true });
	await waitInPage(
		page,
		`location.pathname === ${
			JSON.stringify(href)
		} && document.querySelector('[data-testid="projects"]')`,
		"the organisation's projects page",
	);
	await waitForText(page, "Starter", "the starter project card");
	await waitHydrated(page);

	await page.click('[data-testid="workings-tab:project-starter"]');
	await waitForText(page, "Workings: Starter", "the project card's workings");
	await page.click('[data-testid="turn-back:project-starter"]');
	await waitInPage(
		page,
		`${WORDS}.includes("Starter") && !${WORDS}.includes("Workings: Starter")`,
		"the project card's front",
	);
	await clickText(page, "Starter");

	const projectPath = `${href}/starter`;
	await waitInPage(
		page,
		`location.pathname === ${
			JSON.stringify(projectPath)
		} && document.querySelector('[data-testid="project"]')`,
		"the project page",
	);
	// Drawn in capitals, which is how the page's visible words read.
	await waitForText(page, "ENVIRONMENTS", "the project's environments");
	await clickText(page, "production");

	const environmentPath = `${projectPath}/production`;
	await waitInPage(
		page,
		`location.pathname === ${
			JSON.stringify(environmentPath)
		} && document.querySelector('[data-testid="environment"]')`,
		"the production environment page",
	);
	await waitForText(
		page,
		"Nothing has shipped to production yet.",
		"the empty production environment",
	);
	step("reloading the signed-in page");
	const loaded = page.once("Page.loadEventFired");
	await page.send("Page.reload", { ignoreCache: true });
	await loaded;
	await waitInPage(
		page,
		`location.pathname === ${
			JSON.stringify(environmentPath)
		} && ${WORDS}.includes("Nothing has shipped to production yet.")`,
		"the environment page after reload",
	);
}

/// Sign out from the account page, and the signed-out console sends
/// `/device` back to sign-in.
async function signOutThroughConsole(page, origin, requests) {
	step("signing out");
	await page.send("Page.navigate", { url: `${origin}/account` });
	await waitInPage(
		page,
		`location.pathname === "/account" && document.querySelector('[data-testid="account"]')`,
		"the account page",
	);
	// The account page asks for private details once it is live. Ending the
	// session under one of those requests makes it answer 401.
	await waitHydrated(page);
	await waitForQuiet(page, requests);
	await clickText(page, "Sign out", { last: true });
	await waitInPage(
		page,
		`location.pathname === "/sign-in" && document.querySelector("#sign-in-email")`,
		"the sign-in sheet after signing out",
	);
	await page.send("Page.navigate", { url: `${origin}/device` });
	await waitInPage(
		page,
		`location.pathname === "/sign-in" && new URLSearchParams(location.search).get("next") === "/device"`,
		"the signed-out /device redirect",
	);
}

/// A direct `/device?user_code=…` link with a fresh session still asks for
/// approval before the terminal's token is issued.
async function directDeviceLink(
	{ page, origin, upstream, inbox, requests },
) {
	step("opening /device by its direct link with a fresh session");
	await signInOverHttp(page, origin, upstream, inbox);
	requests.signedIn = true;

	const flow = await deviceAuthorization(origin, upstream);
	await page.send("Page.navigate", {
		url: `${origin}/device?user_code=${encodeURIComponent(flow.userCode)}`,
	});

	const shown = await waitInPage(
		page,
		APPROVAL_SHEET,
		"the direct device link's approval sheet",
	);
	assert(
		shown === flow.userCode,
		`the direct link's approval sheet shows ${
			JSON.stringify(shown)
		}, not ${flow.userCode}`,
	);
	await terminalWaits(flow, "before the direct link's approval");
	await clickText(page, "Approve this terminal");
	await waitForText(
		page,
		"Your terminal is signed in",
		"the approved sheet from the direct link",
	);
	await terminalSignedIn(flow, "after the direct link's approval");
}

function captureLogs(stream, logs) {
	void (async () => {
		for await (const chunk of stream) {
			logs.push(new TextDecoder().decode(chunk));
		}
	})().catch((error) =>
		step(`could not read control plane output: ${error.message}`)
	);
}

/// The container runs as the owner of `work`, so it can write its database
/// there. Asking the folder needs no permission beyond reading.
async function dockerArguments(work, catalogue, env) {
	const { uid, gid } = await Deno.stat(work);
	const args = [
		"--rm",
		"--network",
		"host",
		"--user",
		`${uid}:${gid}`,
		"-v",
		`${work}:/data`,
		"-v",
		`${catalogue}:/tmp/catalogue.json:ro`,
	];

	for (const [name, value] of Object.entries(env)) {
		args.push("--env", `${name}=${value}`);
	}

	return args;
}

async function startImageControlPlane(
	{ image, work, catalogue, env, upstream, logs },
) {
	const docker = await dockerArguments(work, catalogue, env);
	const migrated = await run("docker", ["run", ...docker, image, "migrate"]);
	assert(
		migrated.success,
		`the image could not migrate its database:\n${migrated.stderr}\n${migrated.stdout}`,
	);

	const container = `leptoskit-console-browser-${crypto.randomUUID()}`;
	const started = await run("docker", [
		"run",
		"--detach",
		"--name",
		container,
		...docker,
		image,
	]);
	assert(
		started.success,
		`the image did not start:\n${started.stderr}\n${started.stdout}`,
	);

	await waitReady(upstream, async () => {
		const shown = await run("docker", ["logs", container]);

		return `${logs.join("")}\n${shown.stdout}${shown.stderr}`;
	});

	return container;
}

async function startLocalControlPlane({ binary, env, upstream, logs }) {
	const migrated = await run(binary, ["migrate"], { env });
	assert(
		migrated.success,
		`the control plane could not migrate its database:\n${migrated.stderr}\n${migrated.stdout}`,
	);

	const server = new Deno.Command(binary, {
		args: ["serve"],
		env,
		stdin: "null",
		stdout: "piped",
		stderr: "piped",
	}).spawn();
	captureLogs(server.stdout, logs);
	captureLogs(server.stderr, logs);

	const timedOut = await Promise.race([
		waitReady(upstream, () => logs.join("")).then(() => false),
		server.status.then(() => true),
	]);

	assert(
		!timedOut,
		`the control plane exited before serving:\n${logs.join("")}`,
	);

	return server;
}

async function startControlPlane(options) {
	if (options.image) {
		const container = await startImageControlPlane(options);

		return { container, server: undefined };
	}

	const server = await startLocalControlPlane({
		binary: BINARY,
		env: options.env,
		upstream: options.upstream,
		logs: options.logs,
	});

	return { container: "", server };
}

function diagnostics(assets, failures, errors) {
	const lines = [
		`packaged assets: ${
			REQUIRED_ASSETS.map((path) =>
				`${path} ${assets.get(path).join(", ") || "was not requested"}`
			).join(", ")
		}`,
	];

	if (failures.length) lines.push(`failed requests:\n${failures.join("\n")}`);

	if (errors.length) lines.push(`page errors:\n${errors.join("\n")}`);

	return lines.join("\n");
}

/// Follows the browser's session through the answers that start and end it.
function followSession(response, requests) {
	if (response.status >= HTTP_BAD_REQUEST) return;

	const path = new URL(response.url).pathname;

	if (path === "/auth/email/verify") requests.signedIn = true;

	if (path === "/auth/sign-out") requests.signedIn = false;
}

function signedOutWhoAmI(request, status) {
	return status === HTTP_UNAUTHORIZED && request !== undefined &&
		!request.signedIn && new URL(request.url).pathname === WHO_AM_I;
}

function recordResponse(response, origin, assets, failures) {
	if (!response.url.startsWith(origin)) return;

	const path = new URL(response.url).pathname;

	if (REQUIRED_ASSETS.includes(path)) {
		assets.get(path).push(response.status);
	}

	if (response.status >= HTTP_BAD_REQUEST) {
		failures.push(`${response.status} ${path}`);
	}
}

function isRealLoadFailure(url, errorText, origin) {
	const packaged = url.startsWith(origin) || REQUIRED_ASSETS.includes(url);

	// A navigation cancels whatever the old page still had in flight; only a
	// real load failure counts.
	return packaged && errorText !== "net::ERR_ABORTED";
}

function watchConsolePage(page, origin, errors, assets, failures) {
	const requested = new Map();
	const requests = {
		pending: new Set(),
		changed: Date.now(),
		signedIn: false,
	};
	const settled = (requestId) => {
		requests.pending.delete(requestId);
		requests.changed = Date.now();
	};
	page.on("Runtime.exceptionThrown", ({ exceptionDetails }) => {
		errors.push(
			exceptionDetails.exception?.description ?? exceptionDetails.text,
		);
	});
	page.on("Runtime.consoleAPICalled", ({ type, args }) => {
		if (type === "error" || type === "assert") {
			errors.push(
				args.map((arg) => arg.value ?? arg.description).join(" "),
			);
		}
	});
	page.on("Log.entryAdded", ({ entry }) => {
		const request = requested.get(entry.networkRequestId);
		const status = Number(entry.text.match(/status of (\d+)/)?.[1]);

		if (signedOutWhoAmI(request, status)) return;

		if (entry.level === "error") {
			errors.push(`${entry.text} ${entry.url ?? ""}`);
		}
	});
	page.on("Network.requestWillBeSent", ({ requestId, request }) => {
		requested.set(requestId, {
			url: request.url,
			signedIn: requests.signedIn,
		});
		requests.pending.add(requestId);
		requests.changed = Date.now();
	});
	page.on("Network.responseReceived", ({ requestId, response }) => {
		if (signedOutWhoAmI(requested.get(requestId), response.status)) return;

		if (response.url.startsWith(origin)) followSession(response, requests);

		recordResponse(response, origin, assets, failures);
	});
	page.on("Page.frameNavigated", ({ frame }) => {
		// What the old page still had open is never reported as finished.
		if (!frame.parentId) requests.pending.clear();
	});
	page.on("Network.loadingFinished", ({ requestId }) => settled(requestId));
	page.on("Network.loadingFailed", ({ requestId, errorText, type }) => {
		settled(requestId);
		const url = requested.get(requestId)?.url ?? "";

		if (isRealLoadFailure(url, errorText, origin)) {
			failures.push(`failed ${type}: ${errorText} ${url}`);
		}
	});

	return requests;
}

async function preparePage(page) {
	await Promise.all(
		["Page.enable", "Runtime.enable", "Log.enable", "Network.enable"]
			.map((method) => page.send(method)),
	);
	await page.send("Page.addScriptToEvaluateOnNewDocument", {
		source: WASM_PROBE,
	});
}

function withTimeout(promise, timeout, message) {
	return Promise.race([
		promise,
		sleep(timeout).then(() => {
			throw new Error(message);
		}),
	]);
}

async function waitForHydration(page, errors) {
	// A page whose Wasm never instantiated cannot press anything. Continue the
	// flow anyway: the timeout names the inert control, and the asset and page
	// failures explain why.
	try {
		await waitHydrated(page);
		step("the console hydrated");
	} catch (error) {
		errors.push(error.message);
	}
}

async function openFirstConsolePage(page, origin, errors) {
	step(`opening ${origin}/device`);
	const loaded = page.once("Page.loadEventFired");
	await page.send("Page.navigate", { url: `${origin}/device` });
	await withTimeout(
		loaded,
		LOAD_TIMEOUT_MS,
		`the console never loaded: ${origin}/device`,
	);
	step("the first page loaded");
	await waitForHydration(page, errors);
}

async function openSignedInDevice(page, origin) {
	await page.send("Page.navigate", { url: `${origin}/device` });
	await waitInPage(
		page,
		`location.pathname === "/device" && ${WORDS}.includes("Enter the code your terminal shows.")`,
		"the device code sheet",
	);
}

async function driveJourneys(
	{ page, origin, upstream, inbox, firstDevice, requests },
) {
	if (SIGN_IN === "ui") {
		await signInThroughSheet(page, inbox);
	} else {
		await signInOverHttp(page, origin, upstream, inbox);
		requests.signedIn = true;
		await openSignedInDevice(page, origin);
	}

	await deviceThroughSheet(page, firstDevice);
	await projectThroughConsole(page);
	await signOutThroughConsole(page, origin, requests);
	await directDeviceLink({ page, origin, upstream, inbox, requests });
}

function assertConsoleClean(assets, failures, errors) {
	for (const path of REQUIRED_ASSETS) {
		assertDelivered(path, assets.get(path));
	}

	const unexpectedFailures = failures.filter((failure) =>
		!EXPECTED_FAILURES.has(failure)
	);
	assert(
		unexpectedFailures.length === 0,
		`the page requested something that failed:\n${
			unexpectedFailures.join("\n")
		}`,
	);

	const unexpectedErrors = errors.filter((error) => !expectedPageError(error));
	assert(
		unexpectedErrors.length === 0,
		`the page logged errors:\n${unexpectedErrors.join("\n")}`,
	);
}

async function closeBrowser(page, chrome, profile) {
	if (page) {
		await page.close().catch((error) =>
			step(`closing the page failed: ${error.message}`)
		);
	}

	if (chrome) {
		chrome.process.kill();
		await chrome.process.status;
	}

	if (profile) await removeProfile(profile);
}

async function stopServer(server) {
	try {
		server.kill();
	} catch (error) {
		step(`stopping the control plane failed: ${error.message}`);
	}

	await server.status;
}

async function stopControlPlane({ proxy, inbox, server, container, work }) {
	proxy.close();
	inbox.close();

	if (server) await stopServer(server);

	if (container) await run("docker", ["rm", "--force", container]);

	await Deno.remove(work, { recursive: true }).catch((error) =>
		step(`removing ${work} failed: ${error.message}`)
	);
}

async function stageControlPlane() {
	const work = await Deno.makeTempDir({
		prefix: "leptoskit-cloud-console-",
	});
	const catalogue = `${work}/catalogue.json`;
	await Deno.writeTextFile(catalogue, CATALOGUE);

	const { cert, key } = await certificate(work);
	const inbox = Inbox.start();
	const upstream = freePort();
	const proxy = tlsProxy(cert, key, upstream);
	// WebAuthn's relying party is a host name, never an address, and the
	// console asks for its passkey signals once it is live.
	const origin = `https://localhost:${proxy.port}`;
	const env = environment({
		origin,
		bind: `127.0.0.1:${upstream}`,
		database: IMAGE ? "/data/control.db" : `${work}/control.db`,
		catalogue: IMAGE ? "/tmp/catalogue.json" : catalogue,
		site: IMAGE ? undefined : SITE,
		smtp: inbox.port,
	});

	return { work, catalogue, inbox, upstream, proxy, origin, env, logs: [] };
}

async function runBrowserSession(
	{ origin, upstream, inbox, firstDevice, errors, assets, failures },
) {
	const profile = await Deno.makeTempDir({
		prefix: "leptoskit-cloud-console-chrome-",
	});
	let page;
	let chrome;

	try {
		chrome = await launch(profile, ["--ignore-certificate-errors"]);
		page = await Page.connect(chrome.endpoint);
		const requests = watchConsolePage(page, origin, errors, assets, failures);
		await preparePage(page);

		await openFirstConsolePage(page, origin, errors);
		await driveJourneys({
			page,
			origin,
			upstream,
			inbox,
			firstDevice,
			requests,
		});
		assertConsoleClean(assets, failures, errors);
	} catch (error) {
		throw new Error(
			`${error.message}\n${diagnostics(assets, failures, errors)}`,
			{ cause: error },
		);
	} finally {
		await closeBrowser(page, chrome, profile);
	}
}

Deno.test({
	name: "the packaged console signs in and opens the device code in Chrome",
	async fn() {
		validateConfiguration();
		const stage = await stageControlPlane();
		const errors = [];
		const assets = new Map(REQUIRED_ASSETS.map((path) => [path, []]));
		const failures = [];
		let server;
		let container = "";

		try {
			({ server, container } = await startControlPlane({
				image: IMAGE,
				...stage,
			}));
			step("the control plane is ready");
			const firstDevice = await deviceAuthorization(
				stage.origin,
				stage.upstream,
			);
			await runBrowserSession({
				...stage,
				firstDevice,
				errors,
				assets,
				failures,
			});
		} finally {
			await stopControlPlane({ ...stage, server, container });
		}
	},
});
