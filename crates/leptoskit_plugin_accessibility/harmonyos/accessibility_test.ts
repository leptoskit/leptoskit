import { deepStrictEqual, equal, rejects, throws } from "node:assert/strict";
import {
	BUSY,
	CANCELLED,
	INVALID_ARGUMENT,
	NATIVE,
	NativeCall,
	PluginError,
	TOO_LARGE,
	UNAVAILABLE,
} from "../plugins";
import {
	AccessibilityPlugin,
	announcementText,
	encodeSettings,
} from "./AccessibilityPlugin.ts";
import { ability, environment } from "./testing/abilitykit.ts";
import { reader } from "./testing/accessibilitykit.ts";

function code(expected: number) {
	return (error: unknown) =>
		error instanceof PluginError && error.code === expected;
}

function buffer(...bytes: number[]): ArrayBuffer {
	return new Uint8Array(bytes).buffer;
}

function announcement(
	urgency: number,
	text: Uint8Array,
	length: number = text.length,
): ArrayBuffer {
	const output = new Uint8Array(8 + text.length);
	const view = new DataView(output.buffer);
	view.setUint32(0, urgency, true);
	view.setUint32(4, length, true);
	output.set(text, 8);
	return output.buffer;
}

const utf8 = (text: string) => new TextEncoder().encode(text);

Deno.test("settings follow the Rust crate's layout", () => {
	const bytes = encodeSettings({
		screenReader: true,
		fontWeight: 1,
		fontSize: 1.5,
	});
	// deno-fmt-ignore
	deepStrictEqual(
		[...new Uint8Array(bytes)],
		[2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0x3f],
	);
	const unknown = encodeSettings({
		screenReader: false,
		fontWeight: undefined,
		fontSize: 0,
	});
	deepStrictEqual([...new Uint8Array(unknown)], [1, ...Array(23).fill(0)]);
});

Deno.test("announcements refuse what the Rust crate refuses", () => {
	equal(announcementText(announcement(1, utf8("Hi"))), "Hi");
	equal(
		announcementText(announcement(0, utf8("Gespeichert ✓"))),
		"Gespeichert ✓",
	);

	for (
		const invalid of [
			new ArrayBuffer(7),
			announcement(0, utf8("")),
			announcement(0, utf8(" \n")),
			announcement(2, utf8("Hi")),
			announcement(0, new Uint8Array([0xff])),
			announcement(0, utf8("Hi"), 1),
			announcement(0, utf8("Hi"), 3),
		]
	) {
		throws(() => announcementText(invalid), code(INVALID_ARGUMENT));
	}

	throws(
		() => announcementText(announcement(0, utf8("a".repeat(4097)))),
		code(TOO_LARGE),
	);
});

Deno.test("an announcement reaches the screen reader", async () => {
	reader.reset();
	const plugin = new AccessibilityPlugin(ability({}));
	const reply = await plugin.invoke(
		new NativeCall(2, announcement(0, utf8("Saved"))),
	);
	equal(reply.byteLength, 0);
	deepStrictEqual({ ...reader.heard[0] }, {
		type: "announceForAccessibility",
		bundleName: "dev.leptoskit.test",
		triggerAction: "common",
		textAnnouncedForAccessibility: "Saved",
	});

	reader.fails = true;
	await rejects(
		plugin.invoke(new NativeCall(2, announcement(0, utf8("Saved")))),
		code(NATIVE),
	);
});

Deno.test("a wait follows the screen reader and the configuration", async () => {
	reader.reset();
	const plugin = new AccessibilityPlugin(ability({ fontSizeScale: 1 }));
	const first = await plugin.invoke(new NativeCall(0, new ArrayBuffer(0)));

	// A caller that knew nothing hears the current settings at once.
	deepStrictEqual(
		await plugin.invoke(new NativeCall(1, new ArrayBuffer(24))),
		first,
	);
	equal(reader.listeners.size, 0);
	equal(environment.callbacks.size, 0);

	const spoken = plugin.invoke(new NativeCall(1, first));
	await rejects(plugin.invoke(new NativeCall(1, first)), code(BUSY));
	reader.turn(true);
	const second = await spoken;
	equal(new DataView(second).getUint32(0, true), 2);

	const larger = plugin.invoke(new NativeCall(1, second));
	environment.change({ fontSizeScale: 1.75, fontWeightScale: 1.25 });
	const third = new DataView(await larger);
	equal(third.getUint32(8, true), 2);
	equal(third.getFloat32(20, true), 1.75);
	equal(reader.listeners.size, 0);
	equal(environment.callbacks.size, 0);
});

Deno.test("cancelling and closing end a wait and its listeners", async () => {
	reader.reset();
	const plugin = new AccessibilityPlugin(ability({}));
	const current = await plugin.invoke(new NativeCall(0, new ArrayBuffer(0)));
	const call = new NativeCall(1, current);
	const cancelled = plugin.invoke(call);
	call.cancel();
	await rejects(cancelled, code(CANCELLED));
	equal(reader.listeners.size, 0);

	const closed = plugin.invoke(new NativeCall(1, current));
	plugin.close();
	await rejects(closed, code(CANCELLED));
	equal(environment.callbacks.size, 0);
	await rejects(
		plugin.invoke(new NativeCall(0, new ArrayBuffer(0))),
		code(CANCELLED),
	);
});

Deno.test("calls are checked", async () => {
	reader.reset();
	const plugin = new AccessibilityPlugin(ability({}));
	const invalid = new Uint8Array(24);
	invalid[4] = 3;
	const negative = new Uint8Array(24);
	negative[23] = 0xbf;

	for (
		const [method, payload] of [
			[0, buffer(0)],
			[1, new ArrayBuffer(23)],
			[1, invalid.buffer],
			[1, negative.buffer],
		] as [number, ArrayBuffer][]
	) {
		await rejects(
			plugin.invoke(new NativeCall(method, payload)),
			code(INVALID_ARGUMENT),
		);
	}

	await rejects(
		plugin.invoke(new NativeCall(3, new ArrayBuffer(0))),
		code(UNAVAILABLE),
	);
});
