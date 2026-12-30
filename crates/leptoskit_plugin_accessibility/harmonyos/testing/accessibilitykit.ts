// A scriptable stand-in for the slice of `@kit.AccessibilityKit` the plugin
// uses, so Deno tests can turn on a screen reader that does not exist.
type Listener = (open: boolean) => void;

/** The simulated screen reader. Tests call `turn`, and read `heard`. */
export const reader = {
	open: false,
	fails: false,
	listeners: new Set<Listener>(),
	heard: [] as accessibility.EventInfo[],
	reset(): void {
		this.open = false;
		this.fails = false;
		this.listeners.clear();
		this.heard = [];
	},
	turn(open: boolean): void {
		this.open = open;
		this.listeners.forEach((listener) => listener(open));
	},
};

// deno-lint-ignore no-namespace
export namespace accessibility {
	export class EventInfo {
		textAnnouncedForAccessibility?: string;
		constructor(
			readonly type: string,
			readonly bundleName: string,
			readonly triggerAction: string,
		) {}
	}
	export function isOpenTouchGuideSync(): boolean {
		return reader.open;
	}
	export function on(_type: "touchGuideStateChange", listener: Listener): void {
		reader.listeners.add(listener);
	}
	export function off(
		_type: "touchGuideStateChange",
		listener: Listener,
	): void {
		reader.listeners.delete(listener);
	}
	export function sendAccessibilityEvent(event: EventInfo): Promise<void> {
		if (reader.fails) {
			return Promise.reject(new Error("9300000"));
		}

		reader.heard.push(event);
		return Promise.resolve();
	}
}
