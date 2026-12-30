// A made-up `@kit.HealthServiceKit`, following Huawei's reference: `init`
// first, 31 days a request at most, 201 without permission, and on a watch
// the latest record alone, whatever time is asked for.
import type { StoreRecord, StoreType } from "../HealthStore";

export interface KitError {
	code: number;
	message: string;
}

const LONGEST = 31 * 24 * 60 * 60 * 1000;

const type = (id: number, name: string) => ({ DATA_TYPE: { id, name } });
const workout = (id: number, name: string) => ({ EXERCISE_TYPE: { id, name } });

export const kit = {
	records: [] as StoreRecord[],
	/** IDs of the types the user allowed. */
	allowed: new Set<number>(),
	/** What the user allows when asked, or why asking fails. */
	answer: [] as number[] | KitError,
	signedIn: true,
	watch: false,
	/** Thrown by the next read. */
	failNext: undefined as KitError | undefined,
	initialized: 0,
	requests: [] as Record<string, unknown>[],
	reset(): void {
		this.records = [];
		this.allowed = new Set([10, 11, 12, 13, 14, 15, 20, 21, 30]);
		this.answer = [];
		this.signedIn = true;
		this.watch = false;
		this.failNext = undefined;
		this.initialized = 0;
		this.requests = [];
	},
};

function fail(code: number, message: string): never {
	throw Object.assign(new Error(message), { code });
}

function ready(): void {
	if (kit.initialized === 0) fail(1002700001, "init was not called");
	if (!kit.signedIn) fail(1002702001, "not logged in");
}

interface Authorizations {
	readDataTypes: StoreType[];
	writeDataTypes: StoreType[];
}

interface Read {
	startTime: number;
	endTime: number;
	count: number;
	offset: number;
	sortOrder: number;
	samplePointDataType?: StoreType;
	healthSequenceDataType?: StoreType[];
	exerciseType?: null;
	readOptions?: { withDetails: boolean };
}

export const healthStore = {
	samplePointHelper: {
		heartRate: type(10, "heartRate"),
		restingHeartRate: type(11, "restingHeartRate"),
		heartRateVariability: type(12, "heartRateVariability"),
		dailyActivities: type(13, "dailyActivities"),
		bloodOxygenSaturation: type(14, "bloodOxygenSaturation"),
		skinTemperature: type(15, "skinTemperature"),
	},
	healthSequenceHelper: {
		sleepRecord: type(20, "sleepRecord"),
		sleepNapRecord: type(21, "sleepNapRecord"),
	},
	exerciseSequenceHelper: {
		...type(30, "exerciseSequence"),
		running: workout(301, "running"),
		poolSwim: workout(302, "poolSwim"),
		StrengthTraining: workout(303, "strengthTraining"),
		padel: workout(304, "padel"),
	},
	init(_context: unknown): Promise<void> {
		kit.initialized += 1;
		return Promise.resolve();
	},
	// deno-lint-ignore require-await
	async getAuthorizations(request: Authorizations): Promise<Authorizations> {
		ready();
		return {
			readDataTypes: request.readDataTypes.filter((t) => kit.allowed.has(t.id)),
			writeDataTypes: [],
		};
	},
	// deno-lint-ignore require-await
	async requestAuthorizations(
		_context: unknown,
		request: Authorizations,
	): Promise<Authorizations> {
		if (!Array.isArray(kit.answer)) {
			fail(kit.answer.code, kit.answer.message);
		}
		kit.signedIn = true;
		const allowed = kit.answer;
		allowed.forEach((id) => kit.allowed.add(id));
		return {
			readDataTypes: request.readDataTypes.filter((t) =>
				allowed.includes(t.id)
			),
			writeDataTypes: [],
		};
	},
	// deno-lint-ignore require-await
	async readData(request: Read): Promise<StoreRecord[]> {
		ready();
		kit.requests.push({ ...request });
		if (kit.failNext !== undefined) {
			const { code, message } = kit.failNext;
			kit.failNext = undefined;
			fail(code, message);
		}
		if (
			request.startTime <= 0 || request.endTime < request.startTime ||
			request.endTime - request.startTime > LONGEST
		) {
			fail(401, "Parameter error");
		}

		const types = request.samplePointDataType !== undefined
			? [request.samplePointDataType]
			: request.healthSequenceDataType ??
				[healthStore.exerciseSequenceHelper.DATA_TYPE];
		if (!types.some((t) => kit.allowed.has(t.id))) {
			fail(201, "Permission verification failed");
		}
		const found = kit.records
			.filter((record) => types.some((t) => t.id === record.dataType.id))
			.sort((a, b) => a.startTime - b.startTime)
			.map((record) =>
				request.readOptions?.withDetails === true
					? record
					: { ...record, details: undefined }
			);
		if (kit.watch) {
			return found.slice(-1);
		}
		return found
			.filter((record) =>
				record.startTime >= request.startTime &&
				record.endTime <= request.endTime
			)
			.slice(request.offset, request.offset + request.count);
	},
	// deno-lint-ignore require-await
	async readDataSource(request: { dataSourceId: string }) {
		ready();
		if (kit.watch) fail(1002700001, "System internal error");
		return request.dataSourceId === "watch"
			? [{
				dataSourceId: "watch",
				deviceInfo: { uniqueId: "w", name: "HUAWEI WATCH 5" },
				appInfo: { bundleName: "com.huawei.hmos.health", appName: "" },
			}]
			: [];
	},
};
