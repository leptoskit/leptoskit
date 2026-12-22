// The binary framing shared with crates/leptoskit_plugin_health/src/wire.rs:
// little-endian numbers, and strings as a byte length followed by UTF-8.
import { INVALID_ARGUMENT, PluginError } from "../plugins";

const ABSENT_LENGTH = 0xffffffff;

/** Builds a reply. */
export class WireWriter {
	private chunks: Uint8Array[] = [];
	private total = 0;

	u32(value: number): this {
		const buf = new ArrayBuffer(4);
		new DataView(buf).setUint32(0, value >>> 0, true);
		return this.push(new Uint8Array(buf));
	}

	i64(value: number): this {
		const buf = new ArrayBuffer(8);
		new DataView(buf).setBigInt64(0, BigInt(Math.trunc(value)), true);
		return this.push(new Uint8Array(buf));
	}

	f64(value: number): this {
		const buf = new ArrayBuffer(8);
		new DataView(buf).setFloat64(0, value, true);
		return this.push(new Uint8Array(buf));
	}

	optionalString(value: string | undefined): this {
		if (value === undefined) {
			return this.u32(ABSENT_LENGTH);
		}
		return this.string(value);
	}

	string(value: string): this {
		const encoded = encodeUtf8(value);
		this.u32(encoded.byteLength);
		return this.push(encoded);
	}

	/** Adds bytes another writer made. */
	raw(value: ArrayBuffer): this {
		return this.push(new Uint8Array(value));
	}

	private push(bytes: Uint8Array): this {
		this.chunks.push(bytes);
		this.total += bytes.byteLength;
		return this;
	}

	bytes(): ArrayBuffer {
		const out = new Uint8Array(this.total);
		let offset = 0;
		for (const chunk of this.chunks) {
			out.set(chunk, offset);
			offset += chunk.byteLength;
		}
		return out.buffer;
	}
}

function encodeUtf8(text: string): Uint8Array {
	const bytes: number[] = [];
	for (let i = 0; i < text.length; i++) {
		let code = text.charCodeAt(i);
		if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
			const low = text.charCodeAt(i + 1);
			if (low >= 0xdc00 && low <= 0xdfff) {
				code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
				i += 1;
			}
		}
		if (code < 0x80) {
			bytes.push(code);
		} else if (code < 0x800) {
			bytes.push(0xc0 | (code >> 6), 0x80 | (code & 0x3f));
		} else if (code < 0x10000) {
			bytes.push(
				0xe0 | (code >> 12),
				0x80 | ((code >> 6) & 0x3f),
				0x80 | (code & 0x3f),
			);
		} else {
			bytes.push(
				0xf0 | (code >> 18),
				0x80 | ((code >> 12) & 0x3f),
				0x80 | ((code >> 6) & 0x3f),
				0x80 | (code & 0x3f),
			);
		}
	}
	return new Uint8Array(bytes);
}

/** Reads a request, and refuses one that is cut short or too long. */
export class WireReader {
	private view: DataView;
	private at = 0;

	constructor(payload: ArrayBuffer) {
		this.view = new DataView(payload);
	}

	u32(): number {
		return this.view.getUint32(this.take(4), true);
	}

	i64(): number {
		return Number(this.view.getBigInt64(this.take(8), true));
	}

	/** Tokens are made here, from ASCII alone. */
	token(): string {
		return this.ascii(this.u32());
	}

	optionalToken(): string | undefined {
		const length = this.u32();
		return length === ABSENT_LENGTH ? undefined : this.ascii(length);
	}

	finish(): void {
		if (this.at !== this.view.byteLength) {
			throw new PluginError(INVALID_ARGUMENT);
		}
	}

	private ascii(length: number): string {
		const start = this.take(length);
		let text = "";
		for (let index = start; index < start + length; index++) {
			text += String.fromCharCode(this.view.getUint8(index));
		}
		return text;
	}

	private take(length: number): number {
		const start = this.at;
		if (start + length > this.view.byteLength) {
			throw new PluginError(INVALID_ARGUMENT);
		}
		this.at = start + length;
		return start;
	}
}
