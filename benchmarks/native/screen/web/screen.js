// The browser side of the screen benchmark: the same screens the native
// guest renders, measured in the page so no protocol round trip sits inside
// a timed region.
//
// `window.__screen` is what the harness calls. Every scenario checks the DOM
// it expects before its time counts, so a broken build fails rather than
// posting a fast number.
import init, { step } from "./pkg/leptoskit_bench_screen.js";

const ITEM_HEIGHT = 72;
const FEED_ITEMS = 10_000;

/** A macrotask: every microtask the step queued, leptoskit's render included, has run. */
const macrotask = () =>
	new Promise((resolve) => {
		const channel = new MessageChannel();
		channel.port1.onmessage = () => resolve();
		channel.port2.postMessage(null);
	});
const frame = () =>
	new Promise((resolve) => requestAnimationFrame(() => resolve()));
const byTest = (id) => document.querySelector(`[data-testid="${id}"]`);

/** Waits for `check` to hold after `act`, then forces style and layout. Returns ms. */
async function timed(act, check, what) {
	await frame();
	const start = performance.now();
	act();

	for (let attempt = 0; attempt < 50; attempt += 1) {
		await macrotask();

		if (check()) {
			document.body.getBoundingClientRect();
			return performance.now() - start;
		}
	}

	throw new Error(`${what}: the page never showed the expected state`);
}

function run(name) {
	if (!step(name)) throw new Error(`the screen refused the step ${name}`);
}

function cards() {
	return byTest("cards");
}

function cardsShown(count, marked) {
	const list = cards();
	if (!list || list.children.length !== count) return false;
	if (count === 0) return true;
	const last = list.lastElementChild.textContent;
	const tenth = list.children[9].textContent;
	return last.startsWith(marked ? "Card 1000 !" : "Card 1000Subtitle") &&
		tenth.startsWith(marked ? "Card 10 !" : "Card 10Subtitle");
}

function tile0() {
	const ticker = byTest("ticker");
	return ticker?.firstElementChild?.firstElementChild?.textContent ?? null;
}

function feedList() {
	return byTest("feed");
}

/**
 * Whether the feed's items fill its viewport at the current scroll offset,
 * each titled with the index its position gives it. Returns null when they
 * do, or what is missing.
 */
function feedGap() {
	const list = feedList();
	if (!list) return "the feed is not shown";
	const content = list.firstElementChild;
	if (!content) return "the feed has no content";
	const top = list.scrollTop;
	const bottom = top + list.clientHeight;
	const items = [];

	for (const item of content.children) {
		items.push([item.offsetTop, item.offsetTop + item.offsetHeight, item]);
	}

	items.sort((left, right) => left[0] - right[0]);
	let reached = top;

	for (const [start, end, item] of items) {
		if (end <= reached) continue;
		if (start > reached + 0.5) break;
		const index = Math.round(start / ITEM_HEIGHT);
		const text = item.textContent;

		if (!text.startsWith(`Item ${index}This`)) {
			return `the item at ${start}px reads ${
				JSON.stringify(text.slice(0, 24))
			}, expected Item ${index}`;
		}

		reached = end;
		if (reached >= bottom) return null;
	}

	return `blank from ${reached}px to ${bottom}px at offset ${top} (${items.length} items built)`;
}

const MOTIONS = {
	drag: (index) => (index + 1) * 25,
	fling: (index) => (index + 1) * 133,
	jump: (index) => ((index + 1) * 104_729) % (FEED_ITEMS * ITEM_HEIGHT - 2_000),
};

window.__screen = {
	ready: init().then(frame),

	/** Creates, marks, and clears 1,000 cards; ms for each. */
	async cards() {
		const create = await timed(
			() => run("create-cards"),
			() => cardsShown(1000, false),
			"create cards",
		);
		const mark = await timed(
			() => run("mark-cards"),
			() => cardsShown(1000, true),
			"mark cards",
		);
		const clear = await timed(
			() => run("clear-cards"),
			() => cardsShown(0, false),
			"clear cards",
		);
		return { create, mark, clear };
	},

	/** Mean ms of `frames` ticker frames, each rewriting 300 labels. */
	async ticker(frames) {
		let total = 0;
		let expected = 1;
		total += await timed(
			() => run("tick"),
			() => tile0() === String(expected),
			"first tick",
		);

		for (let index = 1; index < frames; index += 1) {
			expected += 1;
			const want = String(expected);
			total += await timed(() => run("tick"), () => tile0() === want, "tick");
		}

		return total / frames;
	},

	/** Shows the feed at the top; ms. */
	async showFeed() {
		return await timed(
			() => run("show-feed"),
			() => feedList() !== null && feedGap() === null,
			"show feed",
		);
	},

	/**
	 * Scrolls the feed `steps` times by `motion`, each step delivered as the
	 * browser delivers a scroll and timed until the window at the new offset
	 * is in the DOM and laid out. Returns the mean and worst step in ms and
	 * the steps that left a blank.
	 */
	async scrollSteps(motion, steps) {
		const list = feedList();
		const offsetAt = MOTIONS[motion];
		const times = [];
		let blanks = 0;
		let firstBlank = null;

		for (let index = 0; index < steps; index += 1) {
			const offset = offsetAt(index);
			const time = await timed(
				() => {
					list.scrollTop = offset;
					list.dispatchEvent(new Event("scroll"));
				},
				() => {
					const content = list.firstElementChild;
					const first = content?.firstElementChild;
					// The window has moved once its first item is at or above the
					// offset and its last reaches past the viewport.
					return first !== null && first !== undefined &&
						first.offsetTop <= list.scrollTop &&
						content.lastElementChild.offsetTop + ITEM_HEIGHT >=
							list.scrollTop + list.clientHeight;
				},
				`${motion} step ${index}`,
			);
			times.push(time);
			const gap = feedGap();

			if (gap !== null) {
				blanks += 1;
				firstBlank ??= gap;
			}
		}

		return {
			mean: times.reduce((sum, value) => sum + value, 0) / times.length,
			worst: Math.max(...times),
			blanks,
			firstBlank,
		};
	},

	/**
	 * Scrolls the feed by `perFrame` px on each animation frame for `frames`
	 * frames, the way a fling moves a scroll view ahead of the app: each
	 * frame is checked twice, once as the app left it, and once at the new
	 * offset before the app hears of the scroll, which is what the
	 * compositor shows. Counts the frames with a blank in either.
	 */
	async fling(perFrame, frames) {
		const list = feedList();
		list.scrollTop = 0;
		await frame();
		await frame();
		let blanks = 0;
		let firstBlank = null;
		const intervals = [];
		let previous = performance.now();

		for (let index = 0; index < frames; index += 1) {
			await frame();
			const now = performance.now();
			intervals.push(now - previous);
			previous = now;
			const settled = feedGap();
			list.scrollTop = list.scrollTop + perFrame;
			const ahead = feedGap();

			if (settled !== null || ahead !== null) {
				blanks += 1;
				firstBlank ??= settled ?? ahead;
			}
		}

		intervals.sort((left, right) => left - right);
		return {
			blanks,
			firstBlank,
			p50: intervals[Math.floor(intervals.length / 2)],
			p95: intervals[Math.floor(intervals.length * 0.95)],
		};
	},
};
