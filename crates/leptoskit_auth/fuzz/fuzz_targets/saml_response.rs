//! A response, checked as the answer to one of the corpus's accepted
//! responses' sign-ins, picked by the input's first byte. It must never
//! panic, and when it's accepted it must say exactly what that response
//! says: its keys signed nothing else.

#![no_main]

use std::path::Path;
use std::sync::LazyLock;

use leptoskit_auth::saml_fuzzing::Said;
use leptoskit_auth::saml_fuzzing::Settings;
use libfuzzer_sys::fuzz_target;

/// The accepted responses' settings, and what each says.
static CASES: LazyLock<Vec<(Settings, Said)>> = LazyLock::new(|| {
	let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/data/saml/corpus");
	let read = |path: &str| {
		std::fs::read_to_string(corpus.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
	};
	let manifest: serde_json::Value =
		serde_json::from_str(&read("cases.json")).expect("cases.json");
	let text = |case: &serde_json::Value, key: &str| case[key].as_str().expect(key).to_owned();

	manifest["cases"]
		.as_array()
		.expect("cases")
		.iter()
		.filter(|case| case.get("accepted").is_some())
		.map(|case| {
			let settings = Settings::new(
				&read(&text(case, "keys")),
				&text(case, "issuer"),
				&text(case, "audience"),
				&text(case, "recipient"),
				&text(case, "request"),
				&text(case, "now"),
			);
			let original = read(&format!("responses/{}.xml", text(case, "name")));
			let said = settings.check(&original).expect("an accepted response");
			(settings, said)
		})
		.collect()
});

fuzz_target!(|data: &[u8]| {
	let Some((&pick, rest)) = data.split_first() else {
		return;
	};
	let (settings, said) = &CASES[usize::from(pick) % CASES.len()];
	let Ok(xml) = std::str::from_utf8(rest) else {
		return;
	};

	if let Ok(accepted) = settings.check(xml) {
		assert_eq!(&accepted, said, "accepted, saying something else");
	}
});
