// The shape of a built client: what `wasm-bindgen` writes for a crate whose
// Rust has JavaScript of its own.
import { scroll } from "./snippets/leptoskit_web-0c938b5ee1188aa1/inline0.js";
import * as post from "./snippets/leptoskit_web-0c938b5ee1188aa1/src/post.js";

export default function start() {
	return [scroll, post];
}
