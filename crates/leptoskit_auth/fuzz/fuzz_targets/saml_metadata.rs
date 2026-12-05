//! An identity provider's metadata, read as whoever sets up a connection
//! pastes it: whatever it holds, reading it must not panic.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
	if let Ok(xml) = std::str::from_utf8(data) {
		let _ = leptoskit_auth::saml_fuzzing::read_metadata(xml);
	}
});
