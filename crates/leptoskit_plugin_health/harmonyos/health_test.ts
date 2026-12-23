import { deepStrictEqual, equal, ok, rejects } from "node:assert/strict";
import {
	INVALID_ARGUMENT,
	NATIVE,
	NativeCall,
	PERMISSION_DENIED,
	PluginError,
	UNAVAILABLE,
} from "../plugins";
import { HealthPlugin } from "./HealthPlugin.ts";
import type { StoreRecord } from "./HealthStore.ts";
import { deviceInfo } from "./testing/basicserviceskit.ts";
import { healthStore, kit } from "./testing/healthservicekit.ts";

const [AVAILABILITY, FEATURES, GRANTED, REQUEST, READ, TOKEN, CHANGES, WAIT] = [
	0,
	1,
	2,
	3,
	4,
	5,
	6,
	7,
];
const [
	HEART_RATE,
	RESTING,
	RMSSD,
	STEPS,
	SLEEP,
	OXYGEN,
	EXERCISE,
	SKIN,
	CALORIES,
	DISTANCE,
] = [0, 1, 2, 4, 5, 6, 8, 9, 10, 11];
const PHONE_TYPES = 0xf77;
const WATCH_TYPES = 0x367;
const [EXACT, EXPIRED, HAS_MORE] = [4, 1, 2];
const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;

const global = globalThis as unknown as {
	canIUse(capability: string): boolean;
};

function plugin(device = "phone"): HealthPlugin {
	kit.reset();
	global.canIUse = (capability) =>
		capability === "SystemCapability.Health.HealthStore";
	deviceInfo.deviceType = device;
	kit.watch = device === "wearable";
	return new HealthPlugin({ filesDir: "/data" });
}

/** Mirrors the Rust `Reader`, which refuses anything left over. */
class Reader {
	private at = 0;
	private view: DataView;
	constructor(private bytes: ArrayBuffer) {
		this.view = new DataView(bytes);
	}
	u32 = () => this.view.getUint32((this.at += 4) - 4, true);
	i64 = () => Number(this.view.getBigInt64((this.at += 8) - 8, true));
	f64 = () => this.view.getFloat64((this.at += 8) - 8, true);
	string(): string {
		return this.text(this.u32());
	}
	optional(): string | undefined {
		const length = this.u32();
		return length === 0xffffffff ? undefined : this.text(length);
	}
	private text(length: number): string {
		return new TextDecoder().decode(
			this.bytes.slice(this.at, this.at += length),
		);
	}
	finish = () => equal(this.at, this.bytes.byteLength);
}

interface Decoded {
	id: string;
	type: number;
	start: number;
	end: number;
	source: (string | undefined)[];
	value: unknown;
}

function sample(reader: Reader): Decoded {
	const id = reader.string();
	const type = reader.u32();
	const start = reader.i64();
	const end = reader.i64();
	const source = [reader.optional(), reader.optional(), reader.optional()];
	let value: unknown;
	if (type === HEART_RATE) {
		value = Array.from(
			{ length: reader.u32() },
			() => [reader.i64(), reader.f64()],
		);
	} else if (type === STEPS) {
		value = reader.i64();
	} else if (type === SLEEP) {
		value = Array.from(
			{ length: reader.u32() },
			() => [reader.i64(), reader.i64(), reader.u32()],
		);
	} else if (type === EXERCISE) {
		value = [reader.u32(), reader.u32(), reader.optional()];
	} else {
		value = reader.f64();
	}
	return { id, type, start, end, source, value };
}

function words(...values: number[]): ArrayBuffer {
	return new Uint32Array(values).buffer;
}

const call = (
	health: HealthPlugin,
	method: number,
	payload = new ArrayBuffer(0),
) => health.invoke(new NativeCall(method, payload));

async function mask(
	health: HealthPlugin,
	method: number,
	payload?: ArrayBuffer,
) {
	const reader = new Reader(await call(health, method, payload));
	const reply = [reader.u32(), reader.u32()];
	reader.finish();
	return reply;
}

function readRequest(
	type: number,
	start: number,
	end: number,
	count: number,
	token?: string,
) {
	const text = new TextEncoder().encode(token ?? "");
	const bytes = new Uint8Array(28 + text.length);
	const view = new DataView(bytes.buffer);
	view.setUint32(0, type, true);
	view.setBigInt64(4, BigInt(start), true);
	view.setBigInt64(12, BigInt(end), true);
	view.setUint32(20, count, true);
	view.setUint32(24, token === undefined ? 0xffffffff : text.length, true);
	bytes.set(text, 28);
	return bytes.buffer;
}

function tokenRequest(token: string): ArrayBuffer {
	const text = new TextEncoder().encode(token);
	const bytes = new Uint8Array(4 + text.length);
	new DataView(bytes.buffer).setUint32(0, text.length, true);
	bytes.set(text, 4);
	return bytes.buffer;
}

async function page(
	health: HealthPlugin,
	type: number,
	start: number,
	end: number,
	count = 200,
	token?: string,
) {
	const reader = new Reader(
		await call(health, READ, readRequest(type, start, end, count, token)),
	);
	const samples = Array.from({ length: reader.u32() }, () => sample(reader));
	const next = reader.optional();
	reader.finish();
	return { samples, next };
}

async function readAll(
	health: HealthPlugin,
	type: number,
	start: number,
	end: number,
	count = 200,
) {
	const all: Decoded[] = [];
	let token: string | undefined;
	do {
		const { samples, next } = await page(
			health,
			type,
			start,
			end,
			count,
			token,
		);
		all.push(...samples);
		token = next;
	} while (token !== undefined);
	return all;
}

async function changes(health: HealthPlugin, token: string) {
	const reader = new Reader(await call(health, CHANGES, tokenRequest(token)));
	const samples = Array.from({ length: reader.u32() }, () => sample(reader));
	equal(reader.u32(), 0, "Huawei can't tell what was deleted");
	const next = reader.optional();
	const flags = reader.u32();
	reader.finish();
	return { samples, next, flags };
}

async function newToken(health: HealthPlugin, types: number) {
	const reader = new Reader(await call(health, TOKEN, words(types, 0)));
	const token = reader.string();
	reader.finish();
	return token;
}

const fails = (promise: Promise<unknown>, code: number) =>
	rejects(
		promise,
		(error) => error instanceof PluginError && error.code === code,
	);

function record(
	dataType: { id: number },
	startTime: number,
	fields: Record<string, number>,
	rest: Partial<StoreRecord> = {},
): StoreRecord {
	return {
		dataType,
		dataSourceId: "watch",
		startTime,
		endTime: startTime,
		modifiedTime: startTime,
		fields,
		...rest,
	};
}

const points = healthStore.samplePointHelper;
const beat = (time: number, bpm: number, rest: Partial<StoreRecord> = {}) =>
	record(points.heartRate.DATA_TYPE, time, { bpm }, rest);
const activity = (
	time: number,
	step: number,
	calorie: number,
	distance: number,
) =>
	record(points.dailyActivities.DATA_TYPE, time, { step, calorie, distance }, {
		endTime: time + MINUTE,
	});

const NOON = Date.UTC(2026, 11, 1, 12);

Deno.test("a device without Huawei's health store says so", async () => {
	const health = plugin();
	global.canIUse = () => false;
	deepStrictEqual(new Reader(await call(health, AVAILABILITY)).u32(), 3);
	await fails(call(health, FEATURES), UNAVAILABLE);
	await fails(call(health, READ, readRequest(0, 1, 2, 1)), UNAVAILABLE);
	equal(kit.initialized, 0);
});

Deno.test("phones read activity, watches don't", async () => {
	deepStrictEqual(await mask(plugin(), FEATURES), [PHONE_TYPES, 0]);
	const watch = plugin("wearable");
	deepStrictEqual(await mask(watch, FEATURES), [WATCH_TYPES, 0]);
	await fails(call(watch, READ, readRequest(STEPS, 1, 2, 1)), INVALID_ARGUMENT);
});

Deno.test("grants are what Huawei says, and none before signing in", async () => {
	const health = plugin();
	kit.allowed = new Set([10, 21]);
	deepStrictEqual(await mask(health, GRANTED), [
		1 << HEART_RATE | 1 << SLEEP,
		EXACT,
	]);
	kit.signedIn = false;
	deepStrictEqual(await mask(health, GRANTED), [0, EXACT]);
	equal(kit.initialized, 1, "the kit is set up once");
});

Deno.test("asking answers what the user allowed, and nothing more", async () => {
	const health = plugin();
	kit.allowed.clear();
	kit.signedIn = false;
	kit.answer = [10];
	const both = words(1 << HEART_RATE | 1 << STEPS, 0);
	deepStrictEqual(await mask(health, REQUEST, both), [1 << HEART_RATE, EXACT]);

	kit.answer = { code: 1001502012, message: "The user canceled" };
	deepStrictEqual(await mask(health, REQUEST, both), [1 << HEART_RATE, EXACT]);
	kit.answer = { code: 401, message: "Parameter error" };
	await fails(call(health, REQUEST, both), NATIVE);
	await fails(call(health, REQUEST, words(0, 0)), INVALID_ARGUMENT);
	await fails(call(health, REQUEST, words(1 << 7, 0)), INVALID_ARGUMENT);
});

Deno.test("every type comes in the plugin's own unit, with its source", async () => {
	const health = plugin();
	kit.records = [
		beat(NOON, 61.5),
		record(points.restingHeartRate.DATA_TYPE, NOON, { restBpm: 52 }),
		record(points.heartRateVariability.DATA_TYPE, NOON, {
			heartRateVariabilityRMSSD: 43,
		}),
		record(points.bloodOxygenSaturation.DATA_TYPE, NOON, { spo2: 97 }),
		record(points.skinTemperature.DATA_TYPE, NOON, { skinTemperature: 33.4 }),
		activity(NOON, 88, 4200, 61.5),
	];
	const only = async (type: number) => {
		const samples = await readAll(health, type, NOON - DAY, NOON + DAY);
		equal(samples.length, 1);
		equal(samples[0].type, type);
		return samples[0];
	};
	const heart = await only(HEART_RATE);
	deepStrictEqual(heart, {
		id: `0:watch:${NOON}:${NOON}`,
		type: HEART_RATE,
		start: NOON,
		end: NOON,
		source: ["com.huawei.hmos.health", undefined, "HUAWEI WATCH 5"],
		value: [[NOON, 61.5]],
	});
	equal((await only(RESTING)).value, 52);
	equal((await only(RMSSD)).value, 43);
	equal((await only(OXYGEN)).value, 97);
	equal((await only(SKIN)).value, 33.4);
	const steps = await only(STEPS);
	deepStrictEqual([steps.value, steps.end - steps.start], [88, MINUTE]);
	equal((await only(CALORIES)).value, 4.2);
	equal((await only(DISTANCE)).value, 61.5);
});

Deno.test("a minute without steps is no step sample", async () => {
	const health = plugin();
	kit.records = [activity(NOON, 0, 1200, 0), activity(NOON + MINUTE, 7, 0, 4)];
	const starts = async (type: number) =>
		(await readAll(health, type, NOON, NOON + DAY, 1)).map((sample) =>
			sample.start
		);
	deepStrictEqual(await starts(STEPS), [NOON + MINUTE]);
	deepStrictEqual(await starts(CALORIES), [NOON]);
	deepStrictEqual(await starts(DISTANCE), [NOON + MINUTE]);
});

Deno.test("sleep keeps its stages, and a nap without any is sleep", async () => {
	const health = plugin();
	const { sleepRecord, sleepNapRecord } = healthStore.healthSequenceHelper;
	const segment = (from: number, to: number, sleepStatus: number) => ({
		startTime: NOON + from * MINUTE,
		endTime: NOON + to * MINUTE,
		sleepStatus,
	});
	kit.records = [
		{
			...record(sleepRecord.DATA_TYPE, NOON, {}),
			endTime: NOON + 60 * MINUTE,
			details: {
				sleepSegment: [
					segment(30, 40, 3),
					segment(0, 20, 2),
					segment(20, 30, 1),
					segment(40, 50, 4),
					segment(50, 50, 0),
					segment(50, 60, 6),
				],
			},
		},
		{
			...record(sleepNapRecord.DATA_TYPE, NOON + 300 * MINUTE, {}),
			endTime: NOON + 320 * MINUTE,
		},
	];
	const [night, nap] = await readAll(health, SLEEP, NOON, NOON + DAY);
	deepStrictEqual(night.value, [
		[NOON, NOON + 20 * MINUTE, 3],
		[NOON + 20 * MINUTE, NOON + 30 * MINUTE, 4],
		[NOON + 30 * MINUTE, NOON + 40 * MINUTE, 5],
		[NOON + 40 * MINUTE, NOON + 50 * MINUTE, 1],
		[NOON + 50 * MINUTE, NOON + 60 * MINUTE, 6],
	]);
	deepStrictEqual(nap.value, [[NOON + 300 * MINUTE, NOON + 320 * MINUTE, 2]]);
});

Deno.test("workouts name their activity, whichever way Huawei spells it", async () => {
	const health = plugin();
	const { DATA_TYPE, ...workouts } = healthStore.exerciseSequenceHelper;
	kit.records = Object.values(workouts).map((workout, index) => ({
		...record(DATA_TYPE, NOON + index * 60 * MINUTE, {}),
		endTime: NOON + index * 60 * MINUTE + 30 * MINUTE,
		exerciseType: workout.EXERCISE_TYPE,
	}));
	const samples = await readAll(health, EXERCISE, NOON, NOON + DAY);
	deepStrictEqual(samples.map((sample) => sample.value), [
		[2, 301, undefined],
		[4, 302, undefined],
		[6, 303, undefined],
		[0, 304, "padel"],
	]);
});

Deno.test("a long read crosses Huawei's 31 days, each record once", async () => {
	const health = plugin();
	const start = NOON - 100 * DAY;
	const expected: number[] = [];
	for (let time = start - DAY; time < NOON + DAY; time += 7 * 60 * MINUTE) {
		kit.records.push({
			...record(points.heartRate.DATA_TYPE, time, { bpm: 60 }),
			endTime: time + 30 * MINUTE,
		});
		if (time >= start && time < NOON) expected.push(time);
	}
	// One record starts just before a stretch ends and ends after it.
	const edge = start + 30 * DAY - MINUTE;
	kit.records.push({ ...beat(edge, 99), endTime: edge + 10 * MINUTE });
	expected.push(edge);
	expected.sort((a, b) => a - b);
	const samples = await readAll(health, HEART_RATE, start, NOON, 50);
	deepStrictEqual(samples.map((sample) => sample.start), expected);
	const again = await readAll(health, HEART_RATE, start, NOON, 50);
	deepStrictEqual(again, samples, "a repeated read is the same");
});

Deno.test("empty months are passed over in one call", async () => {
	const health = plugin();
	kit.records = [beat(NOON, 60)];
	const { samples, next } = await page(
		health,
		HEART_RATE,
		0,
		NOON + 1,
		200,
		`${NOON - 300 * DAY}:0`,
	);
	deepStrictEqual([samples.length, next], [1, undefined]);
	ok(kit.requests.length >= 10);
});

Deno.test("changes are the records written since, however old they are", async () => {
	const health = plugin();
	const wanted = 1 << HEART_RATE | 1 << STEPS | 1 << DISTANCE;
	const now = Date.now();
	kit.records = [beat(now - 3 * DAY, 50), activity(now - 2 * DAY, 10, 0, 5)];
	const token = await newToken(health, wanted | 1 << 7);
	const first = await changes(health, token);
	deepStrictEqual([first.samples.length, first.flags], [0, 0]);

	const [mask] = token.split(":");
	const since = now - 60 * MINUTE;
	// Measured two days ago, and only now synced from the watch.
	kit.records.push(beat(now - 2 * DAY, 71, { modifiedTime: now - MINUTE }));
	kit.records.push({
		...activity(now - 90 * MINUTE, 30, 100, 20),
		modifiedTime: now - MINUTE,
	});
	const seen: Decoded[] = [];
	let next = `${mask}:${since}`;
	let reply;
	do {
		reply = await changes(health, next);
		seen.push(...reply.samples);
		next = reply.next!;
	} while (reply.flags === HAS_MORE);
	deepStrictEqual(seen.map((sample) => [sample.type, sample.start]), [
		[HEART_RATE, now - 2 * DAY],
		[STEPS, now - 90 * MINUTE],
		[DISTANCE, now - 90 * MINUTE],
	]);
	deepStrictEqual((await changes(health, next)).samples, []);
	equal((await changes(health, `${mask}:${now - 25 * DAY}`)).flags, EXPIRED);
	await fails(changes(health, "nonsense"), INVALID_ARGUMENT);
});

Deno.test("a watch answers its latest record once, and keeps no changes", async () => {
	const health = plugin("wearable");
	kit.records = [beat(NOON - MINUTE, 60), beat(NOON, 64)];
	const since = async (time: number) =>
		(await readAll(health, HEART_RATE, time, NOON + DAY)).map((
			sample,
		) => [sample.start, sample.source]);
	deepStrictEqual(await since(NOON - DAY), [[NOON, [
		undefined,
		undefined,
		undefined,
	]]]);
	deepStrictEqual(await since(NOON - 400 * DAY), [[NOON, [
		undefined,
		undefined,
		undefined,
	]]]);
	deepStrictEqual(await since(NOON + 1), []);
	await fails(newToken(health, 1), UNAVAILABLE);
});

Deno.test("failures say whether permission is missing", async () => {
	const health = plugin();
	kit.allowed.clear();
	await fails(page(health, HEART_RATE, NOON, NOON + 1), PERMISSION_DENIED);
	kit.failNext = { code: 1002703001, message: "User privacy is not agreed" };
	await fails(page(health, HEART_RATE, NOON, NOON + 1), PERMISSION_DENIED);
	kit.failNext = { code: 1002700002, message: "Database processing error" };
	await fails(page(health, HEART_RATE, NOON, NOON + 1), NATIVE);
	await fails(call(health, WAIT, words(1, 0)), UNAVAILABLE);
	for (
		const bad of [
			readRequest(3, 1, 2, 1),
			readRequest(0, 2, 2, 1),
			readRequest(0, 1, 2, 0),
			readRequest(0, 1, 2, 1001),
			readRequest(0, 1, 2, 1, "x:1"),
			new ArrayBuffer(3),
		]
	) {
		await fails(call(health, READ, bad), INVALID_ARGUMENT);
	}
});
