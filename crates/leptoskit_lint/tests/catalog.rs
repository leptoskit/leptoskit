//! The built-in component list stays in step with the crates that declare
//! the `view!` tags.

use std::collections::BTreeSet;
use std::path::Path;

/// The sources that declare built-in tags with `tag!(Name => …)`.
const TAG_SOURCES: &[&str] = &[
	"leptoskit_native/src/components.rs",
	"leptoskit_native/src/components/controls.rs",
	"leptoskit_native/src/components/helpers.rs",
];

fn read(source: &str) -> String {
	let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
		.parent()
		.expect("crates directory");
	std::fs::read_to_string(crates.join(source)).expect("read component source")
}

/// The name that follows `prefix` on a line, up to the first character that
/// cannot be part of an identifier.
fn name_after<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
	let rest = &line[line.find(prefix)? + prefix.len()..];
	let end = rest
		.find(|character: char| !character.is_alphanumeric())
		.unwrap_or(rest.len());
	Some(&rest[..end])
}

#[test]
fn built_in_components_match_their_tags() {
	let mut declared = BTreeSet::new();

	for source in TAG_SOURCES {
		for line in read(source).lines() {
			if let Some(name) = name_after(line, "tag!(") {
				declared.insert(name.to_owned());
			}
		}
	}

	let listed: BTreeSet<String> = leptoskit_lint::BUILT_IN_COMPONENTS
		.iter()
		.map(|&name| name.to_owned())
		.collect();
	assert_eq!(listed, declared);
}

#[test]
fn opt_in_rules_default_to_allow_and_profiles_elevate_auditability() {
	use leptoskit_config::AuditabilityProfile;
	use leptoskit_lint::LintConfig;
	use leptoskit_lint::LintLevel;
	use leptoskit_lint::Rule;

	let default_rules = LintConfig::default().effective_rules();

	for rule in Rule::ALL {
		let expected = if rule == Rule::ColorLiteral || rule.is_auditability() {
			LintLevel::Allow
		} else {
			LintLevel::Warn
		};

		assert_eq!(rule.level(&default_rules), expected, "{rule}");
	}

	let standard = LintConfig {
		auditability: Some(AuditabilityProfile::Standard),
		..LintConfig::default()
	}
	.effective_rules();
	let strict = LintConfig {
		auditability: Some(AuditabilityProfile::Strict),
		..LintConfig::default()
	}
	.effective_rules();

	for rule in Rule::AUDITABILITY {
		assert_eq!(rule.level(&standard), LintLevel::Warn, "{rule} standard");
		assert_eq!(rule.level(&strict), LintLevel::Deny, "{rule} strict");
	}
}

#[test]
fn every_rule_is_described_in_the_linting_guide() {
	let guide = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/src/guide/23-linting.md");
	let guide = std::fs::read_to_string(guide).expect("read the linting guide");

	for rule in leptoskit_lint::Rule::ALL {
		// A rule has a section of its own, or a row in the table of tree rules.
		let heading = format!("### `{}`", rule.name());
		let row = format!("| `{}` ", rule.name());
		assert!(
			guide
				.lines()
				.any(|line| line == heading || line.starts_with(&row)),
			"the linting guide does not describe `{}`",
			rule.name()
		);
	}
}
