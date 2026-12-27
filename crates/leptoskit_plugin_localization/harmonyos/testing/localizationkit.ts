// A scriptable stand-in for the slice of `@kit.LocalizationKit` the plugin
// uses, so Deno tests can change a device's language settings.

/** The simulated device's settings. */
export const settings = {
	appLanguage: "en-Latn-US",
	languages: ["en-Latn-US"],
	systemLocale: "en-Latn-US",
	timeZone: "Asia/Shanghai",
	clock24: false,
	/** Sunday = 1 through Saturday = 7, as the kit counts. */
	firstDayOfWeek: 1,
	reset(): void {
		this.appLanguage = "en-Latn-US";
		this.languages = ["en-Latn-US"];
		this.systemLocale = "en-Latn-US";
		this.timeZone = "Asia/Shanghai";
		this.clock24 = false;
		this.firstDayOfWeek = 1;
	},
};

/** Locales the plugin asked for a calendar in. */
export const calendarLocales: string[] = [];

// deno-lint-ignore no-namespace
export namespace i18n {
	export class System {
		static getAppPreferredLanguage(): string {
			return settings.appLanguage;
		}
		static getPreferredLanguageList(): string[] {
			return settings.languages;
		}
		static getSystemLocale(): string {
			return settings.systemLocale;
		}
		static is24HourClock(): boolean {
			return settings.clock24;
		}
	}
	export function getTimeZone(): { getID(): string } {
		return { getID: () => settings.timeZone };
	}
	export function getCalendar(
		locale: string,
	): { getFirstDayOfWeek(): number } {
		calendarLocales.push(locale);
		return { getFirstDayOfWeek: () => settings.firstDayOfWeek };
	}
}
