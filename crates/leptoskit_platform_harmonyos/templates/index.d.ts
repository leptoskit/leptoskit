import type { image } from "@kit.ImageKit";

/**
 * A line height from the renderer. Serde emits one field: `relative` is a
 * multiple of the font size, `fixed` is vp. The other field is absent.
 *
 * Named, with each field `number | undefined`, so ArkTS does not treat the
 * value as `any` the way an inline `{ relative?: number }` does.
 */
export interface LineHeight {
	relative: number | undefined;
	fixed: number | undefined;
}

/** Rust's v1 render protocol. Optional values may be serialized as null. */
export interface WidgetProps {
	text?: string | null;
	source?: string | null;
	placeholder?: string | null;
	autocomplete?: string | null;
	value?: string | null;
	color?: number | null;
	background?: number | null;
	enabled?: boolean | null;
	accessibility_label?: string | null;
	corner_radius?: number | null;
	border_width?: number | null;
	/** Per-edge widths from `border-t` / `border-l-2` / …; prefer over `border_width`. */
	border_widths?: BorderEdges | null;
	border_color?: number | null;
	opacity?: number | null;
	hidden?: boolean | null;
	clip?: boolean | null;
	font_size?: number | null;
	font_weight?: string | null;
	/** Each line's height: a multiple of the font size, or vp. Unset is the font's own. */
	line_height?: LineHeight | null;
	/** Whether text draws italic. Unset means upright. */
	italic?: boolean | null;
	text_align?: string | null;
	/** Which way text runs: `Ltr` or `Rtl`. */
	direction?: string | null;
	aria?: AriaState | null;
}
/** Per-edge stroke widths. Named so ArkTS does not treat the shape as `any`. */
export interface BorderEdges {
	top: number;
	right: number;
	bottom: number;
	left: number;
}
/** Accessibility state carried on a widget. */
export interface AriaState {
	role?: string | null;
	aria_hidden?: boolean | null;
	aria_description?: string | null;
	aria_role_description?: string | null;
	aria_value_text?: string | null;
}
export interface Frame {
	id: number;
	x: number;
	y: number;
	width: number;
	height: number;
}
export interface Created {
	id: number;
	kind: string;
	props: WidgetProps;
}
export interface Updated {
	id: number;
	props: WidgetProps;
}
export interface Edge {
	parent: number;
	child: number;
	index: number;
}
export interface Detached {
	parent: number;
	child: number;
}
export interface Removed {
	id: number;
}
/** Externally tagged Rust enum: exactly one member is present per mutation. */
export interface Mutation {
	Create?: Created;
	UpdateProps?: Updated;
	UpdateLayout?: Frame;
	InsertChild?: Edge;
	RemoveChild?: Detached;
	Delete?: Removed;
}
export interface Transaction {
	version: number;
	root: number | null;
	mutations: Mutation[];
}
/** A guest call to a registered ArkTS plugin. */
export interface NativeRequest {
	id: number;
	plugin: number;
	method: number;
	payload: ArrayBuffer;
}
export interface RenderBatch {
	pending: boolean;
	/** Next guest timer deadline in milliseconds; -1 when idle. */
	timerDelayMs: number;
	render: Transaction;
	/** New calls for ArkTS plugins, after `cancelled` is applied. */
	requests: NativeRequest[];
	/** IDs of earlier calls the guest no longer awaits. */
	cancelled: number[];
}

/** Native PixelMap ownership is independent of the Rust raster buffer. */
export interface RiveFrame {
	id: number;
	width: number;
	height: number;
	pixelMap: image.PixelMap;
}

export interface RiveBatch {
	pending: boolean;
	frames: RiveFrame[];
}
/** UI-thread guest; close is idempotent. Other calls after close throw. */
export class Runtime {
	constructor(wasm: ArrayBuffer, dataDir: string, cacheDir: string);
	/**
	 * Starts the app's Rust services; call it before `start`. `wake` is called
	 * on later UI turns, whenever they have something for the guest: `pump`.
	 */
	activate(wake: () => void): void;
	/** Registers an ArkTS plugin and grants its methods; returns its ID. */
	register(name: string, methods: number[]): number;
	/** Settles a call with 0 and reply bytes, or a bridge error code. */
	complete(id: number, code: number, payload: ArrayBuffer): RenderBatch;
	start(width: number, height: number): RenderBatch;
	resize(width: number, height: number, dark: boolean): RenderBatch;
	event(id: number, kind: number, text: string): RenderBatch;
	pump(): RenderBatch;
	rive(
		elapsed: number,
		scale: number,
		active: boolean,
		reducedMotion: boolean,
		visible: number[],
	): RiveBatch;
	close(): void;
}
