import { assertEquals } from "jsr:@std/assert@1";
import { classify, type Policy } from "../scripts/policy.ts";

const policy: Policy = {
	duration: {
		warn: { percent: 10, absolute: 5 },
		fail: { percent: 25, absolute: 15 },
	},
	startup: {
		warn: { percent: 15, absolute: 10 },
		fail: { percent: 30, absolute: 25 },
	},
	bytes: {
		warn: { percent: 2, absolute: 1024 },
		fail: { percent: 10, absolute: 5120 },
	},
	memory: {
		warn: { percent: 20, absolute: 2_097_152 },
		fail: { percent: 50, absolute: 5_242_880 },
	},
	throughput: {
		warn: { percent: 8, absolute: 500 },
		fail: { percent: 20, absolute: 1500 },
	},
	build: {
		warn: { percent: 10, absolute: 100 },
		fail: { percent: 30, absolute: 500 },
	},
	count: {
		warn: { percent: 10, absolute: 1000 },
		fail: { percent: 25, absolute: 5000 },
	},
	latency: {
		warn: { percent: 10, absolute: 0.05 },
		fail: { percent: 25, absolute: 0.25 },
	},
	tail: {
		warn: { percent: 25, absolute: 0.5 },
		fail: { percent: 60, absolute: 2 },
	},
	instructions: {
		warn: { percent: 2, absolute: 10_000 },
		fail: { percent: 10, absolute: 50_000 },
	},
	gate: {
		warn: { percent: 0, absolute: 1 },
		fail: { percent: 0, absolute: 1 },
	},
};

Deno.test("a regression needs both the percent and the absolute threshold", () => {
	// 20% slower but only 3 ms absolute: under the 5 ms warn floor.
	assertEquals(
		classify("t", "t", "ms", "duration", 15, 18, policy).status,
		"ok",
	);
	// 20% slower and 6 ms absolute: over warn (10%/5ms), under fail.
	assertEquals(
		classify("t", "t", "ms", "duration", 30, 36, policy).status,
		"warn",
	);
	// 30% slower and 30 ms absolute: over fail (25%/15ms).
	assertEquals(
		classify("t", "t", "ms", "duration", 100, 130, policy).status,
		"fail",
	);
});

Deno.test("direction says which way head moved, whatever the sign", () => {
	// Durations count down: an increase is worse, a decrease better.
	assertEquals(
		classify("t", "t", "ms", "duration", 5.4, 6.1, policy).direction,
		"worse",
	);
	assertEquals(
		classify("t", "t", "ms", "duration", 100, 80, policy).direction,
		"better",
	);
	// Throughput counts up: the same signs flip their meaning.
	assertEquals(
		classify("t", "t", "per-sec", "throughput", 1000, 1200, policy).direction,
		"better",
	);
	assertEquals(
		classify("t", "t", "per-sec", "throughput", 1200, 1000, policy).direction,
		"worse",
	);
	// No movement is not a direction either way.
	assertEquals(
		classify("t", "t", "ms", "duration", 42, 42, policy).direction,
		"unchanged",
	);
});

Deno.test("higher-is-better metrics invert the comparison", () => {
	// Throughput dropped 25% (2,000 → 1,500): over fail (20%/1500? no —
	// absolute delta is 500, under 1500, over 8%/500 warn).
	assertEquals(
		classify("t", "t", "per-sec", "throughput", 2000, 1500, policy).status,
		"warn",
	);
	// A large absolute drop crosses fail.
	assertEquals(
		classify("t", "t", "per-sec", "throughput", 10000, 6000, policy).status,
		"fail",
	);
	// An increase is fine.
	assertEquals(
		classify("t", "t", "per-sec", "throughput", 1000, 2000, policy).status,
		"improved",
	);
});

Deno.test("improvements beyond the warn threshold are marked improved", () => {
	assertEquals(
		classify("t", "t", "ms", "duration", 100, 80, policy).status,
		"improved",
	);
	assertEquals(
		classify("t", "t", "ms", "duration", 100, 97, policy).status,
		"ok",
	);
});

Deno.test("missing base or head is reported, not guessed", () => {
	assertEquals(
		classify("t", "t", "ms", "duration", undefined, 10, policy).status,
		"missing",
	);
	assertEquals(
		classify("t", "t", "ms", "duration", 10, undefined, policy).status,
		"missing",
	);
	// With a side missing there is no direction to mark either.
	assertEquals(
		classify("t", "t", "ms", "duration", undefined, 10, policy).direction,
		null,
	);
});

Deno.test("transfer bytes are deterministic, so their floors are tight", () => {
	// Identical sources differ by a few bytes of gzip framing at most.
	assertEquals(
		classify("t", "t", "bytes", "bytes", 64_000, 64_040, policy).status,
		"ok",
	);
	// 5 KB of extra wasm on a 64 KB payload (+8%) is a warning worth reading.
	assertEquals(
		classify("t", "t", "bytes", "bytes", 64_000, 69_000, policy).status,
		"warn",
	);
	// 10% and 5 KB cross both fail thresholds.
	assertEquals(
		classify("t", "t", "bytes", "bytes", 64_000, 71_000, policy).status,
		"fail",
	);
});

Deno.test("heap readings wobble, so memory floors are generous", () => {
	// Identical builds have been observed ±1.1 MB apart on a 6 MB heap.
	assertEquals(
		classify("t", "t", "bytes", "memory", 5_760_000, 6_900_000, policy).status,
		"ok",
	);
	// Doubling the heap is a regression whatever the noise.
	assertEquals(
		classify("t", "t", "bytes", "memory", 5_760_000, 12_000_000, policy).status,
		"fail",
	);
});

Deno.test("a gate fails on any non-zero head, whatever the base", () => {
	assertEquals(classify("g", "g", "count", "gate", 0, 0, policy).status, "ok");
	assertEquals(
		classify("g", "g", "count", "gate", 0, 1, policy).status,
		"fail",
	);
	// Still failing, even though head improved on base.
	assertEquals(
		classify("g", "g", "count", "gate", 5, 2, policy).status,
		"fail",
	);
	assertEquals(
		classify("g", "g", "count", "gate", 3, 0, policy).status,
		"improved",
	);
});

Deno.test("instructions regress on small, real moves", () => {
	// 3% more instructions on a 4M-instruction step warns.
	assertEquals(
		classify("i", "i", "count", "instructions", 4_000_000, 4_120_000, policy)
			.status,
		"warn",
	);
	// 12% more fails.
	assertEquals(
		classify("i", "i", "count", "instructions", 4_000_000, 4_480_000, policy)
			.status,
		"fail",
	);
});

Deno.test("a sub-millisecond frame cost can still regress", () => {
	// 1.2 ms to 1.6 ms per scroll step: 33% and 0.4 ms, over the fail line.
	assertEquals(
		classify("l", "l", "ms", "latency", 1.2, 1.6, policy).status,
		"fail",
	);
	// 1.2 ms to 1.24 ms is noise.
	assertEquals(
		classify("l", "l", "ms", "latency", 1.2, 1.24, policy).status,
		"ok",
	);
});

Deno.test("a regression has to move the best sample too", () => {
	// Both sides split between a fast and a slow mode, and the head drew more
	// slow samples: the median moved 25%, the fastest sample did not.
	assertEquals(
		classify(
			"t",
			"t",
			"per-sec",
			"throughput",
			101_000_000,
			76_000_000,
			policy,
			{
				base: { min: 58_000_000, max: 103_000_000 },
				head: { min: 42_000_000, max: 103_000_000 },
			},
		).status,
		"ok",
	);
	// A slower build slows every sample, the fastest included.
	assertEquals(
		classify("t", "t", "ms", "duration", 100, 130, policy, {
			base: { min: 95, max: 110 },
			head: { min: 124, max: 140 },
		}).status,
		"fail",
	);
	// The best sample moved past warn but not fail: the regression is a
	// warning.
	assertEquals(
		classify("t", "t", "ms", "duration", 100, 130, policy, {
			base: { min: 95, max: 110 },
			head: { min: 107, max: 140 },
		}).status,
		"warn",
	);
	// A best sample that improved confirms no regression.
	assertEquals(
		classify("t", "t", "ms", "duration", 100, 130, policy, {
			base: { min: 95, max: 110 },
			head: { min: 60, max: 140 },
		}).status,
		"ok",
	);
});

Deno.test("an improvement has to move the best sample too", () => {
	assertEquals(
		classify("t", "t", "ms", "duration", 100, 80, policy, {
			base: { min: 78, max: 120 },
			head: { min: 77, max: 90 },
		}).status,
		"ok",
	);
	assertEquals(
		classify("t", "t", "ms", "duration", 100, 80, policy, {
			base: { min: 95, max: 120 },
			head: { min: 76, max: 90 },
		}).status,
		"improved",
	);
});
