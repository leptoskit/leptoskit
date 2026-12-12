import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { performance } from "node:perf_hooks";
import zlib from "node:zlib";
import {
	decodeWire,
	decodeWireSync,
	encodeWire,
} from "../../crates/leptoskit_rpc_codegen/src/templates/wire.ts";

const optWasmPath = path.resolve(
	import.meta.dirname,
	"target/wasm32-unknown-unknown/release/leptoskit_wire_wasm.opt.wasm",
);
const rawWasmPath = path.resolve(
	import.meta.dirname,
	"target/wasm32-unknown-unknown/release/leptoskit_wire_wasm.wasm",
);
const wasmPath = fs.existsSync(optWasmPath) ? optWasmPath : rawWasmPath;
const wireTsPath = path.resolve(
	import.meta.dirname,
	"../../crates/leptoskit_rpc_codegen/src/templates/wire.ts",
);

const wasmBytes = fs.readFileSync(wasmPath);
const wireTsBytes = fs.readFileSync(wireTsPath);
const wasmGz = zlib.gzipSync(wasmBytes, { level: 9 }).length;
const wasmBr = zlib.brotliCompressSync(wasmBytes).length;
const wireTsGz = zlib.gzipSync(wireTsBytes, { level: 9 }).length;
const wireTsBr = zlib.brotliCompressSync(wireTsBytes).length;

console.log("=== Bundle Footprint Comparison ===");
console.log(
	`Universal Rust WASM codec (${path.basename(wasmPath)}): ` +
		`${wasmBytes.length.toLocaleString()} B raw | ${wasmGz.toLocaleString()} B gzip | ${wasmBr.toLocaleString()} B brotli`,
);
console.log(
	`Zero-dep TypeScript codec (wire.ts): ` +
		`${wireTsBytes.length.toLocaleString()} B raw | ${wireTsGz.toLocaleString()} B gzip | ${wireTsBr.toLocaleString()} B brotli`,
);
console.log("");

const { instance } = await WebAssembly.instantiate(wasmBytes);
const exports = instance.exports as {
	memory: WebAssembly.Memory;
	lkw_alloc: (len: number) => number;
	lkw_dealloc: (ptr: number, len: number) => void;
	lkw_last_len: () => number;
	lkw_wire_to_json: (ptr: number, len: number) => number;
	lkw_json_to_wire: (ptr: number, len: number, comp: number) => number;
};

const encoder = new TextEncoder();
const decoder = new TextDecoder();

function wasmJsonToWire(jsonBytes: Uint8Array, comp: 0 | 1 | 2): Uint8Array {
	const inPtr = exports.lkw_alloc(jsonBytes.length);
	new Uint8Array(exports.memory.buffer, inPtr, jsonBytes.length).set(jsonBytes);
	const outPtr = exports.lkw_json_to_wire(inPtr, jsonBytes.length, comp);
	const outLen = exports.lkw_last_len();
	exports.lkw_dealloc(inPtr, jsonBytes.length);
	assert.notEqual(outPtr, 0, "wasm encode failed");
	const out = new Uint8Array(outLen);
	out.set(new Uint8Array(exports.memory.buffer, outPtr, outLen));
	exports.lkw_dealloc(outPtr, outLen);
	return out;
}

function wasmWireToJsonObj(wireBytes: Uint8Array): unknown {
	const inPtr = exports.lkw_alloc(wireBytes.length);
	new Uint8Array(exports.memory.buffer, inPtr, wireBytes.length).set(wireBytes);
	const outPtr = exports.lkw_wire_to_json(inPtr, wireBytes.length);
	const outLen = exports.lkw_last_len();
	exports.lkw_dealloc(inPtr, wireBytes.length);
	assert.notEqual(outPtr, 0, "wasm decode failed");
	const jsonStr = decoder.decode(
		new Uint8Array(exports.memory.buffer, outPtr, outLen),
	);
	exports.lkw_dealloc(outPtr, outLen);
	return JSON.parse(jsonStr);
}

// Build realistic workloads.
const sensors = Array.from({ length: 2000 }, (_, i) => ({
	ts_us: 1_733_500_000_000_000 + i * 10_000,
	device_id:
		["wrist-band-01", "ring-v2-04", "chest-hr-02", "desk-co2-09"][i % 4],
	heart_rate: 62 + (i % 18),
	temp_c: Math.round((36.4 + (i % 15) * 0.05) * 100) / 100,
	spo2: 98 + (i % 2),
	motion: i % 12 === 0,
	quality: "good",
}));

const notes = Array.from({ length: 500 }, (_, i) => ({
	id: `0195a3c0-8b10-7000-8000-${String(i).padStart(12, "0")}`,
	org_id: "org-leptoskit",
	author: ["ada", "bob", "grace", "linus", "ken"][i % 5],
	status: ["draft", "published", "archived"][i % 3],
	title: `Architecture decision #${i}: binary columnar transport`,
	pinned: i % 25 === 0,
	views: 100 + i * 7,
	score: Math.round((4.0 + (i % 10) * 0.1) * 10) / 10,
}));

async function bench(name: string, payload: unknown, iters: number) {
	const jsonStr = JSON.stringify(payload);
	const jsonBytes = encoder.encode(jsonStr);
	const jsonGz = zlib.gzipSync(jsonBytes, { level: 6 }).length;

	// Encode via Rust WASM (produces full adaptive columnar codecs: Delta-Bitpack, Dict, Scaled-Float, Prefix-Str!)
	const wireFast = wasmJsonToWire(jsonBytes, 0);
	const wireLz4 = wasmJsonToWire(jsonBytes, 1);
	// Minimal WASM bundle omits flate2 to save ~45 KB; wrap raw deflate via host zlib to verify TS deflate decode.
	const rawBody = wireFast.subarray(2);
	const deflated = zlib.deflateRawSync(rawBody, { level: 6 });
	const varint: number[] = [];
	let remLen = rawBody.length;
	while (remLen >= 0x80) {
		varint.push((remLen & 0x7f) | 0x80);
		remLen >>>= 7;
	}
	varint.push(remLen);
	const wireDeflate = new Uint8Array(2 + varint.length + deflated.length);
	wireDeflate[0] = wireFast[0];
	wireDeflate[1] = (wireFast[1] & ~0x18) | 0x10;
	wireDeflate.set(varint, 2);
	wireDeflate.set(deflated, 2 + varint.length);
	const tsEncoded = await encodeWire(payload, "wire");

	// Verify exact equality across ALL paths.
	assert.deepEqual(
		decodeWireSync(wireFast),
		payload,
		"TS decodeWireSync(fast) mismatch",
	);
	assert.deepEqual(
		decodeWireSync(wireLz4),
		payload,
		"TS decodeWireSync(lz4) mismatch",
	);
	assert.deepEqual(
		await decodeWire(wireDeflate),
		payload,
		"TS decodeWire(deflate) mismatch",
	);
	assert.deepEqual(
		wasmWireToJsonObj(wireFast),
		payload,
		"WASM decode(fast) mismatch",
	);
	assert.deepEqual(
		wasmWireToJsonObj(wireLz4),
		payload,
		"WASM decode(lz4) mismatch",
	);
	assert.deepEqual(
		wasmWireToJsonObj(tsEncoded),
		payload,
		"WASM decode(TS-encoded) mismatch",
	);

	// Warmup (allow V8 TurboFan to tier up all paths evenly)
	for (let i = 0; i < 40; i++) {
		JSON.parse(decoder.decode(jsonBytes));
		decodeWireSync(wireFast);
		decodeWireSync(wireLz4);
		wasmWireToJsonObj(wireFast);
		wasmWireToJsonObj(wireLz4);
	}

	const measure = (fn: () => void): number => {
		const t0 = performance.now();
		for (let i = 0; i < iters; i++) fn();
		return ((performance.now() - t0) * 1000) / iters;
	};

	const jsonParseUs = measure(() => {
		JSON.parse(decoder.decode(jsonBytes));
	});
	const tsFastUs = measure(() => {
		decodeWireSync(wireFast);
	});
	const tsLz4Us = measure(() => {
		decodeWireSync(wireLz4);
	});
	const wasmFastUs = measure(() => {
		wasmWireToJsonObj(wireFast);
	});
	const wasmLz4Us = measure(() => {
		wasmWireToJsonObj(wireLz4);
	});

	console.log(`=== ${name} ===`);
	console.log(
		`Wire bytes: JSON=${jsonBytes.length.toLocaleString()} B (gz=${jsonGz.toLocaleString()} B) | ` +
			`LKW-fast=${wireFast.length.toLocaleString()} B (${
				(jsonBytes.length / wireFast.length).toFixed(1)
			}x) | ` +
			`LKW-LZ4=${wireLz4.length.toLocaleString()} B (${
				(jsonBytes.length / wireLz4.length).toFixed(1)
			}x) | ` +
			`LKW-Deflate=${wireDeflate.length.toLocaleString()} B (${
				(jsonBytes.length / wireDeflate.length).toFixed(1)
			}x)`,
	);
	console.log(
		`Decode latency (${iters} iters): ` +
			`UTF8+JSON.parse=${jsonParseUs.toFixed(0)} µs | ` +
			`Pure-TS LKW-fast=${tsFastUs.toFixed(0)} µs | ` +
			`Pure-TS LKW-LZ4=${tsLz4Us.toFixed(0)} µs | ` +
			`WASM->JSON LKW-fast=${wasmFastUs.toFixed(0)} µs | ` +
			`WASM->JSON LKW-LZ4=${wasmLz4Us.toFixed(0)} µs`,
	);
	console.log("");
}

await bench("2,000-Row Sensor Time Series", sensors, 50);
await bench("500-Row Notes Table", notes, 100);

// Verify roundtrip parity across edge-case JSON shapes (nested structs, nullable columns,
// sparse keys, nested arrays, mixed arrays, small/empty arrays, primitives, unicode).
const edgeCases: unknown[] = [
	null,
	true,
	false,
	0,
	-42,
	9007199254740991,
	3.14159,
	"",
	'héllo 🌍 "quoted" \n\t\\',
	[],
	[1, 2, 3],
	[{ a: 1 }, { a: 2, b: "extra" }],
	{
		ok: true,
		empty: null,
		count: 12,
		nested: { flag: false, tags: ["a", "b"] },
		rows: Array.from({ length: 16 }, (_, i) => ({
			id: i,
			opt: i % 3 === 0 ? null : `v-${i}`,
			score: i % 2 === 0 ? i : i + 0.5,
			tags: i % 4 === 0 ? [] : ["x", `y${i % 3}`],
			...(i % 5 === 0 ? { sparse: i * 10 } : {}),
		})),
		mixed: Array.from(
			{ length: 12 },
			(_, i) => (i % 3 === 0 ? i : i % 3 === 1 ? `s${i}` : i % 2 === 0),
		),
	},
];
for (const tc of edgeCases) {
	const jsonBytes = encoder.encode(JSON.stringify(tc));
	const wf = wasmJsonToWire(jsonBytes, 0);
	const wl = wasmJsonToWire(jsonBytes, 1);
	const tsW = await encodeWire(tc, "wire");
	assert.deepEqual(
		decodeWireSync(wf),
		tc,
		"edge case TS decode(wasm fast) mismatch",
	);
	assert.deepEqual(
		decodeWireSync(wl),
		tc,
		"edge case TS decode(wasm lz4) mismatch",
	);
	assert.deepEqual(
		wasmWireToJsonObj(wf),
		tc,
		"edge case WASM decode(wasm fast) mismatch",
	);
	assert.deepEqual(
		wasmWireToJsonObj(wl),
		tc,
		"edge case WASM decode(wasm lz4) mismatch",
	);
	assert.deepEqual(
		wasmWireToJsonObj(tsW),
		decodeWireSync(tsW),
		"edge case WASM decode(ts wire) mismatch",
	);
}
console.log(`Edge-case roundtrips (${edgeCases.length} shapes): OK`);
console.log("WASM_VS_TS_BENCH_OK");
