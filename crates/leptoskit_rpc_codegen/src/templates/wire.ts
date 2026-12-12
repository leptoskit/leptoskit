/**
 * LKW v1 (LeptosKit Wire Format) zero-dependency binary columnar codec.
 *
 * Media type: `application/vnd.leptoskit.wire.v1`
 * Decodes all LKW v1 row and adaptive columnar codecs (Bool RLE/bitmap,
 * Varint/Bitpack/Delta/Delta-Bitpack/Dict integers, bit-exact Float XOR/Scaled/Dict,
 * String Raw/Const/Dict/Prefix, Rust ADTs, Structs with skip masks, DynValue)
 * plus built-in pure-TS LZ4 and Web Streams Raw Deflate compression.
 */

export const WIRE_CONTENT_TYPE = "application/vnd.leptoskit.wire.v1";

/**
 * Wire transport selection for RPC calls.
 *
 * - `"json"`: standard JSON (`application/json`).
 * - `"wire"`: LKW v1 binary columnar wire with smart Auto-LZ4 (automatically skips
 *   payloads < 384 B and incompressible data). Recommended default for binary RPC.
 * - `"wire+raw"`: uncompressed LKW v1 (useful behind an edge Brotli/zstd proxy).
 * - `"wire+lz4"`: explicit alias for `"wire"` (Auto-LZ4).
 * - `"wire+deflate"`: Raw Deflate compression for bandwidth-constrained links.
 */
export type WireTransport =
	| "json"
	| "wire"
	| "wire+raw"
	| "wire+lz4"
	| "wire+deflate";

/** Returns the HTTP `Accept` header for `transport`. */
export function wireAcceptHeader(transport: WireTransport): string {
	switch (transport) {
		case "wire":
			return WIRE_CONTENT_TYPE;
		case "wire+raw":
			return `${WIRE_CONTENT_TYPE}; compress=none`;
		case "wire+lz4":
			return `${WIRE_CONTENT_TYPE}; compress=lz4`;
		case "wire+deflate":
			return `${WIRE_CONTENT_TYPE}; compress=deflate`;
		default:
			return "application/json";
	}
}

const MAGIC = 0x4c;
const VERSION = 1;
const FLAG_VERSION_MASK = 0x03;
const FLAG_SELF_DESCRIBING = 0x04;
const FLAG_COMP_MASK = 0x18;
const FLAG_COMP_NONE = 0x00;
const FLAG_COMP_LZ4 = 0x08;
const FLAG_COMP_DEFLATE = 0x10;
const FLAG_HAS_SCHEMA_HASH = 0x20;
const FLAG_RESERVED_MASK = 0xc0;

const T_UNIT = 0;
const T_BOOL = 1;
const T_U8 = 2;
const T_U16 = 3;
const T_U32 = 4;
const T_U64 = 5;
const T_U128 = 6;
const T_I8 = 7;
const T_I16 = 8;
const T_I32 = 9;
const T_I64 = 10;
const T_I128 = 11;
const T_F32 = 12;
const T_F64 = 13;
const T_CHAR = 14;
const T_STR = 15;
const T_BYTES = 16;
const T_DYN = 17;
const FIRST_COMPOUND = 18;

const POW10 = [1, 10, 100, 1_000, 10_000, 100_000, 1_000_000];
const POW10_F32 = POW10.map((n) => Math.fround(n));
const TEXT_DECODER = new TextDecoder("utf-8", { fatal: true });
const TEXT_ENCODER = new TextEncoder();
const F32_VIEW = new DataView(new ArrayBuffer(4));
const F64_VIEW = new DataView(new ArrayBuffer(8));
const F64_BYTES = new Uint8Array(F64_VIEW.buffer);
const LZ4_TABLE = new Int32Array(4096);
const MAX_SAFE_BIG = 9007199254740991n;
const MIN_SAFE_BIG = -9007199254740991n;
const MAX_BITPACK24_BASE = 9007199237963775n;
const MIN_BITPACK24_BASE = -9007199237963775n;

interface FieldDef {
	name: string;
	ty: number;
	hasSkips: boolean;
}

type VariantDef =
	| { index: number; name: string; kind: "unit" }
	| { index: number; name: string; kind: "newtype"; inner: number }
	| { index: number; name: string; kind: "tuple"; elems: number[] }
	| { index: number; name: string; kind: "struct"; fields: FieldDef[] };

type TypeDef =
	| { tag: "fixed_bytes"; len: number }
	| { tag: "option"; inner: number }
	| { tag: "seq"; elem: number }
	| { tag: "fixed_array"; elem: number; len: number }
	| { tag: "tuple"; elems: number[] }
	| { tag: "map"; key: number; value: number }
	| { tag: "struct"; fields: FieldDef[] }
	| { tag: "enum"; variants: VariantDef[] };

class Reader {
	readonly buf: Uint8Array;
	private _view?: DataView;
	pos = 0;

	constructor(buf: Uint8Array) {
		this.buf = buf;
	}

	private view(): DataView {
		return (this._view ??= new DataView(
			this.buf.buffer,
			this.buf.byteOffset,
			this.buf.byteLength,
		));
	}

	remaining(): number {
		return this.buf.length - this.pos;
	}

	finish(): void {
		if (this.pos !== this.buf.length) {
			throw new Error(`LKW trailing bytes: ${this.buf.length - this.pos}`);
		}
	}

	readU8(): number {
		if (this.pos >= this.buf.length) throw new Error("LKW truncated");
		return this.buf[this.pos++];
	}

	readBool(): boolean {
		const b = this.readU8();
		if (b === 0) return false;
		if (b === 1) return true;
		throw new Error(`LKW invalid bool byte: ${b}`);
	}

	readSlice(len: number): Uint8Array {
		if (len < 0 || this.pos + len > this.buf.length) {
			throw new Error("LKW truncated");
		}
		const out = this.buf.subarray(this.pos, this.pos + len);
		this.pos += len;
		return out;
	}

	readUvarintBig(): bigint {
		let result = 0n;
		let shift = 0n;
		for (let i = 0; i < 10; i++) {
			const b = this.readU8();
			if (i === 9 && b > 1) throw new Error("LKW u64 varint overflow");
			result |= BigInt(b & 0x7f) << shift;
			if ((b & 0x80) === 0) return result;
			shift += 7n;
		}
		throw new Error("LKW invalid varint");
	}

	readUvarint(): number {
		const b0 = this.readU8();
		if (b0 < 0x80) return b0;
		const b1 = this.readU8();
		let lo = (b0 & 0x7f) | ((b1 & 0x7f) << 7);
		if (b1 < 0x80) return lo;
		const b2 = this.readU8();
		lo |= (b2 & 0x7f) << 14;
		if (b2 < 0x80) return lo;
		const b3 = this.readU8();
		lo |= (b3 & 0x7f) << 21;
		if (b3 < 0x80) return lo;
		const b4 = this.readU8();
		let hi = b4 & 0x7f;
		if (b4 < 0x80) return lo + hi * 0x1000_0000;
		const b5 = this.readU8();
		hi |= (b5 & 0x7f) << 7;
		if (b5 < 0x80) return lo + hi * 0x1000_0000;
		const b6 = this.readU8();
		hi |= (b6 & 0x7f) << 14;
		if (b6 < 0x80) return lo + hi * 0x1000_0000;
		const b7 = this.readU8();
		if (b7 < 0x10) return lo + (hi | (b7 << 21)) * 0x1000_0000;
		this.pos -= 8;
		return Number(this.readUvarintBig());
	}

	readSvarintBig(): bigint {
		const u = this.readUvarintBig();
		return BigInt.asIntN(64, (u >> 1n) ^ -(u & 1n));
	}

	readSvarintNum(): number {
		const b0 = this.readU8();
		if (b0 < 0x80) return (b0 >>> 1) ^ -(b0 & 1);
		const b1 = this.readU8();
		let lo = (b0 & 0x7f) | ((b1 & 0x7f) << 7);
		if (b1 < 0x80) return (lo >>> 1) ^ -(lo & 1);
		const b2 = this.readU8();
		lo |= (b2 & 0x7f) << 14;
		if (b2 < 0x80) return (lo >>> 1) ^ -(lo & 1);
		const b3 = this.readU8();
		lo |= (b3 & 0x7f) << 21;
		if (b3 < 0x80) return (lo >>> 1) ^ -(lo & 1);
		const b4 = this.readU8();
		let hi = b4 & 0x7f;
		if (b4 >= 0x80) {
			const b5 = this.readU8();
			hi |= (b5 & 0x7f) << 7;
			if (b5 >= 0x80) {
				const b6 = this.readU8();
				hi |= (b6 & 0x7f) << 14;
				if (b6 >= 0x80) {
					const b7 = this.readU8();
					if (b7 >= 0x10) {
						this.pos -= 8;
						return Number(this.readSvarintBig());
					}
					hi |= b7 << 21;
				}
			}
		}
		const u = lo + hi * 0x1000_0000;
		return (lo & 1) === 0 ? u * 0.5 : -((u + 1) * 0.5);
	}

	readUvarint128(): bigint {
		let result = 0n;
		let shift = 0n;
		for (let i = 0; i < 19; i++) {
			const b = this.readU8();
			if (i === 18 && b > 3) throw new Error("LKW u128 varint overflow");
			result |= BigInt(b & 0x7f) << shift;
			if ((b & 0x80) === 0) return result;
			shift += 7n;
		}
		throw new Error("LKW invalid u128 varint");
	}

	readSvarint128(): bigint {
		const u = this.readUvarint128();
		return (u >> 1n) ^ -(u & 1n);
	}

	readF32(): number {
		if (this.pos + 4 > this.buf.length) throw new Error("LKW truncated");
		const v = this.view().getFloat32(this.pos, true);
		this.pos += 4;
		return v;
	}

	readF64(): number {
		if (this.pos + 8 > this.buf.length) throw new Error("LKW truncated");
		const v = this.view().getFloat64(this.pos, true);
		this.pos += 8;
		return v;
	}

	readStr(): string {
		const len = this.readUvarint();
		return TEXT_DECODER.decode(this.readSlice(len));
	}
}

class Writer {
	private buf: Uint8Array;
	private len = 0;

	constructor(initialCap = 128) {
		this.buf = new Uint8Array(initialCap);
	}

	private ensure(extra: number): void {
		if (this.len + extra <= this.buf.length) return;
		let cap = this.buf.length;
		while (cap < this.len + extra) cap *= 2;
		const next = new Uint8Array(cap);
		next.set(this.buf.subarray(0, this.len));
		this.buf = next;
	}

	pushU8(b: number): void {
		this.ensure(1);
		this.buf[this.len++] = b & 0xff;
	}

	pushBytes(bytes: Uint8Array): void {
		this.ensure(bytes.length);
		this.buf.set(bytes, this.len);
		this.len += bytes.length;
	}

	pushUvarint(n: number): void {
		if (n >= 0 && n < 0x80) {
			this.pushU8(n);
			return;
		}
		if (n >= 0 && n <= 0xffff_ffff) {
			let v = n >>> 0;
			while (v >= 0x80) {
				this.pushU8((v & 0x7f) | 0x80);
				v >>>= 7;
			}
			this.pushU8(v);
			return;
		}
		this.pushUvarintBig(BigInt(Math.trunc(n)));
	}

	pushSvarint(n: number): void {
		if (n >= -0x4000_0000 && n <= 0x3fff_ffff) {
			this.pushUvarint(((n << 1) ^ (n >> 31)) >>> 0);
			return;
		}
		this.pushSvarintBig(BigInt(Math.trunc(n)));
	}

	pushUvarintBig(v: bigint): void {
		let x = BigInt.asUintN(64, v);
		while (x >= 0x80n) {
			this.pushU8(Number((x & 0x7fn) | 0x80n));
			x >>= 7n;
		}
		this.pushU8(Number(x));
	}

	pushSvarintBig(v: bigint): void {
		const s = BigInt.asIntN(64, v);
		const zz = BigInt.asUintN(64, (s << 1n) ^ (s >> 63n));
		this.pushUvarintBig(zz);
	}

	pushF64(v: number): void {
		this.ensure(8);
		F64_VIEW.setFloat64(0, v, true);
		this.buf.set(F64_BYTES, this.len);
		this.len += 8;
	}

	pushStr(s: string): void {
		const bytes = TEXT_ENCODER.encode(s);
		this.pushUvarint(bytes.length);
		this.pushBytes(bytes);
	}

	toBytes(): Uint8Array {
		return this.buf.subarray(0, this.len);
	}
}

/** Pure-TS LZ4 raw block decompressor. */
export function lz4Decompress(
	input: Uint8Array,
	expectedLen: number,
): Uint8Array {
	const out = new Uint8Array(expectedLen);
	let ip = 0;
	let op = 0;
	while (ip < input.length) {
		const token = input[ip++];
		let litLen = token >>> 4;
		if (litLen === 15) {
			let b: number;
			do {
				if (ip >= input.length) throw new Error("LZ4 truncated literal length");
				b = input[ip++];
				litLen += b;
			} while (b === 255);
		}
		if (ip + litLen > input.length || op + litLen > expectedLen) {
			throw new Error("LZ4 literal out of bounds");
		}
		out.set(input.subarray(ip, ip + litLen), op);
		ip += litLen;
		op += litLen;
		if (ip === input.length) break;
		if (ip + 2 > input.length) throw new Error("LZ4 truncated match offset");
		const offset = input[ip] | (input[ip + 1] << 8);
		ip += 2;
		if (offset === 0 || offset > op) {
			throw new Error("LZ4 invalid match offset");
		}
		let matchLen = (token & 0x0f) + 4;
		if ((token & 0x0f) === 15) {
			let b: number;
			do {
				if (ip >= input.length) throw new Error("LZ4 truncated match length");
				b = input[ip++];
				matchLen += b;
			} while (b === 255);
		}
		if (op + matchLen > expectedLen) throw new Error("LZ4 match overrun");
		if (offset >= matchLen) {
			out.copyWithin(op, op - offset, op - offset + matchLen);
			op += matchLen;
		} else {
			for (let i = 0; i < matchLen; i++) {
				out[op] = out[op - offset];
				op++;
			}
		}
	}
	if (op !== expectedLen) {
		throw new Error(`LZ4 decoded ${op} bytes, expected ${expectedLen}`);
	}
	return out;
}

/** Pure-TS LZ4 raw block compressor. */
export function lz4Compress(input: Uint8Array): Uint8Array {
	const len = input.length;
	const out = new Writer(Math.max(64, len));
	const writeExtra = (n: number): void => {
		let rem = n;
		while (rem >= 255) {
			out.pushU8(255);
			rem -= 255;
		}
		out.pushU8(rem);
	};
	if (len < 13) {
		const token = Math.min(len, 15) << 4;
		out.pushU8(token);
		if (len >= 15) writeExtra(len - 15);
		out.pushBytes(input);
		return out.toBytes();
	}
	const table = LZ4_TABLE.fill(-1);
	let anchor = 0;
	let pos = 0;
	const matchLimit = len - 5;
	const mfLimit = len - 12;
	while (pos <= mfLimit) {
		const seq = (input[pos] | (input[pos + 1] << 8) | (input[pos + 2] << 16) |
			(input[pos + 3] << 24)) >>> 0;
		const hash = (Math.imul(seq, 2654435761) >>> 20) & 0xfff;
		const cand = table[hash];
		table[hash] = pos;
		if (
			cand >= 0 &&
			pos - cand <= 65535 &&
			input[cand] === input[pos] &&
			input[cand + 1] === input[pos + 1] &&
			input[cand + 2] === input[pos + 2] &&
			input[cand + 3] === input[pos + 3]
		) {
			let matchLen = 4;
			while (
				pos + matchLen < matchLimit &&
				input[cand + matchLen] === input[pos + matchLen]
			) {
				matchLen++;
			}
			const litLen = pos - anchor;
			const mExtra = matchLen - 4;
			out.pushU8((Math.min(litLen, 15) << 4) | Math.min(mExtra, 15));
			if (litLen >= 15) writeExtra(litLen - 15);
			out.pushBytes(input.subarray(anchor, pos));
			const offset = pos - cand;
			out.pushU8(offset & 0xff);
			out.pushU8((offset >>> 8) & 0xff);
			if (mExtra >= 15) writeExtra(mExtra - 15);
			pos += matchLen;
			anchor = pos;
		} else {
			pos++;
		}
	}
	const lastLit = len - anchor;
	out.pushU8(Math.min(lastLit, 15) << 4);
	if (lastLit >= 15) writeExtra(lastLit - 15);
	out.pushBytes(input.subarray(anchor));
	return out.toBytes();
}

async function streamTransform(
	bytes: Uint8Array,
	stream: TransformStream<Uint8Array, Uint8Array>,
): Promise<Uint8Array> {
	const writer = stream.writable.getWriter();
	const copy = new Uint8Array(bytes.byteLength);
	copy.set(bytes);
	const writePromise = writer.write(copy).then(() => writer.close());
	const chunks: Uint8Array[] = [];
	const reader = stream.readable.getReader();
	let total = 0;
	for (;;) {
		const { value, done } = await reader.read();
		if (done) break;
		chunks.push(value);
		total += value.length;
	}
	await writePromise;
	const out = new Uint8Array(total);
	let offset = 0;
	for (const c of chunks) {
		out.set(c, offset);
		offset += c.length;
	}
	return out;
}

async function inflateRaw(bytes: Uint8Array): Promise<Uint8Array> {
	return streamTransform(bytes, new DecompressionStream("deflate-raw"));
}

async function deflateRaw(bytes: Uint8Array): Promise<Uint8Array> {
	return streamTransform(bytes, new CompressionStream("deflate-raw"));
}

function internKey(s: string): string {
	return Object.keys({ [s]: 0 })[0];
}

function readFields(r: Reader): FieldDef[] {
	const count = r.readUvarint();
	const fields: FieldDef[] = new Array(count);
	for (let i = 0; i < count; i++) {
		const name = internKey(r.readStr());
		const ty = r.readUvarint();
		const hasSkips = r.readBool();
		fields[i] = { name, ty, hasSkips };
	}
	return fields;
}

function decodeSchemaTable(r: Reader): TypeDef[] {
	const count = r.readUvarint();
	const types: TypeDef[] = new Array(count);
	for (let i = 0; i < count; i++) {
		const tag = r.readU8();
		switch (tag) {
			case 0x11:
				types[i] = { tag: "fixed_bytes", len: r.readUvarint() };
				break;
			case 0x12:
				types[i] = { tag: "option", inner: r.readUvarint() };
				break;
			case 0x13:
				types[i] = { tag: "seq", elem: r.readUvarint() };
				break;
			case 0x14:
				types[i] = {
					tag: "fixed_array",
					elem: r.readUvarint(),
					len: r.readUvarint(),
				};
				break;
			case 0x15: {
				const n = r.readUvarint();
				const elems: number[] = new Array(n);
				for (let j = 0; j < n; j++) elems[j] = r.readUvarint();
				types[i] = { tag: "tuple", elems };
				break;
			}
			case 0x16:
				types[i] = { tag: "map", key: r.readUvarint(), value: r.readUvarint() };
				break;
			case 0x17:
				types[i] = { tag: "struct", fields: readFields(r) };
				break;
			case 0x18: {
				const vn = r.readUvarint();
				const variants: VariantDef[] = new Array(vn);
				for (let j = 0; j < vn; j++) {
					const index = r.readUvarint();
					const name = internKey(r.readStr());
					const vk = r.readU8();
					if (vk === 0) {
						variants[j] = { index, name, kind: "unit" };
					} else if (vk === 1) {
						variants[j] = {
							index,
							name,
							kind: "newtype",
							inner: r.readUvarint(),
						};
					} else if (vk === 2) {
						const en = r.readUvarint();
						const elems: number[] = new Array(en);
						for (let k = 0; k < en; k++) elems[k] = r.readUvarint();
						variants[j] = { index, name, kind: "tuple", elems };
					} else if (vk === 3) {
						variants[j] = {
							index,
							name,
							kind: "struct",
							fields: readFields(r),
						};
					} else {
						throw new Error(`LKW invalid variant kind: ${vk}`);
					}
				}
				types[i] = { tag: "enum", variants };
				break;
			}
			default:
				throw new Error(`LKW invalid schema tag: ${tag}`);
		}
	}
	return types;
}

function readFramed(r: Reader): [number, Reader] {
	const codec = r.readU8();
	const byteLen = r.readUvarint();
	return [codec, new Reader(r.readSlice(byteLen))];
}

function unpackBitsU64(
	bytes: Uint8Array,
	count: number,
	width: number,
): bigint[] {
	if (width > 64) throw new Error(`LKW invalid bit width: ${width}`);
	if (width === 0) {
		if (bytes.length !== 0) {
			throw new Error("LKW trailing bytes in 0-bit bitpack");
		}
		return new Array<bigint>(count).fill(0n);
	}
	const expected = Math.ceil((count * width) / 8);
	if (bytes.length !== expected) {
		throw new Error(
			`LKW bitpack length mismatch: got ${bytes.length}, expected ${expected}`,
		);
	}
	const out = new Array<bigint>(count);
	const mask = width === 64
		? 0xffff_ffff_ffff_ffffn
		: (1n << BigInt(width)) - 1n;
	const w = BigInt(width);
	let acc = 0n;
	let bits = 0;
	let pos = 0;
	for (let i = 0; i < count; i++) {
		while (bits < width) {
			acc |= BigInt(bytes[pos++]) << BigInt(bits);
			bits += 8;
		}
		out[i] = acc & mask;
		acc >>= w;
		bits -= width;
	}
	return out;
}

function unpackBitsNum(
	bytes: Uint8Array,
	count: number,
	width: number,
): number[] {
	if (width > 24) return unpackBitsU64(bytes, count, width).map(Number);
	if (width === 0) {
		if (bytes.length !== 0) {
			throw new Error("LKW trailing bytes in 0-bit bitpack");
		}
		return new Array<number>(count).fill(0);
	}
	const expected = Math.ceil((count * width) / 8);
	if (bytes.length !== expected) {
		throw new Error(
			`LKW bitpack length mismatch: got ${bytes.length}, expected ${expected}`,
		);
	}
	const out = new Array<number>(count);
	const mask = (1 << width) - 1;
	let acc = 0;
	let bits = 0;
	let pos = 0;
	for (let i = 0; i < count; i++) {
		while (bits < width) {
			acc |= bytes[pos++] << bits;
			bits += 8;
		}
		out[i] = acc & mask;
		acc >>>= width;
		bits -= width;
	}
	return out;
}

function decodeBoolCol(r: Reader, count: number): boolean[] {
	const [codec, p] = readFramed(r);
	if (codec === 0) {
		p.finish();
		return new Array<boolean>(count).fill(false);
	}
	if (codec === 1) {
		p.finish();
		return new Array<boolean>(count).fill(true);
	}
	if (codec === 2) {
		const bytes = p.readSlice(Math.ceil(count / 8));
		p.finish();
		const out = new Array<boolean>(count);
		for (let i = 0; i < count; i++) {
			out[i] = ((bytes[i >>> 3] >>> (i & 7)) & 1) !== 0;
		}
		return out;
	}
	if (codec === 3) {
		if (count === 0) {
			p.finish();
			return [];
		}
		let cur = p.readBool();
		const out = new Array<boolean>(count);
		let pos = 0;
		while (p.remaining() > 0) {
			const run = p.readUvarint();
			if (pos + run > count) throw new Error("LKW invalid bool RLE length");
			out.fill(cur, pos, pos + run);
			pos += run;
			cur = !cur;
		}
		if (pos !== count) throw new Error("LKW invalid bool RLE length");
		return out;
	}
	throw new Error(`LKW unknown bool codec: ${codec}`);
}

function decodeU8Col(r: Reader, count: number): Uint8Array {
	const [codec, p] = readFramed(r);
	if (codec === 0) {
		const slice = p.readSlice(count);
		p.finish();
		return slice;
	}
	if (codec === 1) {
		const v = p.readU8();
		p.finish();
		return new Uint8Array(count).fill(v);
	}
	if (codec === 2) {
		const numRuns = p.readUvarint();
		const out = new Uint8Array(count);
		let pos = 0;
		for (let i = 0; i < numRuns; i++) {
			const v = p.readU8();
			const run = p.readUvarint();
			out.fill(v, pos, pos + run);
			pos += run;
		}
		p.finish();
		if (pos !== count) throw new Error("LKW invalid u8 RLE length");
		return out;
	}
	throw new Error(`LKW unknown u8 codec: ${codec}`);
}

function decodeIntColNum(r: Reader, count: number, signed: boolean): number[] {
	const [codec, p] = readFramed(r);
	if (count === 0) {
		p.finish();
		return [];
	}
	switch (codec) {
		case 0: {
			const out = new Array<number>(count);
			if (signed) {
				for (let i = 0; i < count; i++) out[i] = p.readSvarintNum();
			} else {
				for (let i = 0; i < count; i++) out[i] = p.readUvarint();
			}
			p.finish();
			return out;
		}
		case 1: {
			const v = signed ? p.readSvarintNum() : p.readUvarint();
			p.finish();
			return new Array<number>(count).fill(v);
		}
		case 2: {
			const runs = p.readUvarint();
			const out = new Array<number>(count);
			let pos = 0;
			for (let i = 0; i < runs; i++) {
				const v = signed ? p.readSvarintNum() : p.readUvarint();
				const run = p.readUvarint();
				if (pos + run > count) throw new Error("LKW invalid int RLE length");
				out.fill(v, pos, pos + run);
				pos += run;
			}
			p.finish();
			if (pos !== count) throw new Error("LKW invalid int RLE length");
			return out;
		}
		case 3: {
			const baseBig = signed ? p.readSvarintBig() : p.readUvarintBig();
			const width = p.readU8();
			const rem = p.buf.subarray(p.pos);
			if (
				width <= 24 && baseBig <= MAX_BITPACK24_BASE &&
				(!signed || baseBig >= MIN_BITPACK24_BASE)
			) {
				const base = Number(baseBig);
				const out = unpackBitsNum(rem, count, width);
				if (base !== 0) {
					for (let i = 0; i < count; i++) out[i] += base;
				}
				return out;
			}
			const offsets = unpackBitsU64(rem, count, width);
			const out = new Array<number>(count);
			for (let i = 0; i < count; i++) {
				out[i] = Number(
					signed
						? BigInt.asIntN(64, baseBig + BigInt.asIntN(64, offsets[i]))
						: BigInt.asUintN(64, baseBig + offsets[i]),
				);
			}
			return out;
		}
		case 4: {
			const startPos = p.pos;
			const firstBig = signed ? p.readSvarintBig() : p.readUvarintBig();
			const minSafe = signed ? -9007199254740991 : 0;
			if (firstBig <= MAX_SAFE_BIG && (!signed || firstBig >= MIN_SAFE_BIG)) {
				let acc = Number(firstBig);
				const out = new Array<number>(count);
				out[0] = acc;
				let ok = true;
				for (let i = 1; i < count; i++) {
					acc += p.readSvarintNum();
					if (acc < minSafe || acc > 9007199254740991) {
						ok = false;
						break;
					}
					out[i] = acc;
				}
				if (ok) {
					p.finish();
					return out;
				}
			}
			p.pos = startPos;
			let acc = signed ? p.readSvarintBig() : p.readUvarintBig();
			const out = new Array<number>(count);
			out[0] = Number(acc);
			for (let i = 1; i < count; i++) {
				const d = p.readSvarintBig();
				acc = signed
					? BigInt.asIntN(64, acc + d)
					: BigInt.asUintN(64, acc + BigInt.asUintN(64, d));
				out[i] = Number(acc);
			}
			p.finish();
			return out;
		}
		case 5: {
			const firstBig = signed ? p.readSvarintBig() : p.readUvarintBig();
			const minDeltaBig = p.readSvarintBig();
			const width = p.readU8();
			const rem = p.buf.subarray(p.pos);
			const steps = count - 1;
			if (
				width <= 24 &&
				steps <= 100_000_000 &&
				firstBig <= MAX_SAFE_BIG &&
				(!signed || firstBig >= MIN_SAFE_BIG) &&
				minDeltaBig >= -2147483648n &&
				minDeltaBig <= 2147483647n
			) {
				const first = Number(firstBig);
				const minDelta = Number(minDeltaBig);
				const maxDelta = minDelta + ((1 << width) - 1);
				const lo = first + (minDelta < 0 ? minDelta * steps : 0);
				const hi = first + (maxDelta > 0 ? maxDelta * steps : 0);
				if (lo >= (signed ? -9007199254740000 : 0) && hi <= 9007199254740000) {
					const out = new Array<number>(count);
					let acc = first;
					out[0] = acc;
					if (width === 0) {
						if (rem.length !== 0) {
							throw new Error("LKW trailing bytes in 0-bit bitpack");
						}
						for (let i = 1; i < count; i++) {
							acc += minDelta;
							out[i] = acc;
						}
						return out;
					}
					const expected = Math.ceil((steps * width) / 8);
					if (rem.length !== expected) {
						throw new Error(
							`LKW bitpack length mismatch: got ${rem.length}, expected ${expected}`,
						);
					}
					const mask = (1 << width) - 1;
					let bitAcc = 0;
					let bits = 0;
					let pos = 0;
					for (let i = 1; i < count; i++) {
						while (bits < width) {
							bitAcc |= rem[pos++] << bits;
							bits += 8;
						}
						acc += minDelta + (bitAcc & mask);
						bitAcc >>>= width;
						bits -= width;
						out[i] = acc;
					}
					return out;
				}
			}
			let acc = firstBig;
			const deltas = unpackBitsU64(rem, steps, width);
			const out = new Array<number>(count);
			out[0] = Number(acc);
			for (let i = 0; i < deltas.length; i++) {
				const delta = BigInt.asIntN(
					64,
					minDeltaBig + BigInt.asIntN(64, deltas[i]),
				);
				acc = signed
					? BigInt.asIntN(64, acc + delta)
					: BigInt.asUintN(64, acc + BigInt.asUintN(64, delta));
				out[i + 1] = Number(acc);
			}
			return out;
		}
		case 6: {
			const dictLen = p.readUvarint();
			const dict = new Array<number>(dictLen);
			if (signed) {
				for (let i = 0; i < dictLen; i++) dict[i] = p.readSvarintNum();
			} else {
				for (let i = 0; i < dictLen; i++) dict[i] = p.readUvarint();
			}
			const width = p.readU8();
			const indices = unpackBitsNum(p.buf.subarray(p.pos), count, width);
			for (let i = 0; i < count; i++) indices[i] = dict[indices[i]];
			return indices;
		}
		default:
			throw new Error(`LKW unknown int codec: ${codec}`);
	}
}

function decodeFloatCol(r: Reader, count: number, f32: boolean): number[] {
	const [codec, p] = readFramed(r);
	if (count === 0) {
		p.finish();
		return [];
	}
	switch (codec) {
		case 0: {
			const out = new Array<number>(count);
			if (f32) {
				for (let i = 0; i < count; i++) out[i] = p.readF32();
			} else {
				for (let i = 0; i < count; i++) out[i] = p.readF64();
			}
			p.finish();
			return out;
		}
		case 1: {
			const v = f32 ? p.readF32() : p.readF64();
			p.finish();
			return new Array<number>(count).fill(v);
		}
		case 2: {
			const runs = p.readUvarint();
			const out = new Array<number>(count);
			let pos = 0;
			for (let i = 0; i < runs; i++) {
				const v = f32 ? p.readF32() : p.readF64();
				const run = p.readUvarint();
				if (pos + run > count) throw new Error("LKW invalid float RLE length");
				out.fill(v, pos, pos + run);
				pos += run;
			}
			p.finish();
			if (pos !== count) throw new Error("LKW invalid float RLE length");
			return out;
		}
		case 3: {
			const out = new Array<number>(count);
			if (f32) {
				F32_VIEW.setFloat32(0, p.readF32(), true);
				let prev = F32_VIEW.getUint32(0, true);
				out[0] = F32_VIEW.getFloat32(0, true);
				for (let i = 1; i < count; i++) {
					const mask = p.readU8();
					let x = 0;
					if ((mask & 1) !== 0) x |= p.readU8();
					if ((mask & 2) !== 0) x |= p.readU8() << 8;
					if ((mask & 4) !== 0) x |= p.readU8() << 16;
					if ((mask & 8) !== 0) x |= p.readU8() << 24;
					prev = (prev ^ x) >>> 0;
					F32_VIEW.setUint32(0, prev, true);
					out[i] = F32_VIEW.getFloat32(0, true);
				}
			} else {
				F64_VIEW.setFloat64(0, p.readF64(), true);
				let prevLo = F64_VIEW.getUint32(0, true);
				let prevHi = F64_VIEW.getUint32(4, true);
				out[0] = F64_VIEW.getFloat64(0, true);
				for (let i = 1; i < count; i++) {
					const mask = p.readU8();
					let xLo = 0;
					let xHi = 0;
					if ((mask & 0x0f) !== 0) {
						if ((mask & 1) !== 0) xLo |= p.readU8();
						if ((mask & 2) !== 0) xLo |= p.readU8() << 8;
						if ((mask & 4) !== 0) xLo |= p.readU8() << 16;
						if ((mask & 8) !== 0) xLo |= p.readU8() << 24;
					}
					if ((mask & 0xf0) !== 0) {
						if ((mask & 16) !== 0) xHi |= p.readU8();
						if ((mask & 32) !== 0) xHi |= p.readU8() << 8;
						if ((mask & 64) !== 0) xHi |= p.readU8() << 16;
						if ((mask & 128) !== 0) xHi |= p.readU8() << 24;
					}
					prevLo = (prevLo ^ xLo) >>> 0;
					prevHi = (prevHi ^ xHi) >>> 0;
					F64_VIEW.setUint32(0, prevLo, true);
					F64_VIEW.setUint32(4, prevHi, true);
					out[i] = F64_VIEW.getFloat64(0, true);
				}
			}
			p.finish();
			return out;
		}
		case 4: {
			const dictLen = p.readUvarint();
			const dict = new Array<number>(dictLen);
			if (f32) {
				for (let i = 0; i < dictLen; i++) dict[i] = p.readF32();
			} else {
				for (let i = 0; i < dictLen; i++) dict[i] = p.readF64();
			}
			const width = p.readU8();
			const indices = unpackBitsNum(p.buf.subarray(p.pos), count, width);
			for (let i = 0; i < count; i++) indices[i] = dict[indices[i]];
			return indices;
		}
		case 5: {
			const scale = p.readU8();
			const factor = (f32 ? POW10_F32 : POW10)[scale];
			if (factor === undefined) {
				throw new Error(`LKW invalid float scale: ${scale}`);
			}
			const ints = decodeIntColNum(p, count, true);
			p.finish();
			if (f32) {
				for (let i = 0; i < count; i++) {
					ints[i] = Math.fround(Math.fround(ints[i]) / factor);
				}
			} else {
				for (let i = 0; i < count; i++) ints[i] /= factor;
			}
			return ints;
		}
		default:
			throw new Error(`LKW unknown float codec: ${codec}`);
	}
}

function decodeStrCol(r: Reader, count: number): string[] {
	const [codec, p] = readFramed(r);
	if (count === 0) {
		p.finish();
		return [];
	}
	switch (codec) {
		case 0: {
			const lens = decodeIntColNum(p, count, false);
			const raw = p.buf.subarray(p.pos);
			const out = new Array<string>(count);
			const full = TEXT_DECODER.decode(raw);
			if (full.length === raw.length) {
				let off = 0;
				for (let i = 0; i < count; i++) {
					const l = lens[i];
					out[i] = full.slice(off, off + l);
					off += l;
				}
				if (off !== raw.length) {
					throw new Error("LKW trailing bytes in str RAW");
				}
				return out;
			}
			let off = 0;
			for (let i = 0; i < count; i++) {
				const l = lens[i];
				out[i] = TEXT_DECODER.decode(raw.subarray(off, off + l));
				off += l;
			}
			if (off !== raw.length) throw new Error("LKW trailing bytes in str RAW");
			return out;
		}
		case 1: {
			const s = p.readStr();
			p.finish();
			return new Array<string>(count).fill(s);
		}
		case 2: {
			const dictLen = p.readUvarint();
			const dict = decodeStrCol(p, dictLen);
			const indices = decodeIntColNum(p, count, false);
			p.finish();
			const out = new Array<string>(count);
			for (let i = 0; i < count; i++) out[i] = dict[indices[i]];
			return out;
		}
		case 3: {
			const shared = decodeIntColNum(p, count, false);
			const sufLens = decodeIntColNum(p, count, false);
			const sufBytes = p.buf.subarray(p.pos);
			const out = new Array<string>(count);
			let fullSuf: string | null = null;
			try {
				const decoded = TEXT_DECODER.decode(sufBytes);
				if (decoded.length === sufBytes.length) fullSuf = decoded;
			} catch {
				// Non-ASCII mid-codepoint split or invalid UTF-8: fall back to exact byte assembly
			}
			if (fullSuf !== null) {
				let prev = "";
				let sufPos = 0;
				for (let i = 0; i < count; i++) {
					const pre = shared[i];
					const slen = sufLens[i];
					const cur = pre === 0
						? fullSuf.slice(sufPos, sufPos + slen)
						: slen === 0
						? prev.slice(0, pre)
						: prev.slice(0, pre) + fullSuf.slice(sufPos, sufPos + slen);
					sufPos += slen;
					out[i] = cur;
					prev = cur;
				}
				if (sufPos !== sufBytes.length) {
					throw new Error("LKW trailing bytes in str PREFIX");
				}
				return out;
			}
			let prevBytes = new Uint8Array(0);
			let sufPos = 0;
			for (let i = 0; i < count; i++) {
				const pre = shared[i];
				const slen = sufLens[i];
				const cur = new Uint8Array(pre + slen);
				cur.set(prevBytes.subarray(0, pre), 0);
				cur.set(sufBytes.subarray(sufPos, sufPos + slen), pre);
				sufPos += slen;
				out[i] = TEXT_DECODER.decode(cur);
				prevBytes = cur;
			}
			if (sufPos !== sufBytes.length) {
				throw new Error("LKW trailing bytes in str PREFIX");
			}
			return out;
		}
		default:
			throw new Error(`LKW unknown str codec: ${codec}`);
	}
}

function decodeBytesCol(r: Reader, count: number): number[][] {
	const [codec, p] = readFramed(r);
	if (count === 0) {
		p.finish();
		return [];
	}
	switch (codec) {
		case 0: {
			const lens = decodeIntColNum(p, count, false);
			const raw = p.buf.subarray(p.pos);
			const out = new Array<number[]>(count);
			let off = 0;
			for (let i = 0; i < count; i++) {
				const l = lens[i];
				out[i] = Array.from(raw.subarray(off, off + l));
				off += l;
			}
			return out;
		}
		case 1: {
			const len = p.readUvarint();
			const b = Array.from(p.readSlice(len));
			p.finish();
			return new Array<number[]>(count).fill(b);
		}
		case 2: {
			const dictLen = p.readUvarint();
			const dict = decodeBytesCol(p, dictLen);
			const indices = decodeIntColNum(p, count, false);
			p.finish();
			const out = new Array<number[]>(count);
			for (let i = 0; i < count; i++) out[i] = dict[indices[i]];
			return out;
		}
		default:
			throw new Error(`LKW unknown bytes codec: ${codec}`);
	}
}

function decodeFixedBytesCol(
	r: Reader,
	width: number,
	count: number,
): number[][] {
	const [codec, p] = readFramed(r);
	if (count === 0 || width === 0) {
		p.finish();
		return new Array<number[]>(count).fill([]);
	}
	if (codec === 0) {
		const raw = p.readSlice(count * width);
		p.finish();
		const out = new Array<number[]>(count);
		for (let i = 0; i < count; i++) {
			out[i] = Array.from(raw.subarray(i * width, (i + 1) * width));
		}
		return out;
	}
	if (codec === 1) {
		const chunk = Array.from(p.readSlice(width));
		p.finish();
		return new Array<number[]>(count).fill(chunk);
	}
	if (codec === 2) {
		const dictLen = p.readUvarint();
		const dictRaw = p.readSlice(dictLen * width);
		const indices = decodeIntColNum(p, count, false);
		p.finish();
		const out = new Array<number[]>(count);
		for (let i = 0; i < count; i++) {
			const idx = indices[i];
			out[i] = Array.from(dictRaw.subarray(idx * width, (idx + 1) * width));
		}
		return out;
	}
	throw new Error(`LKW unknown fixed_bytes codec: ${codec}`);
}

function decodeDyn(r: Reader): unknown {
	const tag = r.readU8();
	switch (tag) {
		case 0x00:
			return null;
		case 0x01:
			return false;
		case 0x02:
			return true;
		case 0x03:
			return r.readSvarintNum();
		case 0x04:
			return r.readUvarint();
		case 0x05:
			return r.readF64();
		case 0x06:
			return r.readF32();
		case 0x07:
			return r.readStr();
		case 0x08: {
			const len = r.readUvarint();
			return Array.from(r.readSlice(len));
		}
		case 0x09: {
			const len = r.readUvarint();
			const out = new Array<unknown>(len);
			for (let i = 0; i < len; i++) out[i] = decodeDyn(r);
			return out;
		}
		case 0x0a: {
			const len = r.readUvarint();
			const obj: Record<string, unknown> = {};
			for (let i = 0; i < len; i++) {
				const k = String(decodeDyn(r));
				obj[k] = decodeDyn(r);
			}
			return obj;
		}
		case 0x0b:
			return Number(r.readSvarint128());
		case 0x0c:
			return Number(r.readUvarint128());
		case 0x0d:
			return String.fromCodePoint(r.readUvarint());
		case 0x0e: {
			r.readUvarint(); // index
			const name = r.readStr();
			const payload = decodeDyn(r);
			return payload === null ? name : { [name]: payload };
		}
		default:
			throw new Error(`LKW unknown dyn tag: ${tag}`);
	}
}

function isOptionType(table: TypeDef[], ty: number): number | undefined {
	if (ty < FIRST_COMPOUND) return undefined;
	const def = table[ty - FIRST_COMPOUND];
	return def?.tag === "option" ? def.inner : undefined;
}

function decodeStructRow(
	r: Reader,
	table: TypeDef[],
	fields: FieldDef[],
): Record<string, unknown> {
	let bitCount = 0;
	for (let i = 0; i < fields.length; i++) {
		const f = fields[i];
		if (f.hasSkips) bitCount++;
		if (f.ty === T_BOOL || isOptionType(table, f.ty) !== undefined) bitCount++;
	}
	const maskBytes = bitCount > 0
		? r.readSlice(Math.ceil(bitCount / 8))
		: undefined;
	let bitIdx = 0;
	const obj: Record<string, unknown> = {};
	for (let i = 0; i < fields.length; i++) {
		const f = fields[i];
		let pres = true;
		if (f.hasSkips) {
			pres = ((maskBytes![bitIdx >>> 3] >>> (bitIdx & 7)) & 1) !== 0;
			bitIdx++;
		}
		const optInner = f.ty === T_BOOL ? undefined : isOptionType(table, f.ty);
		let flag = false;
		if (f.ty === T_BOOL || optInner !== undefined) {
			flag = ((maskBytes![bitIdx >>> 3] >>> (bitIdx & 7)) & 1) !== 0;
			bitIdx++;
		}
		if (!pres) continue;
		if (f.ty === T_BOOL) {
			obj[f.name] = flag;
		} else if (optInner !== undefined) {
			obj[f.name] = flag ? decodeRow(r, table, optInner) : null;
		} else {
			obj[f.name] = decodeRow(r, table, f.ty);
		}
	}
	return obj;
}

function decodeRow(r: Reader, table: TypeDef[], ty: number): unknown {
	switch (ty) {
		case T_UNIT:
			return null;
		case T_BOOL:
			return r.readBool();
		case T_U8:
			return r.readU8();
		case T_I8: {
			const v = r.readU8();
			return v >= 128 ? v - 256 : v;
		}
		case T_U16:
		case T_U32:
		case T_U64:
			return r.readUvarint();
		case T_I16:
		case T_I32:
		case T_I64:
			return r.readSvarintNum();
		case T_U128:
			return Number(r.readUvarint128());
		case T_I128:
			return Number(r.readSvarint128());
		case T_F32:
			return r.readF32();
		case T_F64:
			return r.readF64();
		case T_CHAR:
			return String.fromCodePoint(r.readUvarint());
		case T_STR:
			return r.readStr();
		case T_BYTES: {
			const len = r.readUvarint();
			return Array.from(r.readSlice(len));
		}
		case T_DYN:
			return decodeDyn(r);
	}
	const def = table[ty - FIRST_COMPOUND];
	if (!def) throw new Error(`LKW unknown TypeId: ${ty}`);
	switch (def.tag) {
		case "fixed_bytes":
			return Array.from(r.readSlice(def.len));
		case "option":
			return r.readBool() ? decodeRow(r, table, def.inner) : null;
		case "seq": {
			const hdr = r.readUvarint();
			if (hdr === 0) return [];
			const len = hdr >>> 1;
			if ((hdr & 1) === 1) return decodeColumn(r, table, def.elem, len);
			const out = new Array<unknown>(len);
			for (let i = 0; i < len; i++) out[i] = decodeRow(r, table, def.elem);
			return out;
		}
		case "fixed_array": {
			if (def.elem === T_U8) return Array.from(r.readSlice(def.len));
			if (def.elem === T_I8) {
				const raw = r.readSlice(def.len);
				return Array.from(raw, (b) => (b >= 128 ? b - 256 : b));
			}
			const out = new Array<unknown>(def.len);
			for (let i = 0; i < def.len; i++) out[i] = decodeRow(r, table, def.elem);
			return out;
		}
		case "tuple":
			return def.elems.map((e) => decodeRow(r, table, e));
		case "map": {
			const hdr = r.readUvarint();
			if (hdr === 0) return {};
			const len = hdr >>> 1;
			const obj: Record<string, unknown> = {};
			if ((hdr & 1) === 1) {
				const keys = decodeColumn(r, table, def.key, len);
				const vals = decodeColumn(r, table, def.value, len);
				for (let i = 0; i < len; i++) obj[String(keys[i])] = vals[i];
			} else {
				for (let i = 0; i < len; i++) {
					const k = String(decodeRow(r, table, def.key));
					obj[k] = decodeRow(r, table, def.value);
				}
			}
			return obj;
		}
		case "struct":
			return decodeStructRow(r, table, def.fields);
		case "enum": {
			const slot = r.readUvarint();
			const v = def.variants[slot];
			if (!v) throw new Error(`LKW invalid enum slot: ${slot}`);
			if (v.kind === "unit") return v.name;
			if (v.kind === "newtype") {
				return { [v.name]: decodeRow(r, table, v.inner) };
			}
			if (v.kind === "tuple") {
				return { [v.name]: v.elems.map((e) => decodeRow(r, table, e)) };
			}
			return { [v.name]: decodeStructRow(r, table, v.fields) };
		}
	}
}

function decodeStructColumn(
	r: Reader,
	table: TypeDef[],
	fields: FieldDef[],
	count: number,
): Record<string, unknown>[] {
	const wireFields = r.readUvarint();
	const activeNames: string[] = [];
	const activeCols: unknown[][] = [];
	const activePres: (boolean[] | null)[] = [];
	let anySkips = false;

	for (let fi = 0; fi < wireFields; fi++) {
		const byteLen = r.readUvarint();
		const fcur = new Reader(r.readSlice(byteLen));
		if (fi >= fields.length) continue;
		const f = fields[fi];
		activeNames.push(f.name);
		if (f.hasSkips) {
			anySkips = true;
			const pres = decodeBoolCol(fcur, count);
			let pcnt = 0;
			for (let i = 0; i < count; i++) if (pres[i]) pcnt++;
			const vals = pcnt > 0 ? decodeColumn(fcur, table, f.ty, pcnt) : [];
			activePres.push(pres);
			activeCols.push(vals);
		} else {
			activePres.push(null);
			activeCols.push(decodeColumn(fcur, table, f.ty, count));
		}
	}

	const rows: Record<string, unknown>[] = new Array(count);
	const nf = activeNames.length;
	if (!anySkips) {
		switch (nf) {
			case 0:
				for (let i = 0; i < count; i++) rows[i] = {};
				break;
			case 1: {
				const n0 = activeNames[0],
					c0 = activeCols[0];
				for (let i = 0; i < count; i++) {
					const o: Record<string, unknown> = {};
					o[n0] = c0[i];
					rows[i] = o;
				}
				break;
			}
			case 2: {
				const [n0, n1] = activeNames;
				const [c0, c1] = activeCols;
				for (let i = 0; i < count; i++) {
					const o: Record<string, unknown> = {};
					o[n0] = c0[i];
					o[n1] = c1[i];
					rows[i] = o;
				}
				break;
			}
			case 3: {
				const [n0, n1, n2] = activeNames;
				const [c0, c1, c2] = activeCols;
				for (let i = 0; i < count; i++) {
					const o: Record<string, unknown> = {};
					o[n0] = c0[i];
					o[n1] = c1[i];
					o[n2] = c2[i];
					rows[i] = o;
				}
				break;
			}
			case 4: {
				const [n0, n1, n2, n3] = activeNames;
				const [c0, c1, c2, c3] = activeCols;
				for (let i = 0; i < count; i++) {
					const o: Record<string, unknown> = {};
					o[n0] = c0[i];
					o[n1] = c1[i];
					o[n2] = c2[i];
					o[n3] = c3[i];
					rows[i] = o;
				}
				break;
			}
			case 5: {
				const [n0, n1, n2, n3, n4] = activeNames;
				const [c0, c1, c2, c3, c4] = activeCols;
				for (let i = 0; i < count; i++) {
					const o: Record<string, unknown> = {};
					o[n0] = c0[i];
					o[n1] = c1[i];
					o[n2] = c2[i];
					o[n3] = c3[i];
					o[n4] = c4[i];
					rows[i] = o;
				}
				break;
			}
			case 6: {
				const [n0, n1, n2, n3, n4, n5] = activeNames;
				const [c0, c1, c2, c3, c4, c5] = activeCols;
				for (let i = 0; i < count; i++) {
					const o: Record<string, unknown> = {};
					o[n0] = c0[i];
					o[n1] = c1[i];
					o[n2] = c2[i];
					o[n3] = c3[i];
					o[n4] = c4[i];
					o[n5] = c5[i];
					rows[i] = o;
				}
				break;
			}
			case 7: {
				const [n0, n1, n2, n3, n4, n5, n6] = activeNames;
				const [c0, c1, c2, c3, c4, c5, c6] = activeCols;
				for (let i = 0; i < count; i++) {
					const o: Record<string, unknown> = {};
					o[n0] = c0[i];
					o[n1] = c1[i];
					o[n2] = c2[i];
					o[n3] = c3[i];
					o[n4] = c4[i];
					o[n5] = c5[i];
					o[n6] = c6[i];
					rows[i] = o;
				}
				break;
			}
			case 8: {
				const [n0, n1, n2, n3, n4, n5, n6, n7] = activeNames;
				const [c0, c1, c2, c3, c4, c5, c6, c7] = activeCols;
				for (let i = 0; i < count; i++) {
					const o: Record<string, unknown> = {};
					o[n0] = c0[i];
					o[n1] = c1[i];
					o[n2] = c2[i];
					o[n3] = c3[i];
					o[n4] = c4[i];
					o[n5] = c5[i];
					o[n6] = c6[i];
					o[n7] = c7[i];
					rows[i] = o;
				}
				break;
			}
			default:
				for (let i = 0; i < count; i++) {
					const obj: Record<string, unknown> = {};
					for (let f = 0; f < nf; f++) obj[activeNames[f]] = activeCols[f][i];
					rows[i] = obj;
				}
		}
	} else {
		const cursors = new Int32Array(nf);
		for (let i = 0; i < count; i++) {
			const obj: Record<string, unknown> = {};
			for (let f = 0; f < nf; f++) {
				const pres = activePres[f];
				if (pres === null) {
					obj[activeNames[f]] = activeCols[f][i];
				} else if (pres[i]) {
					obj[activeNames[f]] = activeCols[f][cursors[f]++];
				}
			}
			rows[i] = obj;
		}
	}
	return rows;
}

function decodeColumn(
	r: Reader,
	table: TypeDef[],
	ty: number,
	count: number,
): unknown[] {
	if (count === 0) return [];
	switch (ty) {
		case T_UNIT:
			return new Array<null>(count).fill(null);
		case T_BOOL:
			return decodeBoolCol(r, count);
		case T_U8:
			return Array.from(decodeU8Col(r, count));
		case T_I8:
			return Array.from(decodeU8Col(r, count), (b) => (b >= 128 ? b - 256 : b));
		case T_U16:
		case T_U32:
		case T_U64:
			return decodeIntColNum(r, count, false);
		case T_I16:
		case T_I32:
		case T_I64:
			return decodeIntColNum(r, count, true);
		case T_U128:
		case T_I128: {
			const [codec, p] = readFramed(r);
			const signed = ty === T_I128;
			if (codec === 1) {
				const v = Number(signed ? p.readSvarint128() : p.readUvarint128());
				p.finish();
				return new Array<number>(count).fill(v);
			}
			const out = new Array<number>(count);
			for (let i = 0; i < count; i++) {
				out[i] = Number(signed ? p.readSvarint128() : p.readUvarint128());
			}
			p.finish();
			return out;
		}
		case T_F32:
			return decodeFloatCol(r, count, true);
		case T_F64:
			return decodeFloatCol(r, count, false);
		case T_CHAR: {
			const codes = decodeIntColNum(r, count, false);
			const out = new Array<string>(count);
			for (let i = 0; i < count; i++) out[i] = String.fromCodePoint(codes[i]);
			return out;
		}
		case T_STR:
			return decodeStrCol(r, count);
		case T_BYTES:
			return decodeBytesCol(r, count);
		case T_DYN: {
			const [, p] = readFramed(r);
			const out = new Array<unknown>(count);
			for (let i = 0; i < count; i++) out[i] = decodeDyn(p);
			p.finish();
			return out;
		}
	}
	const def = table[ty - FIRST_COMPOUND];
	if (!def) throw new Error(`LKW unknown TypeId: ${ty}`);
	switch (def.tag) {
		case "fixed_bytes":
			return decodeFixedBytesCol(r, def.len, count);
		case "option": {
			const pres = decodeBoolCol(r, count);
			let someCount = 0;
			for (let i = 0; i < count; i++) if (pres[i]) someCount++;
			const vals = someCount > 0
				? decodeColumn(r, table, def.inner, someCount)
				: [];
			const out = new Array<unknown>(count);
			let vi = 0;
			for (let i = 0; i < count; i++) out[i] = pres[i] ? vals[vi++] : null;
			return out;
		}
		case "seq": {
			const lens = decodeIntColNum(r, count, false);
			let total = 0;
			for (let i = 0; i < count; i++) total += lens[i];
			const flat = total > 0 ? decodeColumn(r, table, def.elem, total) : [];
			const out = new Array<unknown[]>(count);
			let pos = 0;
			for (let i = 0; i < count; i++) {
				const l = lens[i];
				out[i] = flat.slice(pos, pos + l);
				pos += l;
			}
			return out;
		}
		case "fixed_array": {
			const flat = def.len > 0
				? decodeColumn(r, table, def.elem, count * def.len)
				: [];
			const out = new Array<unknown[]>(count);
			for (let i = 0; i < count; i++) {
				out[i] = flat.slice(i * def.len, (i + 1) * def.len);
			}
			return out;
		}
		case "tuple": {
			const cols = def.elems.map((e) => decodeColumn(r, table, e, count));
			const k = cols.length;
			const out = new Array<unknown[]>(count);
			if (k === 2) {
				const [c0, c1] = cols;
				for (let i = 0; i < count; i++) out[i] = [c0[i], c1[i]];
			} else {
				for (let i = 0; i < count; i++) {
					const row = new Array<unknown>(k);
					for (let j = 0; j < k; j++) row[j] = cols[j][i];
					out[i] = row;
				}
			}
			return out;
		}
		case "map": {
			const lens = decodeIntColNum(r, count, false);
			let total = 0;
			for (let i = 0; i < count; i++) total += lens[i];
			const keys = total > 0 ? decodeColumn(r, table, def.key, total) : [];
			const vals = total > 0 ? decodeColumn(r, table, def.value, total) : [];
			const out = new Array<Record<string, unknown>>(count);
			let pos = 0;
			for (let i = 0; i < count; i++) {
				const l = lens[i];
				const obj: Record<string, unknown> = {};
				for (let j = 0; j < l; j++) {
					obj[String(keys[pos + j])] = vals[pos + j];
				}
				pos += l;
				out[i] = obj;
			}
			return out;
		}
		case "struct":
			return decodeStructColumn(r, table, def.fields, count);
		case "enum": {
			const slots = decodeIntColNum(r, count, false);
			const nv = def.variants.length;
			const counts = new Int32Array(nv);
			for (let i = 0; i < count; i++) counts[slots[i]]++;
			const payloads: (unknown[] | undefined)[] = new Array(nv);
			const unitNames: (string | undefined)[] = new Array(nv);
			for (let s = 0; s < nv; s++) {
				const vcnt = counts[s];
				if (vcnt === 0) continue;
				const v = def.variants[s];
				const vname = v.name;
				if (v.kind === "unit") {
					unitNames[s] = vname;
				} else if (v.kind === "newtype") {
					const inner = decodeColumn(r, table, v.inner, vcnt);
					for (let i = 0; i < vcnt; i++) {
						const o: Record<string, unknown> = {};
						o[vname] = inner[i];
						inner[i] = o;
					}
					payloads[s] = inner;
				} else if (v.kind === "tuple") {
					const cols = v.elems.map((e) => decodeColumn(r, table, e, vcnt));
					const k = cols.length;
					const arr = new Array<Record<string, unknown>>(vcnt);
					if (k === 2) {
						const [c0, c1] = cols;
						for (let i = 0; i < vcnt; i++) {
							const o: Record<string, unknown> = {};
							o[vname] = [c0[i], c1[i]];
							arr[i] = o;
						}
					} else {
						for (let i = 0; i < vcnt; i++) {
							const tup = new Array<unknown>(k);
							for (let j = 0; j < k; j++) tup[j] = cols[j][i];
							const o: Record<string, unknown> = {};
							o[vname] = tup;
							arr[i] = o;
						}
					}
					payloads[s] = arr;
				} else {
					const structs = decodeStructColumn(r, table, v.fields, vcnt);
					const arr: unknown[] = structs;
					for (let i = 0; i < vcnt; i++) {
						const o: Record<string, unknown> = {};
						o[vname] = structs[i];
						arr[i] = o;
					}
					payloads[s] = arr;
				}
			}
			const cursors = new Int32Array(nv);
			const out = new Array<unknown>(count);
			for (let i = 0; i < count; i++) {
				const s = slots[i];
				const u = unitNames[s];
				out[i] = u !== undefined ? u : payloads[s]![cursors[s]++];
			}
			return out;
		}
	}
}

function decodeBody(body: Uint8Array, selfDescribing: boolean): unknown {
	if (!selfDescribing) {
		throw new Error(
			"LKW frame is not self-describing and no external schema was supplied",
		);
	}
	const r = new Reader(body);
	const table = decodeSchemaTable(r);
	const rootTy = r.readUvarint();
	const val = decodeRow(r, table, rootTy);
	r.finish();
	return val;
}

function parseFrameHeader(bytes: Uint8Array): {
	selfDescribing: boolean;
	comp: number;
	r: Reader;
} {
	if (bytes.length < 2) throw new Error("LKW frame truncated");
	if (bytes[0] !== MAGIC) throw new Error(`LKW invalid magic: ${bytes[0]}`);
	const flags = bytes[1];
	if ((flags & FLAG_VERSION_MASK) !== VERSION) {
		throw new Error("LKW unsupported version");
	}
	if ((flags & FLAG_RESERVED_MASK) !== 0) {
		throw new Error("LKW reserved flags set");
	}
	const r = new Reader(bytes.subarray(2));
	if ((flags & FLAG_HAS_SCHEMA_HASH) !== 0) r.readSlice(8);
	return {
		selfDescribing: (flags & FLAG_SELF_DESCRIBING) !== 0,
		comp: flags & FLAG_COMP_MASK,
		r,
	};
}

/** Synchronously decodes an uncompressed or LZ4-compressed LKW v1 frame. */
export function decodeWireSync(bytes: Uint8Array): unknown {
	const { selfDescribing, comp, r } = parseFrameHeader(bytes);
	let body: Uint8Array;
	if (comp === FLAG_COMP_NONE) {
		body = r.buf.subarray(r.pos);
	} else if (comp === FLAG_COMP_LZ4) {
		const expected = r.readUvarint();
		body = lz4Decompress(r.buf.subarray(r.pos), expected);
	} else if (comp === FLAG_COMP_DEFLATE) {
		throw new Error("LKW Deflate frame requires async decodeWire()");
	} else {
		throw new Error(`LKW unsupported compression flag: ${comp}`);
	}
	return decodeBody(body, selfDescribing);
}

/** Decodes any LKW v1 frame (uncompressed, LZ4, or Raw Deflate). */
export async function decodeWire(bytes: Uint8Array): Promise<unknown> {
	const { selfDescribing, comp, r } = parseFrameHeader(bytes);
	if (comp === FLAG_COMP_DEFLATE) {
		const expected = r.readUvarint();
		const body = await inflateRaw(r.buf.subarray(r.pos));
		if (body.length !== expected) {
			throw new Error(
				`LKW deflate decoded ${body.length} bytes, expected ${expected}`,
			);
		}
		return decodeBody(body, selfDescribing);
	}
	return decodeWireSync(bytes);
}

// ---------------------------------------------------------------------------
// Self-describing LKW v1 encoder (with columnar SoA for object arrays)
// ---------------------------------------------------------------------------

function encodeDyn(w: Writer, value: unknown): void {
	if (value === null || value === undefined) {
		w.pushU8(0x00);
	} else if (typeof value === "boolean") {
		w.pushU8(value ? 0x02 : 0x01);
	} else if (typeof value === "number") {
		if (
			Number.isInteger(value) && value >= -9007199254740991 &&
			value <= 9007199254740991
		) {
			w.pushU8(0x03);
			w.pushSvarint(value);
		} else {
			w.pushU8(0x05);
			w.pushF64(value);
		}
	} else if (typeof value === "bigint") {
		w.pushU8(0x03);
		w.pushSvarintBig(value);
	} else if (typeof value === "string") {
		w.pushU8(0x07);
		w.pushStr(value);
	} else if (value instanceof Uint8Array) {
		w.pushU8(0x08);
		w.pushUvarint(value.length);
		w.pushBytes(value);
	} else if (Array.isArray(value)) {
		w.pushU8(0x09);
		w.pushUvarint(value.length);
		for (const item of value) encodeDyn(w, item);
	} else if (typeof value === "object") {
		const entries = Object.entries(value as Record<string, unknown>).filter(
			([, v]) => v !== undefined,
		);
		w.pushU8(0x0a);
		w.pushUvarint(entries.length);
		for (const [k, v] of entries) {
			w.pushU8(0x07);
			w.pushStr(k);
			encodeDyn(w, v);
		}
	} else {
		w.pushU8(0x00);
	}
}

function isPlainObject(v: unknown): v is Record<string, unknown> {
	return typeof v === "object" && v !== null && !Array.isArray(v) &&
		!(v instanceof Uint8Array);
}

function writeFramedPayload(
	w: Writer,
	codec: number,
	payload: Uint8Array,
): void {
	w.pushU8(codec);
	w.pushUvarint(payload.length);
	w.pushBytes(payload);
}

function encodeBoolColumn(w: Writer, values: boolean[]): void {
	let trueCount = 0;
	for (const b of values) if (b) trueCount++;
	if (trueCount === 0) {
		writeFramedPayload(w, 0, new Uint8Array(0));
		return;
	}
	if (trueCount === values.length) {
		writeFramedPayload(w, 1, new Uint8Array(0));
		return;
	}
	const bitmap = new Uint8Array(Math.ceil(values.length / 8));
	for (let i = 0; i < values.length; i++) {
		if (values[i]) bitmap[i >>> 3] |= 1 << (i & 7);
	}
	writeFramedPayload(w, 2, bitmap);
}

function encodeStrColumn(w: Writer, values: string[]): void {
	if (values.length > 0 && values.every((s) => s === values[0])) {
		const p = new Writer(values[0].length + 4);
		p.pushStr(values[0]);
		writeFramedPayload(w, 1, p.toBytes());
		return;
	}
	const encoded = values.map((s) => TEXT_ENCODER.encode(s));
	const lens = new Writer(values.length * 2);
	let total = 0;
	for (const b of encoded) {
		lens.pushUvarint(b.length);
		total += b.length;
	}
	const p = new Writer(total + values.length * 2 + 8);
	writeFramedPayload(p, 0, lens.toBytes());
	for (const b of encoded) p.pushBytes(b);
	writeFramedPayload(w, 0, p.toBytes());
}

function encodeI64Column(w: Writer, values: number[]): void {
	if (values.length > 0 && values.every((v) => v === values[0])) {
		const p = new Writer(10);
		p.pushSvarint(values[0]);
		writeFramedPayload(w, 1, p.toBytes());
		return;
	}
	const p = new Writer(values.length * 2);
	for (let i = 0; i < values.length; i++) p.pushSvarint(values[i]);
	writeFramedPayload(w, 0, p.toBytes());
}

function encodeF64Column(w: Writer, values: number[]): void {
	if (values.length > 0 && values.every((v) => Object.is(v, values[0]))) {
		const p = new Writer(8);
		p.pushF64(values[0]);
		writeFramedPayload(w, 1, p.toBytes());
		return;
	}
	const p = new Writer(values.length * 8);
	for (const v of values) p.pushF64(v);
	writeFramedPayload(w, 0, p.toBytes());
}

type ColKind = "bool" | "i64" | "f64" | "str" | "dyn";

function inferColKind(values: unknown[]): ColKind {
	let kind: ColKind | null = null;
	for (const v of values) {
		if (v === null || v === undefined) return "dyn";
		let k: ColKind;
		if (typeof v === "boolean") k = "bool";
		else if (typeof v === "string") k = "str";
		else if (typeof v === "number") {
			k = Number.isInteger(v) && v >= -9007199254740991 && v <= 9007199254740991
				? "i64"
				: "f64";
		} else {
			return "dyn";
		}
		if (kind === null) kind = k;
		else if (kind !== k) {
			if ((kind === "i64" && k === "f64") || (kind === "f64" && k === "i64")) {
				kind = "f64";
			} else return "dyn";
		}
	}
	return kind ?? "dyn";
}

function colKindTypeId(k: ColKind): number {
	switch (k) {
		case "bool":
			return T_BOOL;
		case "i64":
			return T_I64;
		case "f64":
			return T_F64;
		case "str":
			return T_STR;
		default:
			return T_DYN;
	}
}

function encodeTypedCol(w: Writer, kind: ColKind, values: unknown[]): void {
	switch (kind) {
		case "bool":
			encodeBoolColumn(w, values as boolean[]);
			break;
		case "i64":
			encodeI64Column(w, values as number[]);
			break;
		case "f64":
			encodeF64Column(w, values as number[]);
			break;
		case "str":
			encodeStrColumn(w, values as string[]);
			break;
		default: {
			const p = new Writer(values.length * 4);
			for (const v of values) encodeDyn(p, v);
			writeFramedPayload(w, 0, p.toBytes());
			break;
		}
	}
}

function encodeValueBody(value: unknown): Uint8Array {
	const schemaDefs: Uint8Array[] = [];
	const addDef = (defBytes: Uint8Array): number => {
		const id = FIRST_COMPOUND + schemaDefs.length;
		schemaDefs.push(defBytes);
		return id;
	};
	const encodeStructDef = (
		fields: Array<{ name: string; ty: number }>,
	): number => {
		const d = new Writer(32);
		d.pushU8(0x17);
		d.pushUvarint(fields.length);
		for (const f of fields) {
			d.pushStr(f.name);
			d.pushUvarint(f.ty);
			d.pushU8(0); // has_skips = false
		}
		return addDef(d.toBytes());
	};
	const encodeSeqDef = (elemTy: number): number => {
		const d = new Writer(8);
		d.pushU8(0x13);
		d.pushUvarint(elemTy);
		return addDef(d.toBytes());
	};

	const data = new Writer(128);
	let rootTy: number;

	const encodeNode = (val: unknown, out: Writer): number => {
		if (Array.isArray(val) && val.length >= 4 && val.every(isPlainObject)) {
			const keySet = new Set<string>();
			for (const row of val) {
				for (const [k, v] of Object.entries(row)) {
					if (v !== undefined) keySet.add(k);
				}
			}
			const keys = Array.from(keySet);
			const kinds = keys.map((k) => inferColKind(val.map((r) => r[k])));
			const structTy = encodeStructDef(
				keys.map((name, i) => ({ name, ty: colKindTypeId(kinds[i]) })),
			);
			const seqTy = encodeSeqDef(structTy);
			out.pushUvarint((val.length << 1) | 1);
			out.pushUvarint(keys.length);
			for (let fi = 0; fi < keys.length; fi++) {
				const fbuf = new Writer(val.length * 4);
				encodeTypedCol(
					fbuf,
					kinds[fi],
					val.map((r) => r[keys[fi]]),
				);
				const fb = fbuf.toBytes();
				out.pushUvarint(fb.length);
				out.pushBytes(fb);
			}
			return seqTy;
		}
		if (isPlainObject(val)) {
			const entries = Object.entries(val).filter(([, v]) => v !== undefined);
			const fieldDefs: Array<{ name: string; ty: number }> = [];
			const fieldBufs: Uint8Array[] = [];
			const boolFlags: boolean[] = [];
			for (const [name, v] of entries) {
				if (typeof v === "boolean") {
					fieldDefs.push({ name, ty: T_BOOL });
					boolFlags.push(v);
					fieldBufs.push(new Uint8Array(0));
				} else {
					const fw = new Writer(32);
					const ty = encodeNode(v, fw);
					fieldDefs.push({ name, ty });
					fieldBufs.push(fw.toBytes());
				}
			}
			const structTy = encodeStructDef(fieldDefs);
			if (boolFlags.length > 0) {
				const mask = new Uint8Array(Math.ceil(boolFlags.length / 8));
				for (let i = 0; i < boolFlags.length; i++) {
					if (boolFlags[i]) mask[i >>> 3] |= 1 << (i & 7);
				}
				out.pushBytes(mask);
			}
			for (const fb of fieldBufs) {
				if (fb.length > 0) out.pushBytes(fb);
			}
			return structTy;
		}
		encodeDyn(out, val);
		return T_DYN;
	};

	rootTy = encodeNode(value, data);
	const body = new Writer(64 + data.toBytes().length);
	body.pushUvarint(schemaDefs.length);
	for (const def of schemaDefs) body.pushBytes(def);
	body.pushUvarint(rootTy);
	body.pushBytes(data.toBytes());
	return body.toBytes();
}

/** Encodes `value` into a self-describing LKW v1 binary frame. */
export async function encodeWire(
	value: unknown,
	transport: WireTransport = "wire",
): Promise<Uint8Array> {
	const body = encodeValueBody(value);
	let flags = VERSION | FLAG_SELF_DESCRIBING;
	let payload = body;
	let compressed = false;

	if (
		(transport === "wire" || transport === "wire+lz4") && body.length >= 384
	) {
		const c = lz4Compress(body);
		if (c.length + 16 < body.length) {
			flags |= FLAG_COMP_LZ4;
			payload = c;
			compressed = true;
		}
	} else if (transport === "wire+deflate" && body.length >= 192) {
		const c = await deflateRaw(body);
		if (c.length + 16 < body.length) {
			flags |= FLAG_COMP_DEFLATE;
			payload = c;
			compressed = true;
		}
	}

	const frame = new Writer(2 + (compressed ? 5 : 0) + payload.length);
	frame.pushU8(MAGIC);
	frame.pushU8(flags);
	if (compressed) frame.pushUvarint(body.length);
	frame.pushBytes(payload);
	return frame.toBytes();
}
