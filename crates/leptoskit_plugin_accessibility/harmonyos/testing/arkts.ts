// The slice of `@kit.ArkTS` the plugin uses, over the web's own decoder.
// deno-lint-ignore no-namespace
export namespace util {
	export class TextDecoder {
		private constructor(private readonly decoder: globalThis.TextDecoder) {}
		static create(encoding: string, options: { fatal: boolean }): TextDecoder {
			return new TextDecoder(new globalThis.TextDecoder(encoding, options));
		}
		decodeToString(bytes: Uint8Array): string {
			return this.decoder.decode(bytes as Uint8Array<ArrayBuffer>);
		}
	}
}
