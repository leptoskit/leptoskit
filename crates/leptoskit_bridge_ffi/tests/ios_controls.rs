//! `ios-controls` runs the Swift of a generated iOS app in a simulator, against
//! a bridge written in C. It links only when that has every function the Swift
//! calls, and a simulator is not needed to find one that is missing.

use std::collections::BTreeSet;
use std::path::Path;

/// The names of the bridge's functions in `source`.
fn bridge_functions(source: &str) -> BTreeSet<&str> {
	source
		.split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
		.filter(|word| word.starts_with("lk_"))
		.collect()
}

#[test]
fn the_ios_controls_stand_in_for_every_function_the_hosts_call() {
	let crate_directory = Path::new(env!("CARGO_MANIFEST_DIR"));
	let read = |folder: &str, kind: &str| {
		std::fs::read_dir(crate_directory.join(folder))
			.unwrap()
			.map(|entry| entry.unwrap().path())
			.filter(|path| path.extension().is_some_and(|extension| extension == kind))
			.map(|path| std::fs::read_to_string(path).unwrap())
			.collect::<String>()
	};
	let header =
		std::fs::read_to_string(crate_directory.join("include/leptoskit_bridge.h")).unwrap();
	let fixtures = read("ios-controls", "c");
	let hosts = read("mobile", "swift") + &read("apple", "swift");
	let is_function = |name: &&str| header.contains(&format!("{name}("));
	let stands_in = |name: &&str| fixtures.contains(&format!("{name}("));
	let missing = bridge_functions(&hosts)
		.into_iter()
		.filter(is_function)
		.filter(|name| !stands_in(name))
		.collect::<Vec<_>>();

	assert_eq!(missing, Vec::<&str>::new());
}
