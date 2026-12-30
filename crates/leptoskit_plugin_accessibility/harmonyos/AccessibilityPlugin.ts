import type { common, Configuration } from "@kit.AbilityKit";
import { accessibility } from "@kit.AccessibilityKit";
import { util } from "@kit.ArkTS";
import {
	BUSY,
	CANCELLED,
	INVALID_ARGUMENT,
	NATIVE,
	NativeCall,
	NativePlugin,
	PluginError,
	TOO_LARGE,
	UNAVAILABLE,
} from "../plugins";

// The wire format in leptoskit_plugin_accessibility's src/lib.rs.
const SNAPSHOT = 0;
const WAIT_FOR_CHANGE = 1;
const ANNOUNCE = 2;
const SETTINGS_BYTES = 24;
const FLAG_COUNT = 5;
const HEADER_BYTES = 8;
const LONGEST_ANNOUNCEMENT = 4096;
const UNKNOWN = 0;
const NO = 1;
const YES = 2;

/** What HarmonyOS tells an app; undefined is what it doesn't say. */
export interface Reading {
	screenReader: boolean;
	/** 1 is the usual weight, and the bold text setting is above it. */
	fontWeight: number | undefined;
	fontSize: number | undefined;
}

function flag(value: boolean | undefined): number {
	return value === undefined ? UNKNOWN : value ? YES : NO;
}

function isScale(value: number | undefined): boolean {
	return value !== undefined && Number.isFinite(value) && value > 0;
}

/** Packs the settings in the order `Settings::decode` reads them. */
export function encodeSettings(reading: Reading): ArrayBuffer {
	const output = new ArrayBuffer(SETTINGS_BYTES);
	const view = new DataView(output);
	const weight = reading.fontWeight;
	const flags: number[] = [
		flag(reading.screenReader),
		UNKNOWN,
		flag(weight === undefined ? undefined : weight > 1),
		UNKNOWN,
		UNKNOWN,
	];
	flags.forEach((value: number, index: number) => {
		view.setUint32(4 * index, value, true);
	});
	const size = reading.fontSize;
	view.setFloat32(
		4 * FLAG_COUNT,
		size !== undefined && isScale(size) ? size : 0,
		true,
	);

	return output;
}

/** Whether these are settings a host can have sent. */
function isSettings(bytes: ArrayBuffer): boolean {
	if (bytes.byteLength !== SETTINGS_BYTES) {
		return false;
	}

	const view = new DataView(bytes);

	for (let index = 0; index < FLAG_COUNT; index++) {
		if (view.getUint32(4 * index, true) > YES) {
			return false;
		}
	}

	return view.getUint32(4 * FLAG_COUNT, true) === 0 ||
		isScale(view.getFloat32(4 * FLAG_COUNT, true));
}

/** Reads the text of an announcement, refusing what the Rust decoder would. */
export function announcementText(payload: ArrayBuffer): string {
	if (payload.byteLength < HEADER_BYTES) {
		throw new PluginError(INVALID_ARGUMENT);
	}

	const view = new DataView(payload);
	const length = view.getUint32(4, true);

	if (length > LONGEST_ANNOUNCEMENT) {
		throw new PluginError(TOO_LARGE);
	}

	if (
		view.getUint32(0, true) > 1 || payload.byteLength !== HEADER_BYTES + length
	) {
		throw new PluginError(INVALID_ARGUMENT);
	}

	let text = "";
	try {
		text = util.TextDecoder.create("utf-8", { fatal: true }).decodeToString(
			new Uint8Array(payload, HEADER_BYTES, length),
		);
	} catch (_) {
		throw new PluginError(INVALID_ARGUMENT);
	}

	if (text.trim().length === 0) {
		throw new PluginError(INVALID_ARGUMENT);
	}

	return text;
}

function same(left: ArrayBuffer, right: ArrayBuffer): boolean {
	const a = new Uint8Array(left);
	const b = new Uint8Array(right);

	return a.length === b.length &&
		a.every((byte: number, index: number) => byte === b[index]);
}

/**
 * The screen reader, text size, and bold text settings, and announcements,
 * for HarmonyOS via `@kit.AccessibilityKit` and the ability's configuration.
 * HarmonyOS has no setting for less motion, contrast, or transparency that an
 * app can read, so those stay unknown.
 */
export class AccessibilityPlugin implements NativePlugin {
	readonly name = "accessibility";
	readonly methods = [SNAPSHOT, WAIT_FOR_CHANGE, ANNOUNCE];
	private context: common.UIAbilityContext;
	private stops: (() => void)[] = [];
	private end: (() => void) | undefined = undefined;
	private closed = false;

	constructor(context: common.Context) {
		this.context = context as common.UIAbilityContext;
	}

	async invoke(call: NativeCall): Promise<ArrayBuffer> {
		if (this.closed) {
			throw new PluginError(CANCELLED);
		}

		if (call.method === SNAPSHOT) {
			if (call.payload.byteLength !== 0) {
				throw new PluginError(INVALID_ARGUMENT);
			}

			return this.snapshot(this.context.config);
		}

		if (call.method === WAIT_FOR_CHANGE) {
			return await this.change(call);
		}

		if (call.method === ANNOUNCE) {
			await this.announce(announcementText(call.payload));

			return new ArrayBuffer(0);
		}

		throw new PluginError(UNAVAILABLE);
	}

	close(): void {
		this.closed = true;
		this.end?.();
	}

	private snapshot(configuration: Configuration): ArrayBuffer {
		return encodeSettings({
			screenReader: accessibility.isOpenTouchGuideSync(),
			fontWeight: configuration.fontWeightScale,
			fontSize: configuration.fontSizeScale,
		});
	}

	/**
	 * HarmonyOS has one event for every announcement in the API level apps
	 * build for, so an urgent one sounds like any other.
	 */
	private async announce(text: string): Promise<void> {
		const event = new accessibility.EventInfo(
			"announceForAccessibility",
			this.context.applicationInfo.name,
			"common",
		);
		event.textAnnouncedForAccessibility = text;
		try {
			await accessibility.sendAccessibilityEvent(event);
		} catch (_) {
			throw new PluginError(NATIVE);
		}
	}

	/** Resolves with the first settings that differ from the call's payload. */
	private async change(call: NativeCall): Promise<ArrayBuffer> {
		if (!isSettings(call.payload)) {
			throw new PluginError(INVALID_ARGUMENT);
		}

		if (this.end !== undefined) {
			throw new PluginError(BUSY);
		}

		try {
			return await new Promise<ArrayBuffer>((resolve, reject) => {
				this.end = (): void => reject(new PluginError(CANCELLED));
				call.onCancel(this.end);
				let configuration = this.context.config;
				const check = (): void => {
					// Runs inside platform callbacks, so failures go to the guest.
					try {
						const current = this.snapshot(configuration);
						if (!same(current, call.payload)) {
							resolve(current);
						}
					} catch (error) {
						reject(error);
					}
				};
				this.observe(check, (changed: Configuration) => {
					configuration = changed;
					check();
				});
				// A change between the guest's last settings and this call is
				// reported immediately.
				check();
			});
		} finally {
			this.end = undefined;
			const stops = this.stops;
			this.stops = [];
			stops.forEach((stop: () => void) => stop());
		}
	}

	private observe(
		screenReader: () => void,
		configured: (configuration: Configuration) => void,
	): void {
		accessibility.on("touchGuideStateChange", screenReader);
		this.stops.push(() =>
			accessibility.off("touchGuideStateChange", screenReader)
		);
		const application = this.context.getApplicationContext();
		const id = application.on("environment", {
			onConfigurationUpdated: configured,
			onMemoryLevel: (): void => {},
		});
		this.stops.push(() => {
			application.off("environment", id);
		});
	}
}
