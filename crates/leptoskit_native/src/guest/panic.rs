//! Guest panic capture into a static buffer exported via `leptoskit_panic_info`.
//!
//! When a Wasm guest panics, the interpreter sees an `unreachable` trap. This
//! module installs a panic hook that formats the panic message and source
//! location as UTF-8 JSON into a fixed static buffer without heap allocation,
//! and exposes the buffer's `(ptr, len)` through the optional
//! `leptoskit_panic_info() -> i64` export. The host calls that export after a
//! trap to attach the panic text to the trace outcome. No new host import is
//! required, so older hosts continue to load newer guests.

#![allow(unsafe_code)]

use std::cell::UnsafeCell;
#[cfg(target_arch = "wasm32")]
use std::panic::PanicHookInfo;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

/// Static buffer capacity in bytes for the formatted panic payload.
pub const PANIC_BUFFER_CAP: usize = 4096;

/// Maximum bytes reserved for the escaped source file path inside the JSON
/// payload so the message always keeps most of the buffer.
const MAX_FILE_BYTES: usize = 512;

struct PanicBuffer {
	bytes: [u8; PANIC_BUFFER_CAP],
	len: usize,
}

impl PanicBuffer {
	const fn new() -> Self {
		Self {
			bytes: [0; PANIC_BUFFER_CAP],
			len: 0,
		}
	}

	fn clear(&mut self) {
		self.len = 0;
	}

	fn push_bytes(&mut self, data: &[u8]) {
		let remaining = PANIC_BUFFER_CAP.saturating_sub(self.len);
		let take = data.len().min(remaining);
		self.bytes[self.len..self.len + take].copy_from_slice(&data[..take]);
		self.len += take;
	}
}

struct PanicSlot {
	locked: AtomicBool,
	data: UnsafeCell<PanicBuffer>,
}

// SAFETY: All reads and writes to `data` are serialized by `locked`. On
// `wasm32-unknown-unknown` execution is single-threaded, and on host test
// targets the atomic lock prevents concurrent access.
unsafe impl Sync for PanicSlot {}

static PANIC_SLOT: PanicSlot = PanicSlot {
	locked: AtomicBool::new(false),
	data: UnsafeCell::new(PanicBuffer::new()),
};

#[cfg(target_arch = "wasm32")]
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// Installs the guest panic hook once, chaining any previously installed hook.
#[cfg(target_arch = "wasm32")]
pub fn install() {
	if INSTALLED.swap(true, Ordering::AcqRel) {
		return;
	}

	let previous = std::panic::take_hook();
	std::panic::set_hook(Box::new(move |info| {
		record_panic_info(info);
		previous(info);
	}));
}

#[cfg(target_arch = "wasm32")]
fn record_panic_info(info: &PanicHookInfo<'_>) {
	let message = info
		.payload()
		.downcast_ref::<&str>()
		.copied()
		.or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
		.unwrap_or("panic");
	let location = info
		.location()
		.map(|loc| (loc.file(), loc.line(), loc.column()));
	write_panic_json(message, location);
}

/// Formats a panic message and optional `(file, line, column)` as valid UTF-8
/// JSON into the static panic buffer without heap allocation.
pub(crate) fn write_panic_json(message: &str, location: Option<(&str, u32, u32)>) {
	if PANIC_SLOT
		.locked
		.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
		.is_err()
	{
		return;
	}

	// Build the suffix into a small stack buffer first so we know its exact
	// byte length and can bound the escaped message without breaking JSON.
	let mut suffix = StackBuf::<{ MAX_FILE_BYTES + 128 }>::new();
	suffix.push_str("\"");

	if let Some((file, line, column)) = location {
		suffix.push_str(",\"file\":\"");
		suffix.push_json_escaped(file, MAX_FILE_BYTES);
		suffix.push_str("\",\"line\":");
		suffix.push_u32(line);
		suffix.push_str(",\"column\":");
		suffix.push_u32(column);
	}

	suffix.push_str("}");

	// SAFETY: `PANIC_SLOT.locked` is held exclusively by this call.
	let buf = unsafe { &mut *PANIC_SLOT.data.get() };
	buf.clear();
	let prefix = b"{\"message\":\"";
	buf.push_bytes(prefix);

	let message_budget = PANIC_BUFFER_CAP
		.saturating_sub(prefix.len())
		.saturating_sub(suffix.len);
	write_json_escaped_into(buf, message, message_budget);
	buf.push_bytes(suffix.as_bytes());

	PANIC_SLOT.locked.store(false, Ordering::Release);
}

/// Packs `(ptr, len)` into the `i64` returned by `leptoskit_panic_info`:
/// pointer in the high 32 bits, byte length in the low 32 bits.
#[must_use]
pub const fn pack_ptr_len(ptr: u32, len: u32) -> i64 {
	(((ptr as u64) << 32) | (len as u64)).cast_signed()
}

/// Unpacks an `i64` from `leptoskit_panic_info` into `(ptr, len)`.
#[cfg(test)]
#[must_use]
pub const fn unpack_ptr_len(packed: i64) -> (u32, u32) {
	let raw = packed.cast_unsigned();
	((raw >> 32) as u32, (raw & 0xffff_ffff) as u32)
}

#[cfg(target_arch = "wasm32")]
/// Optional ABI export returning the static panic buffer's pointer (high 32
/// bits) and byte length (low 32 bits), or `0` when no panic was recorded.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_panic_info() -> i64 {
	if PANIC_SLOT.locked.load(Ordering::Acquire) {
		return 0;
	}

	// SAFETY: `locked` is false and wasm32 is single-threaded; reading the
	// stable static pointer and length does not alias any mutable reference.
	let (ptr, len) = unsafe {
		let buf = &*PANIC_SLOT.data.get();
		(buf.bytes.as_ptr(), buf.len)
	};

	if len == 0 {
		0
	} else {
		pack_ptr_len(ptr as u32, len as u32)
	}
}

struct StackBuf<const N: usize> {
	bytes: [u8; N],
	len: usize,
}

impl<const N: usize> StackBuf<N> {
	const fn new() -> Self {
		Self {
			bytes: [0; N],
			len: 0,
		}
	}

	fn as_bytes(&self) -> &[u8] {
		&self.bytes[..self.len]
	}

	fn push_str(&mut self, text: &str) {
		let remaining = N.saturating_sub(self.len);
		let take = text.len().min(remaining);
		self.bytes[self.len..self.len + take].copy_from_slice(&text.as_bytes()[..take]);
		self.len += take;
	}

	fn push_u32(&mut self, mut value: u32) {
		let mut digits = [0_u8; 10];
		let mut pos = digits.len();
		loop {
			pos -= 1;
			digits[pos] = b'0' + (value % 10) as u8;
			value /= 10;
			if value == 0 {
				break;
			}
		}
		let slice = &digits[pos..];
		let remaining = N.saturating_sub(self.len);
		let take = slice.len().min(remaining);
		self.bytes[self.len..self.len + take].copy_from_slice(&slice[..take]);
		self.len += take;
	}

	fn push_json_escaped(&mut self, text: &str, max_bytes: usize) {
		let start = self.len;
		let limit = N.min(start.saturating_add(max_bytes));

		for ch in text.chars() {
			let mut encoded = [0_u8; 6];
			let escaped = escape_json_char(ch, &mut encoded);

			if self.len + escaped.len() > limit {
				break;
			}

			self.bytes[self.len..self.len + escaped.len()].copy_from_slice(escaped);
			self.len += escaped.len();
		}
	}
}

fn write_json_escaped_into(buf: &mut PanicBuffer, text: &str, max_bytes: usize) {
	let mut written = 0;

	for ch in text.chars() {
		let mut encoded = [0_u8; 6];
		let escaped = escape_json_char(ch, &mut encoded);

		if written + escaped.len() > max_bytes {
			break;
		}

		buf.push_bytes(escaped);
		written += escaped.len();
	}
}

fn escape_json_char(ch: char, scratch: &mut [u8; 6]) -> &[u8] {
	match ch {
		'"' => b"\\\"",
		'\\' => b"\\\\",
		'\n' => b"\\n",
		'\r' => b"\\r",
		'\t' => b"\\t",
		c if (c as u32) < 0x20 => {
			let code = c as u32;
			let hex = b"0123456789abcdef";
			scratch[0] = b'\\';
			scratch[1] = b'u';
			scratch[2] = b'0';
			scratch[3] = b'0';
			scratch[4] = hex[((code >> 4) & 0xf) as usize];
			scratch[5] = hex[(code & 0xf) as usize];
			&scratch[..6]
		}
		c => c.encode_utf8(&mut scratch[..4]).as_bytes(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The tests share the one static panic slot, and libtest runs them in
	/// parallel: each holds this from its write until it has read the slot
	/// back, or another test's write lands in between (or is skipped while
	/// the slot is taken) and the read sees the wrong JSON.
	static SLOT: std::sync::Mutex<()> = std::sync::Mutex::new(());

	fn hold_slot() -> std::sync::MutexGuard<'static, ()> {
		SLOT.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
	}

	fn read_current_string() -> String {
		// SAFETY: unit tests run against the local static slot after `write_panic_json` releases it,
		// and the caller holds `SLOT`, so no other test writes it meanwhile.
		let bytes = unsafe {
			let buf = &*PANIC_SLOT.data.get();
			buf.bytes[..buf.len].to_vec()
		};
		String::from_utf8(bytes).expect("valid utf-8")
	}

	#[test]
	fn formats_message_and_location_as_valid_json() {
		let _slot = hold_slot();
		write_panic_json(
			"boom \"quoted\"\nline2",
			Some(("src/app/screen.rs", 123, 45)),
		);
		let raw = read_current_string();
		let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
		assert_eq!(parsed["message"], "boom \"quoted\"\nline2");
		assert_eq!(parsed["file"], "src/app/screen.rs");
		assert_eq!(parsed["line"], 123);
		assert_eq!(parsed["column"], 45);
	}

	#[test]
	fn truncates_oversized_message_without_breaking_json() {
		let _slot = hold_slot();
		let huge = "é".repeat(PANIC_BUFFER_CAP);
		write_panic_json(&huge, Some(("src/main.rs", 7, 3)));
		let raw = read_current_string();
		assert!(raw.len() <= PANIC_BUFFER_CAP);
		let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
		assert_eq!(parsed["file"], "src/main.rs");
		assert_eq!(parsed["line"], 7);
		assert_eq!(parsed["column"], 3);
		assert!(
			parsed["message"]
				.as_str()
				.is_some_and(|message| !message.is_empty())
		);
	}

	#[test]
	fn pack_and_unpack_round_trip() {
		let packed = pack_ptr_len(0x0012_3456, 4096);
		assert_eq!(unpack_ptr_len(packed), (0x0012_3456, 4096));
	}
}
