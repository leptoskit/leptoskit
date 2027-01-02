// Stands between a page and its GPU, so a test can take the GPU away and
// choose when the browser answers for another.

const devices = [];
const configured = [];
let asked = 0;
let answers = true;
let holding = false;
const held = new Map();

if (globalThis.GPUAdapter) {
	const requestAdapter = GPU.prototype.requestAdapter;
	GPU.prototype.requestAdapter = async function (...options) {
		asked += 1;
		return answers ? await requestAdapter.apply(this, options) : null;
	};

	const requestDevice = GPUAdapter.prototype.requestDevice;
	GPUAdapter.prototype.requestDevice = async function (...options) {
		const device = await requestDevice.apply(this, options);
		const index = devices.push(device) - 1;

		if (holding) {
			await new Promise((release) => held.set(index, release));
		}

		return device;
	};

	const configure = GPUCanvasContext.prototype.configure;
	GPUCanvasContext.prototype.configure = function (options) {
		configured.push(devices.indexOf(options.device));
		return configure.call(this, options);
	};
}

/** Whether the browser can draw with WebGPU here. */
export const hasWebGpu = async () =>
	Boolean(await globalThis.navigator.gpu?.requestAdapter());

/** Whether it can with WebGL2. */
export const hasWebGl = () =>
	Boolean(document.createElement("canvas").getContext("webgl2"));

/** How many devices the page has been given. */
export const deviceCount = () => devices.length;

/** Takes a device away, as a driver that restarts does. */
export const loseDevice = (index) => devices[index].destroy();

/** Which device a canvas was last given to. */
export const lastConfigured = () => configured.at(-1) ?? -1;

/** How often the page has asked for an adapter. */
export const timesAsked = () => asked;

/** Whether the browser has a GPU to give. */
export const setAnswers = (yes) => {
	answers = yes;
};

/** Whether devices asked for from now on wait for `releaseDevice`. */
export const holdDevices = (yes) => {
	holding = yes;
};

export const releaseDevice = (index) => held.get(index)();

let context;

/** Takes the canvas's WebGL context away. */
export const loseWebGl = (canvas) => {
	context = canvas.getContext("webgl2").getExtension("WEBGL_lose_context");
	context.loseContext();
};

/** Gives the last one taken back. */
export const restoreWebGl = () => context.restoreContext();

/**
 * The mean colours of the top and the bottom third of a game's next frame, as
 * `[red, green, blue, red, green, blue]`.
 */
export const topAndBottom = async (canvas) => {
	// A page can read a frame only in the turn that draws it. A callback asked
	// for between two frames runs after the game's own.
	await new Promise(requestAnimationFrame);
	await new Promise((resolve) => setTimeout(resolve));
	await new Promise(requestAnimationFrame);

	const { width, height } = canvas;
	const copy = new OffscreenCanvas(width, height).getContext("2d");
	copy.drawImage(canvas, 0, 0);
	const third = Math.floor(height / 3);

	return [0, height - third].flatMap((top) => {
		const { data } = copy.getImageData(0, top, width, third);
		const total = [0, 0, 0];
		data.forEach((value, index) => {
			if (index % 4 < 3) {
				total[index % 4] += value;
			}
		});
		return total.map((sum) => sum / (width * third));
	});
};

// A browser holds the pointer only for a click by a person, and gives it back
// for a key no page can press.
let holder = null;
let clicked = false;

const give = (element) => {
	holder = element;
	document.dispatchEvent(new Event("pointerlockchange"));
};

Object.defineProperty(document, "pointerLockElement", { get: () => holder });
document.exitPointerLock = () => give(null);
Element.prototype.requestPointerLock = async function (options) {
	if (!clicked) {
		throw new DOMException("nobody clicked", "NotAllowedError");
	}

	if (options?.unadjustedMovement) {
		throw new DOMException("not on this system", "NotSupportedError");
	}

	give(this);
};

/** A click by a person. */
export const click = (element) => {
	clicked = true;
	element.dispatchEvent(new MouseEvent("mousedown"));
};

/** Escape, which the browser keeps to itself. The next click counts again. */
export const pressEscape = () => {
	clicked = false;
	give(null);
};

/** Whether `canvas` has the pointer. */
export const hasPointer = (canvas) => holder === canvas;
