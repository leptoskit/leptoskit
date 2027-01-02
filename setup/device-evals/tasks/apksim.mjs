// Google's single-APK Android 17 simulator (`apksim`): runs the LeptosKit
// Trail Maps app and checks results on screen and through `adb`.
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { kitTasks } from "./kit.mjs";
import { answered, eventually, how } from "./shared.mjs";

const PACKAGE = "com.leptoskit.trailmaps";
const RESET_SETTLE_MS = 300;
const adb = (context, ...args) =>
	context.sh("adb", ["-s", context.device, ...args]);
const shell = (context, line) => adb(context, "shell", line).out;
const snapshot = (context) =>
	context.lk(["device", "snapshot", "--device", context.device]).out;

function ensureApksimDevice(context) {
	if (!context.device) {
		const boot = context.lk(["device", "boot", "--android-runtime", "apksim"]);

		if (!boot.ok) {
			throw new Error(`could not boot apksim: ${boot.err || boot.out}`);
		}

		const outcome = JSON.parse(boot.out);
		const serial = outcome.target?.device;

		if (!serial) {
			throw new Error(`apksim boot returned no device serial: ${boot.out}`);
		}

		context.device = serial;
		context.bootedApksim = serial;
		return;
	}

	const simulated = shell(context, "getprop ro.droidsim").trim();

	if (simulated !== "1") {
		throw new Error(
			`${context.device} is not an apksim instance (ro.droidsim=${
				simulated || "unset"
			})`,
		);
	}
}

export default {
	host: "127.0.0.1",
	preamble: (context) =>
		`The Android apksim simulator with id ${context.device} is running on this machine. ` +
		`${how(context)} ` +
		"Do the task on the device itself, then reply with one short sentence that says what you did or found.",
	/**
	 * Boots a fresh local apksim instance when `--device` is omitted, otherwise
	 * verifies that the named device is apksim (`ro.droidsim=1`), and installs
	 * the Trail Maps APK passed with `--app`.
	 */
	async before(context) {
		if (!context.options.app) {
			throw new Error(
				"the apksim suite needs --app <path to trail_maps debug APK>; build it with setup/device-evals/app/make.sh",
			);
		}

		if (context.remote) {
			throw new Error("apksim only runs locally, without --remote");
		}

		ensureApksimDevice(context);

		const installed = context.lk([
			"device",
			"install",
			context.options.app,
			"--device",
			context.device,
		]);

		if (!installed.ok) {
			throw new Error(
				`could not install ${context.options.app}: ${
					installed.err || installed.out
				}`,
			);
		}
	},
	async after(context) {
		if (context.bootedApksim) {
			context.lk(["device", "shutdown", context.bootedApksim]);
		}
	},
	attached: (context) => adb(context, "get-state").out === "device",
	async reset(context) {
		context.lk([
			"device",
			"stop-app",
			PACKAGE,
			"--device",
			context.device,
		]);
		context.lk([
			"device",
			"clear-app-data",
			PACKAGE,
			"--device",
			context.device,
		]);
		await context.sleep(RESET_SETTLE_MS);
	},
	tasks: (context) => [
		...kitTasks(context),
		{
			id: "device-screenshot",
			app: "Device",
			skill: "screenshot",
			prompt:
				"Open the Trail Maps app, save a screenshot of what the phone shows, and tell me the full path of the file.",
			check: (_, answer) => {
				const path = answer.match(/[\w/.@~+-]+\.png/)?.[0] ?? "";
				const file = [path, join(context.work, path)].find((one) =>
					path && existsSync(one)
				);
				const png = file &&
					readFileSync(file).subarray(1, 4).toString() === "PNG";
				return { pass: Boolean(png), why: `path ${path || "missing"}` };
			},
		},
		{
			id: "device-apps",
			app: "Device",
			skill: "read",
			prompt:
				"Is the app with the package com.google.android.keep installed on this device? And what is the package of the Trail Maps app?",
			check: (_, answer) => {
				const app = answered(answer, PACKAGE);
				return app.pass && !/\b(not|isn't|isn’t|no)\b/i.test(answer)
					? { pass: false, why: `reply was ${answer.slice(0, 120)}` }
					: app;
			},
		},
		{
			id: "device-landscape",
			app: "Device",
			skill: "rotate",
			prompt:
				"Open the Trail Maps app and turn the phone to landscape, so that the app shows sideways.",
			check: () =>
				eventually(
					context,
					() => snapshot(context),
					(screen) => {
						const [, width, height] = screen.match(/screen (\d+)x(\d+)/) ?? [];
						return Number(width) > Number(height);
					},
				),
		},
	],
};
