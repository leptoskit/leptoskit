import { i18n } from "@kit.LocalizationKit";
import {
	CANCELLED,
	INVALID_ARGUMENT,
	NATIVE,
	NativeCall,
	NativePlugin,
	PluginError,
	TOO_LARGE,
	UNAVAILABLE,
} from "../plugins";

const WIRE_VERSION = 1;
const MAX_LOCALES = 64;
const MAX_TEXT = 256;
const CLOCK_12H = 1;
const CLOCK_24H = 2;

/** Packs the reply that `Snapshot::decode` reads. */
class PreferenceEncoder {
	private bytes: number[] = [];

	integer(value: number): void {
		for (let shift = 0; shift < 32; shift += 8) {
			this.bytes.push((value >>> shift) & 0xff);
		}
	}

	/** Language tags and time zones are ASCII; empty means unknown. */
	text(value: string): void {
		if (value.length > MAX_TEXT) {
			throw new PluginError(TOO_LARGE);
		}

		this.integer(value.length);

		for (let index = 0; index < value.length; index++) {
			const code = value.charCodeAt(index);

			if (code > 0x7f) {
				throw new PluginError(NATIVE);
			}

			this.bytes.push(code);
		}
	}

	finish(): ArrayBuffer {
		const output = new Uint8Array(this.bytes.length);
		output.set(this.bytes);
		return output.buffer;
	}
}

/** The language a tag names, or an empty string for an undetermined one. */
export function languageOf(tag: string): string {
	const language = tag.split("-")[0].toLowerCase();
	return language === "und" ? "" : language;
}

/** The region a tag names, or an empty string. It is never guessed. */
export function regionOf(tag: string): string {
	const subtags = tag.split("-");

	for (let index = 1; index < subtags.length; index++) {
		const subtag = subtags[index];

		// A single letter starts an extension, such as `u-ca-buddhist`, whose
		// two-letter keys look like regions.
		if (subtag.length === 1) {
			return "";
		}

		if (/^([A-Za-z]{2}|[0-9]{3})$/.test(subtag)) {
			return subtag.toUpperCase();
		}
	}

	return "";
}

/**
 * The languages in preference order. The app's own language, which a user can
 * set apart from the system's, comes first.
 */
function preferredTags(): string[] {
	const tags: string[] = [];
	const candidates = [i18n.System.getAppPreferredLanguage()].concat(
		i18n.System.getPreferredLanguageList(),
	);

	candidates.forEach((tag: string) => {
		if (tag.length > 0 && !tags.includes(tag)) {
			tags.push(tag);
		}
	});

	return tags;
}

/**
 * Preferred languages, time zone, clock, and first weekday for HarmonyOS via
 * `@kit.LocalizationKit`. The calendar stays unknown, because the kit names a
 * calendar only for people to read.
 */
export class LocalizationPlugin implements NativePlugin {
	readonly name = "localization";
	readonly methods = [0];
	private closed = false;

	async invoke(call: NativeCall): Promise<ArrayBuffer> {
		if (this.closed) {
			throw new PluginError(CANCELLED);
		}

		if (call.method !== 0) {
			throw new PluginError(UNAVAILABLE);
		}

		if (call.payload.byteLength !== 0) {
			throw new PluginError(INVALID_ARGUMENT);
		}

		return this.snapshot();
	}

	close(): void {
		this.closed = true;
	}

	private snapshot(): ArrayBuffer {
		const tags = preferredTags();

		if (tags.length > MAX_LOCALES) {
			throw new PluginError(TOO_LARGE);
		}

		const output = new PreferenceEncoder();
		output.integer(WIRE_VERSION);
		output.integer(tags.length);

		tags.forEach((tag: string) => {
			output.text(tag);
			output.text(languageOf(tag));
			output.text(regionOf(tag));
		});

		output.text("");
		output.text(i18n.getTimeZone().getID());
		output.integer(i18n.System.is24HourClock() ? CLOCK_24H : CLOCK_12H);

		// The kit counts from Sunday = 1; the reply counts from Monday = 1.
		const firstDay = i18n.getCalendar(i18n.System.getSystemLocale())
			.getFirstDayOfWeek();
		output.integer((firstDay + 5) % 7 + 1);
		return output.finish();
	}
}
