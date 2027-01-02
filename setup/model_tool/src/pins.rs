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
	version: 3,
	digests: &[
		"9cf88b2f6304e8bbdbd9273f78fbaad1c4bc2f289b931498727c7291ee70cc09",
		"1848807afef072fceb896ac663d30847ab97dcd7fc65a129f3a19db6306f6463",
		"5ee5664fe7ca1d910a2bf902b5ef3a83f1a2e13dde177283134717dcce748ae2",
		"7ff991c485f0c32721fbe5529f55a6925808ff0f7b03ead4a0e91647538d2faf",
		"e263eb1492360a991db61c62207806183be9b4f2b8797296d8bb25b39aedf0a4",
		"59267813450421a37019516451aeb0bd889cac9e697687c7eca3c0de40ce52ed",
	],
};

/// What `fit` finds in a made-up case whose answer is known: its numbers and report as the
/// store keeps them, and then the buffers of its surface.
pub const FIT: Pin = Pin {
	version: 1,
	digests: &[
		"ca9f1fce50b48a693c0c0ce3904026b7d6e1fcb6547bf815bc392b0da12b70c1",
		"96d67b698bcc35929024ccc8d11a0e2c95fc82bba964af0db93cc65e3ed244ca",
	],
};

/// What `warp` makes of that: its report, and then the buffers of its surface.
pub const WARP: Pin = Pin {
	version: 1,
	digests: &[
		"435fb767b72ede35a07c3211e566a3ae0cffa96fb8a9df16da17e5cf9646e101",
		"fdd087dd08f2fd8b8e59c61dafa874d379533a1996d92adf0a5c963e9df160f7",
	],
};

/// The mips that `texture` hands to an encoder. What the encoder makes of them is
/// pinned by the encoder's own name and options, in the same key.
pub const TEXTURE: Pin = Pin {
	version: 1,
	digests: &[
		"f8a05f07a15dcaaa4c25698480be32dda5f45ac73e1aeb5501f515bc0941c346",
		"50cc9f227c09ec17a9d9bc1d7eed99f628905e48412a4e1e68f539b12eeb7536",
		"caf2a97fa7d8715726c71dffd64cdbee6f9e99c653afa2c0f0a8f90cb2bcae83",
		"caf2a97fa7d8715726c71dffd64cdbee6f9e99c653afa2c0f0a8f90cb2bcae83",
	],
};

/// The texture files that the encoder in this tool writes for the same mips. This names
/// that encoder, and so stands in the key of every texture that it encodes.
pub const DIRECT: Pin = Pin {
	version: 1,
	digests: &[
		"4c61aec06261112bbb3ac7bbf070993b835034e45265f8eac3828dbe097add1c",
		"3c2bc8ee47a61af89c52534d3d64f699fc40196f12b08ba234038b6c1968283d",
		"98ad049e60f69e69d49f90b272fdf5a4ec19f3b2e2f446de218a3bc6cb94fdbf",
		"98ad049e60f69e69d49f90b272fdf5a4ec19f3b2e2f446de218a3bc6cb94fdbf",
	],
};

/// The `.glb` files. Part of every revision's name.
pub const GLB: Pin = Pin {
	version: 2,
	digests: &[
		"873e06a367c0e52ffd9b6c625c64b553739e03800030f21b6487fb4894d97d1b",
		"61ac5b27a78e3e2c83fa2cfa7978f44b4a3daccd902bbaea80fa4fd52888ae51",
		"9f0919e2fafa6119892b5466f41ae980cea1c99f8a7daaf1b7115643c06f464c",
		"07038a4a48fc1b2544a7c89009b32b4885022e9f32a7bb2fe817ef3b072facd8",
		"2e23f0130ba38f173ad13528db1a03f741dcb22a952f1941adacf2caf2da4c34",
		"8678b5c9468214ff4eb45c3413b360eb650c5c4f771cbff3e4f679cc72373629",
	],
};

/// The pin of every operation, as one evaluation holds them.
#[derive(Clone, Copy)]
pub struct Pins {
	pub revolve: &'static Pin,
	pub fit: &'static Pin,
	pub warp: &'static Pin,
	pub texture: &'static Pin,
	pub glb: &'static Pin,
}

pub const CURRENT: Pins = Pins {
	revolve: &REVOLVE,
	fit: &FIT,
	warp: &WARP,
	texture: &TEXTURE,
	glb: &GLB,
};
