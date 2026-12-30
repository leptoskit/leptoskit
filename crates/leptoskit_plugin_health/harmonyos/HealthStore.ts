// The part of Huawei's `healthStore` this plugin uses, written out so that
// the mapping can be tested without a device.
// https://developer.huawei.com/consumer/en/doc/harmonyos-references/health-api-healthstore
import type { common } from "@kit.AbilityKit";

export interface StoreType {
	readonly id: number;
	readonly name?: string;
}

/** What every record has in common. Times are Unix milliseconds. */
export interface StoreRecord {
	dataType: StoreType;
	dataSourceId: string;
	startTime: number;
	endTime: number;
	/** When the record was written or last changed. */
	modifiedTime: number;
	/** Sample points: the measurements, by field name. */
	fields?: Record<string, number | undefined>;
	/** Sleep and workouts: totals, by field name. */
	summaries?: Record<string, unknown>;
	details?: { sleepSegment?: SleepSegment[] };
	/** Workouts only. */
	exerciseType?: StoreType;
}

export interface SleepSegment {
	startTime: number;
	endTime: number;
	/**
	 * 0 unknown, 1 deep, 2 light, 3 REM, 4 awake, 5 nap, 6 in bed,
	 * 7 asleep as entered by hand.
	 */
	sleepStatus: number;
}

export interface StoreSource {
	deviceInfo?: { name?: string; model?: string };
	appInfo?: { bundleName?: string; appName?: string };
}

/** One request's bounds and page; a request may span 31 days at most. */
export interface StoreRange {
	startTime: number;
	endTime: number;
	count: number;
	offset: number;
	/** 0 is oldest first. */
	sortOrder: number;
}

export interface Authorizations {
	readDataTypes: StoreType[];
	writeDataTypes: StoreType[];
}

type TypeHelper = Record<string, { DATA_TYPE: StoreType } | undefined>;

export interface HealthStore {
	readonly samplePointHelper: TypeHelper;
	readonly healthSequenceHelper: TypeHelper;
	readonly exerciseSequenceHelper:
		& { DATA_TYPE: StoreType }
		& Record<string, { EXERCISE_TYPE?: StoreType } | undefined>;
	init(context: common.Context): Promise<void>;
	requestAuthorizations(
		context: common.UIAbilityContext,
		request: Authorizations,
	): Promise<Authorizations>;
	getAuthorizations(request: Authorizations): Promise<Authorizations>;
	readData(
		request: StoreRange & Record<string, unknown>,
	): Promise<StoreRecord[]>;
	readDataSource(request: { dataSourceId: string }): Promise<StoreSource[]>;
}
