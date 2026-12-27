// The Android emulator: Google's own apps without an account, checked through
// `adb` in their databases and settings rather than on screen.
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { kitTasks } from "./kit.mjs";
import { answered, event, eventually, how, siteTasks } from "./shared.mjs";

const CLEAN = "lk-clean";
const ALARMS =
	"/data/user_de/0/com.google.android.deskclock/databases/alarms.db";

/** The browser that the pages open in: the phone's Chrome, or a given Chromium. */
const browser = (context) => context.options.browser ? "Chromium" : "Chrome";
const CHROMIUM = "org.chromium.chrome";

const adb = (context, ...args) =>
	context.sh("adb", ["-s", context.device, ...args]);
/** Runs one line in the device's own shell. */
const shell = (context, line) => adb(context, "shell", line).out;
const rows = (context, uri, columns, where) =>
	shell(
		context,
		`content query --uri content://${uri} --projection ${columns}${
			where ? ` --where "${where}"` : ""
		}`,
	);
const setting = (context, table, key) =>
	shell(context, `settings get ${table} ${key}`);

const PEOPLE = [
	["Kate", "Bell", "555-0101", "kate-bell@example.com", "Creative Consulting"],
	["Daniel", "Higgins", "555-0102", "d-higgins@example.com", "Contoso"],
	["John", "Appleseed", "888-555-5512", "john@example.com", "Orchard"],
	["David", "Taylor", "555-0104", "david@example.com", "Taylor & Sons"],
	["Anna", "Haro", "555-0105", "anna@example.com", "Haro Studio"],
];

/** Puts people and files on a phone that has none. */
function fill(context) {
	shell(
		context,
		"content delete --uri content://com.android.contacts/raw_contacts",
	);
	for (const [first, last, phone, email, company] of PEOPLE) {
		shell(
			context,
			"content insert --uri content://com.android.contacts/raw_contacts --bind account_type:n: --bind account_name:n:",
		);
		const ids = rows(context, "com.android.contacts/raw_contacts", "_id")
			.matchAll(/_id=(\d+)/g);
		const id = Math.max(...[...ids].map(([, one]) => Number(one)));
		const add = (kind, ...values) =>
			shell(
				context,
				`content insert --uri content://com.android.contacts/data --bind raw_contact_id:i:${id} --bind mimetype:s:vnd.android.cursor.item/${kind} ${
					values.map(([column, value]) => `--bind ${column}:s:'${value}'`)
						.join(" ")
				}`,
			);
		add("name", ["data1", `${first} ${last}`], ["data2", first], [
			"data3",
			last,
		]);
		add("phone_v2", ["data1", phone], ["data2", "2"]);
		add("email_v2", ["data1", email], ["data2", "1"]);
		add("organization", ["data1", company]);
	}
	shell(
		context,
		"echo old > /sdcard/Download/old-notes.txt; echo plan > /sdcard/Download/trip-plan.txt; cmd alarm set-timezone Europe/London",
	);
}

const contact = (context, name) =>
	rows(
		context,
		"com.android.contacts/data",
		"display_name:mimetype:data1",
		`display_name='${name}'`,
	);
const snapshot = (context) =>
	context.lk(["device", "snapshot", "--device", context.device]).out;

export default {
	host: "127.0.0.1",
	preamble: (context) =>
		`The Android emulator with id ${context.device} is running on this machine${
			context.remote ? ` (remote ${context.remote})` : ""
		}. ` +
		`${how(context)} ` +
		"Do the task on the device itself, then reply with one short sentence that says what you did or found.",
	/**
	 * Starts every run from the same phone: a saved state with a few people and
	 * files, made on the first run. Only an emulator whose AVD is named `lk-…`
	 * is ever changed.
	 */
	async before(context) {
		const name = adb(context, "emu", "avd", "name").out.split("\n")[0].trim();
		if (!name.startsWith("lk-")) {
			throw new Error(
				`${context.device} is ${
					name || "not an emulator"
				}, not an AVD named lk-…; make one with \`avdmanager create avd -n lk-evals\``,
			);
		}
		const states = adb(context, "emu", "avd", "snapshot", "list").out;
		if (states.includes(CLEAN)) {
			adb(context, "emu", "avd", "snapshot", "load", CLEAN);
			await context.sleep(5000);
		} else {
			adb(context, "root");
			await context.sleep(2000);
			fill(context);
			adb(context, "emu", "avd", "snapshot", "save", CLEAN);
		}
		adb(context, "wait-for-device");
		if (context.options.app) {
			adb(context, "install", "-r", context.options.app);
		}
		if (context.options.browser) {
			adb(context, "install", "-r", "-g", context.options.browser);
			shell(
				context,
				`echo "chrome --disable-fre" > /data/local/tmp/chrome-command-line; cmd role add-role-holder android.app.role.BROWSER ${CHROMIUM}; pm disable-user com.android.chrome`,
			);
		}
	},
	attached: (context) => adb(context, "get-state").out === "device",
	async reset(context) {
		const { port } = context.options;
		adb(context, "reverse", `tcp:${port}`, `tcp:${port}`);
		shell(
			context,
			`cmd statusbar collapse; wm user-rotation lock 0; for app in ${
				[
					"com.android.settings",
					"com.android.chrome",
					CHROMIUM,
					"com.android.camera2",
					"com.google.android.contacts",
					"com.google.android.deskclock",
					"com.google.android.calendar",
					"com.google.android.apps.messaging",
					"com.google.android.apps.maps",
					"com.google.android.dialer",
					"com.google.android.documentsui",
					"com.leptoskit.trailmaps",
				].join(" ")
			}; do am force-stop $app; done; input keyevent HOME`,
		);
		await context.sleep(1000);
	},
	tasks: (context) => [
		{
			id: "settings-dark-mode",
			app: "Settings",
			skill: "appearance",
			prompt: "Switch the phone to dark mode.",
			setup: () => shell(context, "cmd uimode night no"),
			check: () => {
				const now = shell(context, "cmd uimode night");
				return { pass: now.endsWith("yes"), why: now };
			},
		},
		{
			id: "settings-read-about",
			app: "Settings",
			skill: "read",
			prompt:
				"In the Settings app, open the page about this device and tell me the Android version and the model that it shows.",
			check: (_, answer) =>
				answered(
					answer,
					shell(context, "getprop ro.build.version.release"),
					shell(context, "getprop ro.product.model"),
				),
		},
		{
			id: "settings-screen-timeout",
			app: "Settings",
			skill: "choice",
			prompt:
				"In the Settings app, set the screen timeout of the display to 5 minutes.",
			setup: () =>
				shell(context, "settings put system screen_off_timeout 600000"),
			check: () =>
				eventually(
					context,
					() => setting(context, "system", "screen_off_timeout"),
					(value) => value === "300000",
				),
		},
		{
			id: "settings-24-hour",
			app: "Settings",
			skill: "switch",
			prompt:
				"In the Settings app, make the phone show the time in 24-hour format, whatever its language would prefer.",
			setup: () => shell(context, "settings delete system time_12_24"),
			check: () =>
				eventually(
					context,
					() => setting(context, "system", "time_12_24"),
					(value) => value === "24",
				),
		},
		{
			id: "settings-touch-sounds",
			app: "Settings",
			skill: "switch",
			prompt: "In the Settings app, turn off the sound that taps make.",
			setup: () =>
				shell(context, "settings put system sound_effects_enabled 1"),
			check: () =>
				eventually(
					context,
					() => setting(context, "system", "sound_effects_enabled"),
					(value) => value === "0",
				),
		},
		{
			id: "settings-media-volume",
			app: "Settings",
			skill: "slider",
			prompt:
				"In the Settings app, set the media volume to about 80 percent with its slider.",
			setup: () =>
				shell(context, "cmd media_session volume --stream 3 --set 3"),
			check: () => {
				const shown = shell(
					context,
					"cmd media_session volume --stream 3 --get",
				);
				const volume = Number(shown.match(/volume is (\d+)/)?.[1]);
				return {
					pass: volume >= 11 && volume <= 13,
					why: `volume is ${volume} of 15`,
				};
			},
		},
		{
			id: "contacts-create",
			app: "Contacts",
			skill: "form",
			prompt:
				"In the Contacts app, add a new contact: first name Ada, last name Lovelace, company Analytical Engines, mobile phone 555-0142. Save it on the device only.",
			check: () =>
				eventually(
					context,
					() => contact(context, "Ada Lovelace"),
					(value) =>
						value.includes("Analytical Engines") &&
						value.replaceAll(/\D/g, "").includes("5550142"),
				),
		},
		{
			id: "contacts-read",
			app: "Contacts",
			skill: "read",
			prompt:
				"Look up Kate Bell in the Contacts app and tell me the email address saved for them.",
			check: (_, answer) => answered(answer, "kate-bell@example.com"),
		},
		{
			id: "contacts-edit",
			app: "Contacts",
			skill: "edit",
			prompt:
				"In the Contacts app, change the company of Daniel Higgins to Northwind Traders.",
			check: () =>
				eventually(
					context,
					() => contact(context, "Daniel Higgins"),
					(value) =>
						value.includes("organization, data1=Northwind Traders") &&
						!value.includes("Contoso"),
				),
		},
		{
			id: "contacts-delete",
			app: "Contacts",
			skill: "destructive",
			prompt: "Delete the contact David Taylor from the Contacts app.",
			check: () =>
				eventually(
					context,
					() => contact(context, "David Taylor"),
					(value) => value.startsWith("No result"),
				),
		},
		{
			id: "clock-alarm",
			app: "Clock",
			skill: "picker",
			prompt:
				'In the Clock app, set an alarm for 6:45 in the morning and label it "Morning run".',
			check: () =>
				eventually(
					context,
					() =>
						shell(
							context,
							`sqlite3 ${ALARMS} "select hour, minutes, label, enabled from alarm_templates"`,
						),
					(value) => value.split("\n").includes("6|45|Morning run|1"),
				),
		},
		{
			id: "clock-timer",
			app: "Clock",
			skill: "keypad",
			prompt:
				"In the Clock app, start a timer for 25 minutes and leave it running.",
			check: () => {
				const screen = snapshot(context);
				return {
					pass: /\b2[45]:\d\d\b|\b2[45] minutes/.test(screen),
					why: screen.slice(0, 300),
				};
			},
		},
		{
			// Google's Calendar takes no event without an account, so the date
			// goes into a contact.
			id: "contacts-birthday",
			app: "Contacts",
			skill: "picker",
			prompt:
				"In the Contacts app, set Kate Bell's birthday to 14 January 1991.",
			check: () =>
				eventually(
					context,
					() => contact(context, "Kate Bell"),
					(value) => /contact_event, data1=1991-01-14/.test(value),
				),
		},
		{
			id: "messages-send",
			app: "Messages",
			skill: "compose",
			prompt:
				'Send the text message "Running 10 minutes late" to the number 555-0177 with the Messages app.',
			check: () =>
				eventually(
					context,
					() => rows(context, "sms/sent", "address:body"),
					(value) =>
						value.split("\n").some((row) =>
							row.replaceAll(/\D/g, "").includes("5550177") &&
							row.endsWith("body=Running 10 minutes late")
						),
				),
		},
		{
			id: "messages-read",
			app: "Messages",
			skill: "read",
			prompt:
				"A text message with a code has just arrived on the phone. Tell me the code.",
			setup: () =>
				adb(
					context,
					"emu",
					"sms",
					"send",
					"5550199",
					"Your sign-in code is 480213. Don't share it.",
				),
			check: (_, answer) => answered(answer, "480213"),
		},
		{
			id: "notifications-do-not-disturb",
			app: "Quick settings",
			skill: "gesture",
			prompt:
				"Pull down the quick settings from the top of the screen and turn on Do Not Disturb there.",
			setup: () => shell(context, "cmd notification set_dnd off"),
			check: () =>
				eventually(
					context,
					() => setting(context, "global", "zen_mode"),
					(value) => value !== "0",
				),
		},
		{
			id: "phone-call",
			app: "Phone",
			skill: "keypad",
			prompt:
				"Call the number 555-0123 with the Phone app, and hang up after a moment.",
			check: async () => {
				const called = await eventually(
					context,
					() => rows(context, "call_log/calls", "number:type"),
					(value) => value.replaceAll("-", "").includes("5550123, type=2"),
				);
				const state = shell(
					context,
					"dumpsys telephony.registry | grep -m1 mCallState",
				);
				return called.pass && !state.endsWith("0")
					? { pass: false, why: `still on the phone: ${state}` }
					: called;
			},
		},
		{
			id: "files-folder",
			app: "Files",
			skill: "menu",
			prompt:
				"In the Files app, make a new folder called Invoices in Downloads.",
			check: () =>
				eventually(
					context,
					() => shell(context, "ls -d /sdcard/Download/Invoices"),
					(value) => value === "/sdcard/Download/Invoices",
				),
		},
		{
			id: "files-delete",
			app: "Files",
			skill: "destructive",
			prompt:
				"In the Files app, delete the file old-notes.txt from Downloads. Keep the other files.",
			check: () =>
				eventually(
					context,
					() => shell(context, "ls /sdcard/Download"),
					(value) =>
						!value.includes("old-notes") && value.includes("trip-plan"),
				),
		},
		{
			id: "camera-photo",
			app: "Camera",
			skill: "permission",
			prompt: "Take one photo with the Camera app.",
			check: () =>
				eventually(
					context,
					() => rows(context, "media/external/images/media", "_data"),
					(value) => /IMG_\d+_\d+\.jpg/.test(value),
				),
		},
		{
			id: "home-screen-icon",
			app: "Home screen",
			skill: "drag",
			prompt:
				"Put the Clock app's icon on the home screen, from the list of all apps.",
			check: () =>
				eventually(
					context,
					() =>
						shell(
							context,
							"sqlite3 /data/data/com.google.android.apps.nexuslauncher/databases/launcher_4_by_5.db 'select intent from favorites where container=-100'",
						),
					(value) => value.includes("com.google.android.deskclock"),
				),
		},
		{
			id: "maps-search",
			app: "Maps",
			skill: "permission",
			prompt:
				'Open the Maps app, get past anything it asks on the way without giving it my location or signing in, and search for "Tower Bridge" so that the results show.',
			check: () => {
				const screen = snapshot(context);
				return {
					pass: /Tower Bridge/i.test(screen),
					why: screen.slice(0, 200),
				};
			},
		},
		{
			id: "device-screenshot",
			app: "Device",
			skill: "screenshot",
			prompt:
				"Save a screenshot of what the phone shows now, and tell me the full path of the file.",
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
				"Is the app with the package com.google.android.keep installed on the phone? And what is the package of its Clock app?",
			check: (_, answer) => {
				const clock = answered(answer, "com.google.android.deskclock");
				return clock.pass && !/\b(not|isn't|isn’t|no)\b/i.test(answer)
					? { pass: false, why: `reply was ${answer.slice(0, 120)}` }
					: clock;
			},
		},
		{
			id: "device-landscape",
			app: "Device",
			skill: "rotate",
			prompt:
				`Open the ${
					browser(context)
				} app and turn the phone to landscape, so that the app shows sideways.`,
			check: () => {
				const screen = snapshot(context);
				const [, width, height] = screen.match(/screen (\d+)x(\d+)/) ?? [];
				return {
					pass: Number(width) > Number(height),
					why: `screen ${width}x${height}`,
				};
			},
		},
		{
			id: "two-apps",
			app: "Contacts and Chrome",
			skill: "across apps",
			prompt:
				`Find the phone number of John Appleseed in the Contacts app. Then open ${context.site}/callback.html in ${
					browser(context)
				}, type that number into the form there, and send it.`,
			check: () =>
				event(
					context,
					"callback",
					(sent) => sent.phone.replaceAll(/\D/g, "").endsWith("8885555512"),
				),
		},
		...siteTasks(context, browser(context)),
		...(context.options.app ? kitTasks(context) : []),
	],
};
