// How Huawei's records become the plugin's samples. Codes are shared with
// crates/leptoskit_plugin_health/src/{types,records}.rs.
import type {
	HealthStore,
	SleepSegment,
	StoreRange,
	StoreRecord,
	StoreType,
} from "./HealthStore";
import type { WireWriter } from "./HealthWire";

export const HEART_RATE = 0;
export const RESTING_HEART_RATE = 1;
export const HRV_RMSSD = 2;
export const STEPS = 4;
export const SLEEP = 5;
export const OXYGEN_SATURATION = 6;
export const EXERCISE = 8;
export const SKIN_TEMPERATURE = 9;
export const ACTIVE_CALORIES = 10;
export const DISTANCE = 11;

const ACTIVITY_OTHER = 0;
const STAGE_ASLEEP = 2;
/** By Huawei's `sleepStatus`. */
const STAGES = [0, 4, 3, 5, 1, STAGE_ASLEEP, 6, STAGE_ASLEEP];

/** Workout names of `exerciseSequenceHelper`, by the activity they are. */
const ACTIVITIES: [number, string[]][] = [
	[1, ["walking", "indoorWalking"]],
	[2, ["running", "indoorRunning", "trailRunning"]],
	[3, ["cycling", "indoorCycling", "spinning", "bmx"]],
	[4, ["openWaterSwim", "poolSwim"]],
	[5, ["hiking", "mountainHike"]],
	[6, ["strengthTraining"]],
	[9, ["rowing", "rower"]],
	[10, ["elliptical"]],
	[13, ["pilates"]],
];

/** Records Huawei keeps together, and the data types they hold. */
export interface Kind {
	readonly codes: number[];
	/** Whether a watch can read it; a watch keeps no activity records. */
	readonly onWatch: boolean;
	/** Huawei's own types, for permission; empty when the device has none. */
	types(store: HealthStore): StoreType[];
	request(
		store: HealthStore,
		range: StoreRange,
	): StoreRange & Record<string, unknown>;
}

function samplePoint(name: string, codes: number[], onWatch = true): Kind {
	const types = (store: HealthStore) =>
		present([store.samplePointHelper[name]?.DATA_TYPE]);
	return {
		codes,
		onWatch,
		types,
		request: (store, range) => ({
			...range,
			samplePointDataType: types(store)[0],
		}),
	};
}

function sleepTypes(store: HealthStore): StoreType[] {
	const helper = store.healthSequenceHelper;
	return present([
		helper.sleepRecord?.DATA_TYPE,
		helper.sleepNapRecord?.DATA_TYPE,
	]);
}

export const KINDS: Kind[] = [
	samplePoint("heartRate", [HEART_RATE]),
	samplePoint("restingHeartRate", [RESTING_HEART_RATE]),
	samplePoint("heartRateVariability", [HRV_RMSSD]),
	// A minute of activity: steps, calories and distance in one record.
	samplePoint("dailyActivities", [STEPS, ACTIVE_CALORIES, DISTANCE], false),
	{
		codes: [SLEEP],
		onWatch: true,
		types: sleepTypes,
		request: (store, range) => ({
			...range,
			healthSequenceDataType: sleepTypes(store),
			readOptions: { withDetails: true },
		}),
	},
	samplePoint("bloodOxygenSaturation", [OXYGEN_SATURATION]),
	{
		codes: [EXERCISE],
		onWatch: true,
		types: (store) => present([store.exerciseSequenceHelper.DATA_TYPE]),
		// `null` asks for every sort of workout.
		request: (_store, range) => ({ ...range, exerciseType: null }),
	},
	samplePoint("skinTemperature", [SKIN_TEMPERATURE]),
];

function present<T>(values: (T | undefined)[]): T[] {
	return values.filter((value): value is T => value !== undefined);
}

/** Who recorded a sample, as far as Huawei says. */
export interface Source {
	appId?: string;
	appName?: string;
	device?: string;
}

/**
 * Writes `record` as a sample of type `code`. Answers false, writing nothing,
 * when it holds no such measurement: a minute without a step is no sample.
 */
export function encodeSample(
	writer: WireWriter,
	record: StoreRecord,
	code: number,
	source: Source,
	activities: Map<number, number>,
): boolean {
	const value = measured(record, code);
	if (value === undefined) {
		return false;
	}

	// Huawei gives records no ID. One source has one record of a type at a
	// time, and these don't change when a record is corrected.
	writer
		.string(
			`${code}:${record.dataSourceId}:${record.startTime}:${record.endTime}`,
		)
		.u32(code)
		.i64(record.startTime)
		.i64(record.endTime)
		.optionalString(source.appId)
		.optionalString(source.appName)
		.optionalString(source.device);

	if (code === HEART_RATE) {
		writer.u32(1).i64(record.startTime).f64(value);
	} else if (code === STEPS) {
		writer.i64(value);
	} else if (code === SLEEP) {
		const stages = sleepStages(record);
		writer.u32(stages.length);
		for (const stage of stages) {
			writer
				.i64(stage.startTime)
				.i64(stage.endTime)
				.u32(STAGES[stage.sleepStatus] ?? 0);
		}
	} else if (code === EXERCISE) {
		const type = record.exerciseType;
		const activity = activities.get(type?.id ?? -1) ?? ACTIVITY_OTHER;
		writer
			.u32(activity)
			.u32(type?.id ?? 0)
			// The name says what an activity without a code of its own was.
			.optionalString(activity === ACTIVITY_OTHER ? type?.name : undefined);
	} else {
		writer.f64(value);
	}
	return true;
}

/** The measurement in the plugin's unit; sessions answer 0. */
function measured(record: StoreRecord, code: number): number | undefined {
	const fields = record.fields ?? {};
	switch (code) {
		case HEART_RATE:
			return positive(fields.bpm);
		case RESTING_HEART_RATE:
			return positive(fields.restBpm);
		case HRV_RMSSD:
			return positive(fields.heartRateVariabilityRMSSD);
		case STEPS:
			return positive(Math.round(fields.step ?? 0));
		case OXYGEN_SATURATION:
			return positive(fields.spo2);
		case SKIN_TEMPERATURE:
			return positive(fields.skinTemperature);
		case ACTIVE_CALORIES:
			// Huawei counts calories, the plugin kilocalories.
			return positive((fields.calorie ?? 0) / 1000);
		case DISTANCE:
			return positive(fields.distance);
		case SLEEP:
		case EXERCISE:
			return 0;
		default:
			return undefined;
	}
}

function positive(value: number | undefined): number | undefined {
	return value !== undefined && Number.isFinite(value) && value > 0
		? value
		: undefined;
}

/** The stages in order, or the whole record when it says only "slept". */
function sleepStages(record: StoreRecord): SleepSegment[] {
	const segments = (record.details?.sleepSegment ?? [])
		.filter((segment) => segment.endTime > segment.startTime)
		.sort((a, b) => a.startTime - b.startTime);
	if (segments.length > 0) {
		return segments;
	}

	const asleep = Number(record.summaries?.fallAsleepTime ?? 0);
	const awake = Number(record.summaries?.wakeupTime ?? 0);
	const known = asleep > 0 && awake > asleep;
	return [{
		startTime: known ? asleep : record.startTime,
		endTime: known ? awake : record.endTime,
		sleepStatus: 7,
	}];
}

/** Our activity code for each of Huawei's workout types this device knows. */
export function activityCodes(store: HealthStore): Map<number, number> {
	const helper = store.exerciseSequenceHelper;
	const codes = new Map<number, number>();
	for (const [code, names] of ACTIVITIES) {
		for (const name of names) {
			// Later additions, such as `StrengthTraining`, are capitalized.
			const capitalized = name[0].toUpperCase() + name.slice(1);
			const type = (helper[name] ?? helper[capitalized])?.EXERCISE_TYPE;
			if (type !== undefined) {
				codes.set(type.id, code);
			}
		}
	}
	return codes;
}
