//! What each operation wrote for the fixtures when its pin was last renewed.
//!
//! A cache is only right while equal keys mean equal bytes. The recipe and its inputs
//! are in every key already; the code that turns them into bytes was not, and a number
//! that someone must remember to raise does not put it there. So every key holds the
//! pin of its operation: the digests of what that operation writes for the recipes in
//! `recipes/` and two small shapes beside them.
//!
//! Change the kernel, the mip filter or the file writer so that one of those bytes
//! moves, and `operations_write_what_their_pins_say` fails. The only way to pass it is
//! to renew the digests here, and renewing them names every result afresh. Nothing
//! built before the change can then be taken for a result of the code after it.
//!
//! That holds from the renewal on, and not before it. The test reads the sources; a run
//! does not know that they changed. A tool built between the change and the renewal
//! takes the results of the old code from an old store, and leaves results of the new
//! code there under the old names. So until the pin is renewed, run into a fresh store
//! and throw it away. "Changing an operation" in the readme has the steps, and
//! `an_old_store_is_stale_until_the_pin_is_renewed` shows both sides.
//!
//! Raise `version` as well when a change moves bytes that none of these shapes shows.
//! No test can tell you that one, and an old store stays stale until you do.
use serde::Serialize;

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Pin {
	pub version: u32,
	/// SHA-256 of each pinned result, in the order the test lists them.
	pub digests: &'static [&'static str],
}

/// The vertex and index buffers of `revolve`, before any file is written.
pub const REVOLVE: Pin = Pin {
	version: 2,
	digests: &[
		"c02e2a4df9974830c7a424d9244d0b6d25ad5f837ac64c0ca4b9e4bf9d13e8e3",
		"a9c8f83d7d2a3028065adc3bb3d4aa6b0d6a3c865a17ae225dc856d8f2424e46",
		"70016e62ab53afe6dcef7511b113f905957fef85e5fec5309173b59e13e982bc",
		"327edc5a6811ca4c443a59ec3e587e936e56d7dfe111fdef7a773e207883d157",
		"5c8541d2eed4158e112c345f36a0ad4108a0a2f903b98a2b0cb5da970e4d2b1b",
		"72205125b8990a7e3f3fd266f0eaae340402531902947c0003699fd317c40288",
	],
};

/// The mips that `texture` hands to the encoder. What the encoder makes of them is
/// pinned by the encoder's own digest and options, in the same key.
pub const TEXTURE: Pin = Pin {
	version: 1,
	digests: &[
		"f8a05f07a15dcaaa4c25698480be32dda5f45ac73e1aeb5501f515bc0941c346",
		"50cc9f227c09ec17a9d9bc1d7eed99f628905e48412a4e1e68f539b12eeb7536",
		"caf2a97fa7d8715726c71dffd64cdbee6f9e99c653afa2c0f0a8f90cb2bcae83",
		"caf2a97fa7d8715726c71dffd64cdbee6f9e99c653afa2c0f0a8f90cb2bcae83",
	],
};

/// The `.glb` files. Part of every revision's name.
pub const GLB: Pin = Pin {
	version: 1,
	digests: &[
		"949fef039afc7deab8ea6091d0710b85fe120f76711c10accf4c5c9c348a2106",
		"0653291ea60e3f552a8413b1b66127b4364b378ff000f84f958536928078dafa",
		"40408da15ae180e14ebfb18f1f657afe306f38e2be5127c894b629ebae506b77",
		"c3ceb37e1dc80b50bd182f0c7fdfc2de7cc67f05f5d9f045ba6d386cfcdac9da",
		"f25fb7a6838072be22a2a9efa483409fbdd6c76cc906e750a39e674d546fc6f2",
		"51cba3a731959b0ebfe398d7b7642a275b471c34f1163ece1123925af03aa5ad",
	],
};

/// The pin of every operation, as one evaluation holds them.
#[derive(Clone, Copy)]
pub struct Pins {
	pub revolve: &'static Pin,
	pub texture: &'static Pin,
	pub glb: &'static Pin,
}

pub const CURRENT: Pins = Pins {
	revolve: &REVOLVE,
	texture: &TEXTURE,
	glb: &GLB,
};
