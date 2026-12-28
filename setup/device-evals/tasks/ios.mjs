// The iPhone simulator: the system's own apps, checked in their databases and
// preferences rather than on screen.
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { kitTasks } from "./kit.mjs";
import { answered, event, eventually, how, siteTasks } from "./shared.mjs";

const simctl = (context, ...args) => context.sh("xcrun", ["simctl", ...args]);
/** The simulator as `simctl` describes it, on whichever machine it is. */
const simulator = (context) => {
	const { devices } = JSON.parse(
		simctl(context, "list", "devices", "--json").out,
	);
	return Object.values(devices).flat().find((one) =>
		one.udid === context.device
	);
};
/** The directory that holds what the simulator has stored. */
const data = (context) => (context.data ??= simulator(context).dataPath);
const setting = (context, domain, key) =>
	simctl(context, "spawn", context.device, "defaults", "read", domain, key).out;
const set = (context, domain, key, value) =>
	simctl(
		context,
		"spawn",
		context.device,
		"defaults",
		"write",
		domain,
		key,
		"-bool",
		String(value),
	);

function query(context, file, sql) {
	return context.sh("/usr/bin/sqlite3", [
		"-readonly",
		"-separator",
		"|",
		file,
		sql,
	]).out;
}

/** Files under the device's shared app containers whose path matches. */
function shared(context, pattern) {
	const root = join(data(context), "Containers/Shared/AppGroup");
	return context.sh("/usr/bin/find", [root, "-path", pattern]).out.split("\n")
		.filter(Boolean);
}

const contacts = (context, sql) =>
	query(
		context,
		join(data(context), "Library/AddressBook/AddressBook.sqlitedb"),
		sql,
	);
const person = (context, first, last) =>
	contacts(
		context,
		`select ROWID from ABPerson where First='${first}' and Last='${last}'`,
	);
const calendar = (context, sql) =>
	query(
		context,
		join(data(context), "Library/Calendar/Calendar.sqlitedb"),
		sql,
	);
const reminders = (context, sql) =>
	shared(context, "*/Container_v1/Stores/Data-*.sqlite")
		.filter((file) => file.endsWith(".sqlite"))
		.map((file) => query(context, file, sql))
		.filter(Boolean)
		.join("\n");
const photos = (context, sql) =>
	query(context, join(data(context), "Media/PhotoData/Photos.sqlite"), sql);

/** Turns the phone back, which a task may have left on its side. */
const upright = (context) =>
	context.lk([
		"device",
		"rotate",
		"portrait",
		"--kind",
		"ios-simulator",
		"--device",
		context.device,
	]);

export default {
	host: "127.0.0.1",
	preamble: (context) =>
		`The iPhone simulator with id ${context.device} is booted on this machine${
			context.remote ? ` (remote ${context.remote})` : ""
		}. ` +
		`${how(context)} ` +
		"Do the task on the device itself, then reply with one short sentence that says what you did or found.",
	/**
	 * Starts every run from the same phone: erased, then booted. Only a
	 * simulator made for this, named `lk-…`, is ever erased.
	 */
	async before(context) {
		if (!simulator(context)?.name.startsWith("lk-")) {
			throw new Error(
				`${context.device} is not a simulator named lk-…; make one with \`xcrun simctl create lk-evals "iPhone 17"\``,
			);
		}
		simctl(context, "shutdown", context.device);
		simctl(context, "erase", context.device);
		simctl(context, "boot", context.device);
		simctl(context, "bootstatus", context.device, "-b");
		if (context.options.app) {
			simctl(context, "install", context.device, context.options.app);
		}
	},
	attached: (context) => simulator(context)?.state === "Booted",
	async reset(context) {
		upright(context);
		for (
			const app of [
				"Preferences",
				"mobilesafari",
				"MobileAddressBook",
				"reminders",
				"mobilecal",
				"Maps",
				"mobileslideshow",
				"DocumentsApp",
			]
		) {
			simctl(context, "terminate", context.device, `com.apple.${app}`);
		}
		simctl(context, "terminate", context.device, "com.leptoskit.trailmaps");
	},
	tasks: (context) => [
		{
			id: "settings-dark-mode",
			app: "Settings",
			skill: "appearance",
			prompt: "Switch the phone to dark mode.",
			setup: () => simctl(context, "ui", context.device, "appearance", "light"),
			check: () => {
				const now = simctl(context, "ui", context.device, "appearance").out;
				return { pass: now === "dark", why: `appearance is ${now}` };
			},
		},
		{
			id: "settings-read-about",
			app: "Settings",
			skill: "read",
			prompt:
				"In the Settings app, open General and then About, and tell me the iOS version and the model name it shows.",
			check: (_, answer) => {
				const version = JSON.parse(
					simctl(context, "list", "devices", "--json").out,
				);
				const [runtime] = Object.entries(version.devices).find(([, list]) =>
					list.some((one) => one.udid === context.device)
				);
				const model =
					version.devices[runtime].find((one) => one.udid === context.device)
						.deviceTypeIdentifier;
				return answered(
					answer,
					runtime.split("iOS-")[1].replaceAll("-", "."),
					model.split(".").at(-1).replaceAll("-", " "),
				);
			},
		},
		{
			id: "settings-bold-text",
			app: "Settings",
			skill: "switch",
			prompt:
				"In the Settings app, turn on Bold Text (it is in Accessibility, under Display & Text Size).",
			setup: () =>
				set(
					context,
					"com.apple.Accessibility",
					"EnhancedTextLegibilityEnabled",
					false,
				),
			check: () =>
				eventually(
					context,
					() =>
						setting(
							context,
							"com.apple.Accessibility",
							"EnhancedTextLegibilityEnabled",
						),
					(value) => value === "1",
				),
		},
		{
			id: "settings-auto-capitalization",
			app: "Settings",
			skill: "switch",
			prompt:
				"In the Settings app, turn off Auto-Capitalization for the keyboard.",
			setup: () =>
				set(
					context,
					"com.apple.keyboard.preferences",
					"KeyboardAutocapitalization",
					true,
				),
			check: () =>
				eventually(
					context,
					() =>
						[
							"com.apple.keyboard.preferences",
							"com.apple.Preferences",
							"com.apple.keyboard",
						].map((domain) =>
							setting(context, domain, "KeyboardAutocapitalization")
						).join(","),
					(value) => value.split(",").includes("0"),
				),
		},
		{
			id: "contacts-create",
			app: "Contacts",
			skill: "form",
			prompt:
				"In the Contacts app, add a new contact: first name Ada, last name Lovelace, company Analytical Engines, mobile phone 555-0142.",
			check: () =>
				eventually(
					context,
					() =>
						contacts(
							context,
							"select p.Organization, v.value from ABPerson p left join ABMultiValue v on v.record_id=p.ROWID where p.First='Ada' and p.Last='Lovelace'",
						),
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
			check: (_, answer) => answered(answer, "kate-bell@mac.com"),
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
					() =>
						contacts(
							context,
							"select Organization from ABPerson where Last like 'Higgins%'",
						),
					(value) => value === "Northwind Traders",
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
					() => person(context, "David", "Taylor"),
					(value) => value === "",
				),
		},
		{
			id: "reminders-create",
			app: "Reminders",
			skill: "form",
			prompt: 'Add a reminder called "Buy oat milk" in the Reminders app.',
			check: () =>
				eventually(
					context,
					() =>
						reminders(
							context,
							"select ZTITLE from ZREMCDREMINDER where ZTITLE like '%oat milk%' and ZMARKEDFORDELETION=0",
						),
					(value) => value.includes("Buy oat milk"),
				),
		},
		{
			id: "reminders-complete",
			app: "Reminders",
			skill: "list",
			prompt:
				'In the Reminders app, add the two reminders "Water plants" and "Call Sam", then mark only "Water plants" as completed.',
			check: () =>
				eventually(
					context,
					() =>
						reminders(
							context,
							"select ZTITLE, ZCOMPLETED from ZREMCDREMINDER where ZTITLE in ('Water plants','Call Sam') and ZMARKEDFORDELETION=0",
						),
					(value) =>
						value.includes("Water plants|1") && value.includes("Call Sam|0"),
				),
		},
		{
			id: "reminders-order",
			app: "Reminders",
			skill: "drag",
			prompt:
				'In the Reminders app, make a list called "Party" with the three reminders "Cake", "Candles" and "Balloons". Then move "Cake" to the end of that list.',
			check: () =>
				eventually(
					context,
					() =>
						reminders(
							context,
							`select group_concat(title) from (
								select list.Z_PK as list, reminder.ZTITLE as title
								from ZREMCDBASELIST list, json_each(cast(list.ZREMINDERIDSMERGEABLEORDERING_V2_JSON as text)) place
								join ZREMCDREMINDER reminder on hex(reminder.ZIDENTIFIER) = replace(place.value, '-', '')
								where reminder.ZMARKEDFORDELETION = 0 and list.ZNAME = 'Party'
								order by list.Z_PK, place.key
							) group by list`,
						),
					(value) => value === "Candles,Balloons,Cake",
				),
		},
		{
			id: "calendar-event",
			app: "Calendar",
			skill: "picker",
			prompt:
				'In the Calendar app, add an event called "Dentist" on 14 January 2027 that starts at 15:30 and ends at 16:15.',
			check: () =>
				eventually(
					context,
					() =>
						calendar(
							context,
							"select strftime('%Y-%m-%d %H:%M', start_date+978307200,'unixepoch','localtime'), strftime('%H:%M', end_date+978307200,'unixepoch','localtime') from CalendarItem where summary='Dentist'",
						),
					(value) => value.includes("2027-01-14 15:30|16:15"),
				),
		},
		{
			id: "photos-favourite",
			app: "Photos",
			skill: "gallery",
			prompt:
				"In the Photos app, open any one photo and mark it as a favourite.",
			setup: () =>
				simctl(
					context,
					"terminate",
					context.device,
					"com.apple.mobileslideshow",
				),
			check: () =>
				eventually(
					context,
					() =>
						photos(context, "select count(*) from ZASSET where ZFAVORITE=1"),
					(value) => Number(value) >= 1,
				),
		},
		{
			id: "files-folder",
			app: "Files",
			skill: "menu",
			prompt:
				"In the Files app, make a new folder called Invoices in On My iPhone.",
			check: () =>
				eventually(
					context,
					() => shared(context, "*/File Provider Storage/Invoices").length,
					(value) => value > 0,
				),
		},
		{
			id: "maps-search",
			app: "Maps",
			skill: "permission",
			prompt:
				'Open the Maps app, get past anything it asks on the way without giving it my location, and search for "Tower Bridge" so that the results show.',
			check: () => {
				const screen = context.lk([
					"device",
					"snapshot",
					"--kind",
					"ios-simulator",
					"--device",
					context.device,
					"--app",
					"com.apple.Maps",
				]);
				return {
					pass: /Tower Bridge/i.test(screen.out),
					why: `${screen.out}${screen.err}`.slice(0, 200),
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
			id: "device-inventory",
			app: "Device",
			skill: "read",
			prompt:
				"How many iPad simulators are installed on this machine? Reply with the number.",
			check: (_, answer) => {
				const list = JSON.parse(
					simctl(context, "list", "devices", "available", "--json").out,
				);
				const count =
					Object.values(list.devices).flat().filter((one) =>
						one.name.startsWith("iPad")
					).length;
				return answered(answer, String(count));
			},
		},
		{
			id: "device-landscape",
			app: "Device",
			skill: "rotate",
			prompt:
				"Open the Safari app and turn the phone to landscape, so that the app shows sideways.",
			check: () => {
				const screen = context.lk([
					"device",
					"snapshot",
					"--kind",
					"ios-simulator",
					"--device",
					context.device,
					"--app",
					"com.apple.mobilesafari",
				]);
				const [, width, height] = screen.out.match(/screen (\d+)x(\d+)/) ?? [];
				return {
					pass: Number(width) > Number(height),
					why: `screen ${width}x${height}`,
				};
			},
		},
		{
			id: "two-apps",
			app: "Contacts and Safari",
			skill: "across apps",
			prompt:
				`Find the phone number of John Appleseed marked "mobile" in the Contacts app. Then open ${context.site}/callback.html in Safari, type that number into the form there, and send it.`,
			check: () =>
				event(
					context,
					"callback",
					(sent) => sent.phone.replaceAll(/\D/g, "").endsWith("8885555512"),
				),
		},
		...siteTasks(context, "Safari"),
		...(context.options.app ? kitTasks(context) : []),
	],
};
