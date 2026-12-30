import { deepStrictEqual, equal, rejects } from "node:assert/strict";
import {
	CANCELLED,
	INVALID_ARGUMENT,
	NATIVE,
	NativeCall,
	PluginError,
	TOO_LARGE,
	UNAVAILABLE,
} from "../plugins";
import {
	languageOf,
	LocalizationPlugin,
	regionOf,
} from "./LocalizationPlugin.ts";
import { calendarLocales, settings } from "./testing/localizationkit.ts";

/** Mirrors `Snapshot::decode`, down to rejecting trailing bytes. */
function decode(bytes: ArrayBuffer) {
	const view = new DataView(bytes);
	let at = 0;
	const integer = () => {
		at += 4;
		return view.getUint32(at - 4, true);
	};
	const text = () => {
		const length = integer();
		at += length;
		return new TextDecoder().decode(new Uint8Array(bytes, at - length, length));
	};

	equal(integer(), 1, "wire version");
	const locales = Array.from(
		{ length: integer() },
		() => ({ tag: text(), language: text(), region: text() }),
	);
	const snapshot = {
		locales,
		calendar: text(),
		timeZone: text(),
		clock: integer(),
		firstWeekday: integer(),
	};
	equal(at, bytes.byteLength, "trailing bytes");
	return snapshot;
}

function call(method = 0, payload = new ArrayBuffer(0)): NativeCall {
	return new NativeCall(method, payload);
}

function failsWith(code: number) {
	return (error: unknown) =>
		error instanceof PluginError && error.code === code;
}

async function snapshot() {
	return decode(await new LocalizationPlugin().invoke(call()));
}

Deno.test("reports the settings in preference order", async () => {
	settings.reset();
	settings.appLanguage = "zh-Hant-TW";
	settings.languages = ["zh-Hant-TW", "en-Latn-GB", "ar"];
	settings.systemLocale = "zh-Hant-TW";
	settings.timeZone = "Asia/Taipei";
	settings.clock24 = true;
	settings.firstDayOfWeek = 2;
	calendarLocales.length = 0;

	deepStrictEqual(await snapshot(), {
		locales: [
			{ tag: "zh-Hant-TW", language: "zh", region: "TW" },
			{ tag: "en-Latn-GB", language: "en", region: "GB" },
			{ tag: "ar", language: "ar", region: "" },
		],
		calendar: "",
		timeZone: "Asia/Taipei",
		clock: 2,
		firstWeekday: 1,
	});
	deepStrictEqual(calendarLocales, ["zh-Hant-TW"]);
});

Deno.test("puts the app's own language before the system's", async () => {
	settings.reset();
	settings.appLanguage = "fr";
	settings.languages = ["en-Latn-US", "fr", "de"];
	const tags = (await snapshot()).locales.map((locale) => locale.tag);
	deepStrictEqual(tags, ["fr", "en-Latn-US", "de"]);

	settings.appLanguage = "";
	settings.languages = [];
	deepStrictEqual((await snapshot()).locales, []);
});

Deno.test("counts weekdays from Monday", async () => {
	settings.reset();
	const days: number[] = [];

	for (let day = 1; day <= 7; day++) {
		settings.firstDayOfWeek = day;
		days.push((await snapshot()).firstWeekday);
	}

	deepStrictEqual(days, [7, 1, 2, 3, 4, 5, 6]);
});

Deno.test("reads subtags without guessing", () => {
	deepStrictEqual(
		["en", "EN-us", "und", "zh-Hans", "es-419", "sr-Latn-RS-ekavsk"].map((
			tag,
		) => [languageOf(tag), regionOf(tag)]),
		[
			["en", ""],
			["en", "US"],
			["", ""],
			["zh", ""],
			["es", "419"],
			["sr", "RS"],
		],
	);
	equal(regionOf("th-u-ca-buddhist"), "");
	equal(regionOf("th-TH-u-ca-buddhist"), "TH");
});

Deno.test("rejects bad calls and settings it can't send", async () => {
	settings.reset();
	const plugin = new LocalizationPlugin();
	await rejects(plugin.invoke(call(1)), failsWith(UNAVAILABLE));
	await rejects(
		plugin.invoke(call(0, new ArrayBuffer(1))),
		failsWith(INVALID_ARGUMENT),
	);

	settings.languages = Array.from({ length: 64 }, (_, index) => `x${index}`);
	await rejects(plugin.invoke(call()), failsWith(TOO_LARGE));

	settings.reset();
	settings.timeZone = "a".repeat(257);
	await rejects(plugin.invoke(call()), failsWith(TOO_LARGE));
	settings.timeZone = "Zürich";
	await rejects(plugin.invoke(call()), failsWith(NATIVE));

	plugin.close();
	await rejects(plugin.invoke(call()), failsWith(CANCELLED));
});
