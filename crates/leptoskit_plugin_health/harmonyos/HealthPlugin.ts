import type { common } from "@kit.AbilityKit";
import { deviceInfo } from "@kit.BasicServicesKit";
import { healthStore } from "@kit.HealthServiceKit";
import {
	CANCELLED,
	INVALID_ARGUMENT,
	NATIVE,
	NativeCall,
	NativePlugin,
	PERMISSION_DENIED,
	PluginError,
	UNAVAILABLE,
} from "../plugins";
import {
	activityCodes,
	encodeSample,
	Kind,
	KINDS,
	Source,
} from "./HealthRecords";
import type { Authorizations, HealthStore, StoreRecord } from "./HealthStore";
import { WireReader, WireWriter } from "./HealthWire";

// Wire codes shared with crates/leptoskit_plugin_health/src/{lib,types}.rs.
const METHOD_AVAILABILITY = 0;
const METHOD_FEATURES = 1;
const METHOD_GRANTED = 2;
const METHOD_REQUEST = 3;
const METHOD_READ = 4;
const METHOD_CHANGES_TOKEN = 5;
const METHOD_CHANGES = 6;
const METHOD_WAIT_FOR_CHANGE = 7;

const AVAILABLE = 0;
const UNSUPPORTED = 3;
const FLAG_EXACT = 4;
const FLAG_EXPIRED = 1;
const FLAG_HAS_MORE = 2;

const DAY = 24 * 60 * 60 * 1000;
/** Huawei answers 31 days a request; a day of that is kept for records that
 * start in the stretch and end after it. */
const LONGEST_READ = 30 * DAY;
const OVERLAP = DAY;
/** How far back a change is looked for: a watch may be synced days later. */
const LOOK_BACK = 7 * DAY;
const CHANGES_PER_PAGE = 500;

/** The user closed the authorization screen (Account Kit). */
const USER_CANCELLED = 1001502012;
/** No HUAWEI ID signed in, no account, HUAWEI Health never opened. */
const NOT_SET_UP = [1002702001, 1002702002, 1002703001];

declare function canIUse(capability: string): boolean;

/** Where a paged read goes on: a stretch's start and the records passed. */
interface Position {
	from: number;
	offset: number;
}

/**
 * Reads Huawei's Health Service Kit on HarmonyOS phones, tablets and watches.
 *
 * Huawei opens the kit to apps it has approved, on phones and tablets only in
 * the Chinese mainland, and a watch answers its latest record of a type
 * whatever time is asked for. Building needs Huawei's own SDK: the public
 * OpenHarmony one has no `@kit.HealthServiceKit`.
 */
export class HealthPlugin implements NativePlugin {
	readonly name = "health";
	readonly methods = [
		METHOD_AVAILABILITY,
		METHOD_FEATURES,
		METHOD_GRANTED,
		METHOD_REQUEST,
		METHOD_READ,
		METHOD_CHANGES_TOKEN,
		METHOD_CHANGES,
		METHOD_WAIT_FOR_CHANGE,
	];

	private context: common.Context;
	private readonly watch = deviceInfo.deviceType === "wearable";
	private ready: Promise<HealthStore> | undefined = undefined;
	private sources: Map<string, Promise<Source>> = new Map();
	private closed = false;

	constructor(context: common.Context) {
		this.context = context;
	}

	async invoke(call: NativeCall): Promise<ArrayBuffer> {
		if (this.closed) {
			throw new PluginError(CANCELLED);
		}

		const supported = canIUse("SystemCapability.Health.HealthStore");
		if (call.method === METHOD_AVAILABILITY) {
			return new WireWriter().u32(supported ? AVAILABLE : UNSUPPORTED).bytes();
		}
		if (!supported) {
			throw new PluginError(UNAVAILABLE);
		}

		try {
			return await this.answer(call.method, new WireReader(call.payload));
		} catch (error) {
			throw failure(error);
		}
	}

	close(): void {
		this.closed = true;
	}

	private async answer(
		method: number,
		request: WireReader,
	): Promise<ArrayBuffer> {
		switch (method) {
			case METHOD_FEATURES:
				return maskReply(this.supported(), 0);
			case METHOD_GRANTED:
				return maskReply(await this.granted(), FLAG_EXACT);
			case METHOD_REQUEST:
				return maskReply(await this.request(typesRequest(request)), FLAG_EXACT);
			case METHOD_READ:
				return this.read(request);
			case METHOD_CHANGES_TOKEN:
				return this.changesToken(typesRequest(request));
			case METHOD_CHANGES:
				return this.changes(request);
			default:
				// Huawei announces no changes; apps ask for them.
				throw new PluginError(UNAVAILABLE);
		}
	}

	private store(): Promise<HealthStore> {
		if (this.ready === undefined) {
			const store = healthStore as unknown as HealthStore;
			this.ready = store.init(this.context).then(
				() => store,
				(error: Error) => {
					this.ready = undefined;
					throw error;
				},
			);
		}
		return this.ready;
	}

	private async workouts(): Promise<Map<number, number>> {
		return activityCodes(await this.store());
	}

	private kinds(mask: number): Kind[] {
		return KINDS.filter((kind: Kind) =>
			(kind.onWatch || !this.watch) && (maskOf(kind) & mask) !== 0
		);
	}

	private supported(): number {
		return this.kinds(0xffffffff)
			.reduce((mask: number, kind: Kind) => mask | maskOf(kind), 0);
	}

	private async granted(): Promise<number> {
		const store = await this.store();
		const all = this.kinds(0xffffffff);
		try {
			return grantedMask(
				store,
				all,
				await store.getAuthorizations(reading(store, all)),
			);
		} catch (error) {
			if (NOT_SET_UP.includes(code(error))) {
				return 0;
			}
			throw error;
		}
	}

	private async request(mask: number): Promise<number> {
		const kinds = this.kinds(mask);
		if (kinds.length === 0) {
			throw new PluginError(INVALID_ARGUMENT);
		}

		const store = await this.store();
		try {
			await store.requestAuthorizations(
				this.context as common.UIAbilityContext,
				reading(store, kinds),
			);
		} catch (error) {
			if (code(error) !== USER_CANCELLED) {
				throw error;
			}
		}
		return this.granted();
	}

	private async read(request: WireReader): Promise<ArrayBuffer> {
		const type = request.u32();
		const start = request.i64();
		const end = request.i64();
		const count = request.u32();
		const token = request.optionalToken();
		request.finish();
		const kind = this.kinds(type < 32 ? 1 << type : 0)[0];
		if (kind === undefined || start >= end || count < 1 || count > 1000) {
			throw new PluginError(INVALID_ARGUMENT);
		}

		const position = token === undefined
			? { from: Math.max(start, 1), offset: 0 }
			: decodePosition(token.split(":"));
		const samples = new Samples(await this.workouts());
		let next: Position | undefined = position;
		while (next !== undefined && samples.count === 0) {
			next = await this.page(
				kind,
				next,
				end,
				count,
				async (record: StoreRecord) => {
					samples.add(record, type, await this.source(record.dataSourceId));
				},
			);
		}
		return samples
			.reply()
			.optionalString(
				next === undefined ? undefined : `${next.from}:${next.offset}`,
			)
			.bytes();
	}

	/**
	 * Hands `take` the records of one page that start in `position.from..end`,
	 * and answers where the next page starts.
	 */
	private async page(
		kind: Kind,
		position: Position,
		end: number,
		count: number,
		take: (record: StoreRecord) => Promise<void>,
	): Promise<Position | undefined> {
		if (position.from >= end) {
			return undefined;
		}

		const store = await this.store();
		const from = this.watch
			? Math.max(position.from, end - LONGEST_READ)
			: position.from;
		const until = Math.min(from + LONGEST_READ, end);
		const records = await store.readData(kind.request(store, {
			startTime: from,
			endTime: Math.min(until + OVERLAP, Math.max(until, Date.now())),
			count,
			offset: position.offset,
			sortOrder: 0,
		}));
		for (const record of records) {
			if (record.startTime >= from && record.startTime < until) {
				await take(record);
			}
		}
		if (this.watch) {
			return undefined;
		}

		const last = records.length < count ||
			records.every((record: StoreRecord) => record.startTime >= until);
		if (!last) {
			return { from, offset: position.offset + records.length };
		}
		return until < end ? { from: until, offset: 0 } : undefined;
	}

	/** Watches can't look up who recorded something. */
	private source(id: string): Promise<Source> {
		if (this.watch) {
			return Promise.resolve({});
		}

		let source = this.sources.get(id);
		if (source === undefined) {
			source = this.lookUpSource(id);
			this.sources.set(id, source);
			source.catch(() => this.sources.delete(id));
		}
		return source;
	}

	private async lookUpSource(id: string): Promise<Source> {
		const store = await this.store();
		const found = (await store.readDataSource({ dataSourceId: id }))[0];
		return {
			appId: found?.appInfo?.bundleName || undefined,
			appName: found?.appInfo?.appName || undefined,
			device: found?.deviceInfo?.name || found?.deviceInfo?.model || undefined,
		};
	}

	private changesToken(mask: number): ArrayBuffer {
		if (this.watch) {
			throw new PluginError(UNAVAILABLE);
		}

		const known = mask & this.supported();
		if (known === 0) {
			throw new PluginError(INVALID_ARGUMENT);
		}
		return new WireWriter()
			.string(changesPosition({ mask: known, since: Date.now() }))
			.bytes();
	}

	/**
	 * Huawei keeps no list of changes, but says when each record was written.
	 * This goes through the records of the days before the token and answers
	 * those written since. Deleted records can't be told.
	 */
	private async changes(request: WireReader): Promise<ArrayBuffer> {
		const token = decodeChanges(request.token());
		request.finish();
		const kinds = this.kinds(token.mask);
		if (kinds.length === 0) {
			throw new PluginError(INVALID_ARGUMENT);
		}

		const samples = new Samples(await this.workouts());
		const until = token.until ?? Date.now();
		const from = token.since - LOOK_BACK;
		if (until - from > LONGEST_READ) {
			return samples
				.reply()
				.u32(0)
				.optionalString(undefined)
				.u32(FLAG_EXPIRED)
				.bytes();
		}

		let index = token.kind ?? 0;
		let next: Position | undefined = { from, offset: token.offset ?? 0 };
		while (index < kinds.length && samples.count === 0) {
			const kind = kinds[index];
			next = await this.page(
				kind,
				next,
				until,
				CHANGES_PER_PAGE,
				async (record) => {
					if (
						record.modifiedTime <= token.since || record.modifiedTime > until
					) {
						return;
					}
					const source = await this.source(record.dataSourceId);
					for (const type of kind.codes) {
						if ((token.mask & (1 << type)) !== 0) {
							samples.add(record, type, source);
						}
					}
				},
			);
			if (next === undefined) {
				index += 1;
				next = { from, offset: 0 };
			}
		}

		const more = index < kinds.length;
		const following: ChangesPosition = more
			? {
				mask: token.mask,
				since: token.since,
				until,
				kind: index,
				offset: next.offset,
			}
			: { mask: token.mask, since: until };
		return samples
			.reply()
			.u32(0)
			.string(changesPosition(following))
			.u32(more ? FLAG_HAS_MORE : 0)
			.bytes();
	}
}

/** Collects samples and puts their number in front. */
class Samples {
	count = 0;
	private readonly writers: ArrayBuffer[] = [];
	private readonly activities: Map<number, number>;

	constructor(activities: Map<number, number>) {
		this.activities = activities;
	}

	add(record: StoreRecord, type: number, source: Source): void {
		const writer = new WireWriter();
		if (encodeSample(writer, record, type, source, this.activities)) {
			this.writers.push(writer.bytes());
			this.count += 1;
		}
	}

	reply(): WireWriter {
		const writer = new WireWriter().u32(this.count);
		this.writers.forEach((sample: ArrayBuffer) => writer.raw(sample));
		return writer;
	}
}

/** Where a pass over the changes since `since` stands. */
interface ChangesPosition {
	mask: number;
	since: number;
	until?: number;
	kind?: number;
	offset?: number;
}

function changesPosition(position: ChangesPosition): string {
	const parts = [position.mask, position.since];
	if (position.until !== undefined) {
		parts.push(position.until, position.kind ?? 0, position.offset ?? 0);
	}
	return parts.join(":");
}

function decodeChanges(token: string): ChangesPosition {
	const parts = numbers(token.split(":"));
	if (parts.length !== 2 && parts.length !== 5) {
		throw new PluginError(INVALID_ARGUMENT);
	}
	return {
		mask: parts[0],
		since: parts[1],
		until: parts[2],
		kind: parts[3],
		offset: parts[4],
	};
}

function decodePosition(parts: string[]): Position {
	const [from, offset] = numbers(parts);
	if (parts.length !== 2) {
		throw new PluginError(INVALID_ARGUMENT);
	}
	return { from, offset };
}

function numbers(parts: string[]): number[] {
	return parts.map((part: string) => {
		if (!/^\d{1,15}$/.test(part)) {
			throw new PluginError(INVALID_ARGUMENT);
		}
		return Number(part);
	});
}

function typesRequest(request: WireReader): number {
	const mask = request.u32();
	const flags = request.u32();
	request.finish();
	// The flags ask for Android's extra permissions, which Huawei has none of.
	if (mask === 0 || (flags & ~0b11) !== 0) {
		throw new PluginError(INVALID_ARGUMENT);
	}
	return mask;
}

function maskReply(mask: number, flags: number): ArrayBuffer {
	return new WireWriter().u32(mask).u32(flags).bytes();
}

function maskOf(kind: Kind): number {
	return kind.codes.reduce(
		(mask: number, type: number) => mask | (1 << type),
		0,
	);
}

function reading(store: HealthStore, kinds: Kind[]): Authorizations {
	return {
		readDataTypes: kinds.reduce(
			(types: Authorizations["readDataTypes"], kind: Kind) =>
				types.concat(kind.types(store)),
			[],
		),
		writeDataTypes: [],
	};
}

/** A kind is readable once any of its types is: sleep without naps, say. */
function grantedMask(
	store: HealthStore,
	kinds: Kind[],
	granted: Authorizations,
): number {
	const ids = new Set(granted.readDataTypes.map((type) => type.id));
	return kinds
		.filter((kind: Kind) => kind.types(store).some((type) => ids.has(type.id)))
		.reduce((mask: number, kind: Kind) => mask | maskOf(kind), 0);
}

function code(error: unknown): number {
	return Number((error as { code?: number | string } | undefined)?.code ?? 0);
}

function failure(error: unknown): PluginError {
	if (error instanceof PluginError) {
		return error;
	}

	const number = code(error);
	console.warn(
		`health: ${number} ${(error as Error | undefined)?.message ?? error}`,
	);
	if (number === 201 || NOT_SET_UP.includes(number)) {
		return new PluginError(PERMISSION_DENIED);
	}
	return new PluginError(number === 801 ? UNAVAILABLE : NATIVE);
}
