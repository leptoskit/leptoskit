//! CLDR's plural rules as the Rust module `leptoskit_l10n` counts with, and
//! CLDR's own samples for them as the text its tests read.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use serde_json::Map;
use serde_json::Value;

use crate::object;
use crate::read_json;
use crate::text;

/// The categories in the order CLDR asks them. `other` is what is left.
const CATEGORIES: [(&str, &str); 5] = [
	("zero", "Zero"),
	("one", "One"),
	("two", "Two"),
	("few", "Few"),
	("many", "Many"),
];

/// One condition and the category it returns when it holds.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Branch {
	condition: String,
	category: &'static str,
}

/// The conditions of one shared rule set, in the order they are checked.
type Branches = Vec<Branch>;

/// Writes the rules and their samples into `folder`.
pub fn write(core: &Path, version: &str, folder: &Path) -> Result<()> {
	let mut module = format!(
		"//! The plural rules of CLDR {version}, one function for each shared\n\
		 //! rule and a table from the languages that use it.\n\
		 //!\n\
		 //! `cargo run -p leptoskit_l10n_codegen --example update_cldr` writes this.\n\
		 #![allow(\n\
		 clippy::manual_range_patterns,\n\
		 clippy::nonminimal_bool,\n\
		 clippy::unreadable_literal,\n\
		 reason = \"the conditions are written the way CLDR writes them\"\n\
		 )]\n\
		 \n\
		 use super::Operands;\n\
		 use super::PluralCategory;\n\
		 use super::PluralCategory::Few;\n\
		 use super::PluralCategory::Many;\n\
		 use super::PluralCategory::One;\n\
		 use super::PluralCategory::Other;\n\
		 use super::PluralCategory::Two;\n\
		 use super::PluralCategory::Zero;\n\
		 use super::Rule;\n"
	);
	let mut samples = String::new();

	for (kind, file, documentation) in [
		("cardinal", "plurals.json", "The rule a language counts by."),
		(
			"ordinal",
			"ordinals.json",
			"The rule a language names places by.",
		),
	] {
		let file = read_json(&core.join("supplemental").join(file))?;
		let languages = object(&file, &format!("/supplemental/plurals-type-{kind}"))?;
		let mut shared: BTreeMap<Branches, Vec<&str>> = BTreeMap::new();

		for (tag, rules) in languages {
			let rules = rules.as_object().context("a rule set is not an object")?;
			let branches = rule(rules)?;
			let language = tag.split('-').next().unwrap_or(tag);
			// A script or region with the rule of its language needs no arm,
			// and the root's is what an unknown language gets anyway.
			let repeats = language != tag
				&& languages
					.get(language)
					.is_some_and(|language| language == &Value::from(rules.clone()));
			if repeats || tag == "und" {
				continue;
			}
			shared.entry(branches).or_default().push(tag);
			write_samples(&mut samples, kind, tag, rules)?;
		}

		let mut arms: Vec<_> = shared.into_iter().collect();
		arms.sort_by_key(|(_, tags)| tags[0]);

		let _ = write!(
			module,
			"\n/// {documentation}\npub(super) fn {kind}(tag: &str) -> Option<Rule> {{\n\tSome(match tag {{\n"
		);
		for (_, tags) in &arms {
			let _ = writeln!(
				module,
				"\t\t\"{}\" => {},",
				tags.join("\" | \""),
				function(kind, tags[0])
			);
		}
		module.push_str("\t\t_ => return None,\n\t})\n}\n");

		for (branches, tags) in &arms {
			let name = function(kind, tags[0]);
			let parameter = if branches.is_empty() { "_" } else { "number" };
			let _ = write!(
				module,
				"\nfn {name}({parameter}: &Operands) -> PluralCategory {{\n"
			);
			for (index, branch) in branches.iter().enumerate() {
				if index > 0 {
					module.push('\n');
				}
				let _ = write!(
					module,
					"\tif {} {{\n\t\treturn {};\n\t}}\n",
					branch.condition, branch.category
				);
			}
			if !branches.is_empty() {
				module.push('\n');
			}
			module.push_str("\tOther\n}\n");
		}
	}

	std::fs::create_dir_all(folder)?;
	std::fs::write(folder.join("cldr.rs"), module)?;
	std::fs::write(folder.join("samples.txt"), samples)?;
	Ok(())
}

/// The function that holds one set of rules, named for the first language
/// that uses it.
fn function(kind: &str, tag: &str) -> String {
	let language = tag
		.chars()
		.map(|character| {
			if character.is_ascii_alphanumeric() {
				character.to_ascii_lowercase()
			} else {
				'_'
			}
		})
		.collect::<String>();
	format!("{kind}_{language}")
}

/// The numbers CLDR lists for every category of one language: `cardinal pl
/// few 2~4, 22~24`.
fn write_samples(
	samples: &mut String,
	kind: &str,
	tag: &str,
	rules: &Map<String, Value>,
) -> Result<()> {
	for name in rules.keys() {
		let category = name.rsplit('-').next().unwrap_or(name);
		let mut listed = text(rules, name)?.split('@').skip(1).peekable();
		if listed.peek().is_none() {
			bail!("`{tag}` has no samples for `{category}`");
		}
		for list in listed {
			let (_, numbers) = list.split_once(' ').context("a sample list is empty")?;
			// `1c6` is a million written short, which rules see as the
			// number it stands for here.
			let numbers: Vec<_> = numbers
				.split(',')
				.map(str::trim)
				.filter(|number| !number.is_empty() && !number.contains(['c', '…']))
				.collect();
			let _ = writeln!(samples, "{kind} {tag} {category} {}", numbers.join(" "));
		}
	}
	Ok(())
}

/// One language's rules as the conditions they check, in order.
fn rule(rules: &Map<String, Value>) -> Result<Branches> {
	let mut branches = Vec::new();
	for (keyword, variant) in CATEGORIES {
		let Some(rule) = rules.get(&format!("pluralRule-count-{keyword}")) else {
			continue;
		};
		let rule = rule.as_str().context("a rule is not text")?;
		let condition = rule.split('@').next().unwrap_or(rule).trim();
		branches.push(Branch {
			condition: any(condition)?,
			category: variant,
		});
	}

	Ok(branches)
}

/// `a and b or c` in Rust. Alternatives that can never hold are left out.
fn any(condition: &str) -> Result<String> {
	let mut alternatives = Vec::new();
	for alternative in condition.split(" or ") {
		let mut relations = Vec::new();
		let mut possible = true;
		for relation in alternative.split(" and ") {
			match self::relation(relation.trim())? {
				Relation::Always => {}
				Relation::Never => possible = false,
				Relation::Asks(relation) => relations.push(relation),
			}
		}
		if possible {
			alternatives.push(relations.join(" && "));
		}
	}
	Ok(alternatives.join(" || "))
}

enum Relation {
	Always,
	Never,
	Asks(String),
}

/// One relation, such as `n % 100 = 3..10,13..19`.
fn relation(relation: &str) -> Result<Relation> {
	let equal = !relation.contains(" != ");
	let (left, right) = relation
		.split_once(if equal { " = " } else { " != " })
		.with_context(|| format!("`{relation}` compares nothing"))?;
	let (operand, modulus) = match left.split_once(" % ") {
		Some((operand, modulus)) => (operand, Some(modulus)),
		None => (left, None),
	};

	// Messages show numbers in full, so the exponent of a short one is zero.
	if matches!(operand, "e" | "c") {
		let zero = right
			.split(',')
			.any(|range| range.split("..").next() == Some("0"));
		return Ok(if zero == equal {
			Relation::Always
		} else {
			Relation::Never
		});
	}

	if !matches!(operand, "n" | "i" | "v" | "f" | "t") {
		bail!("`{relation}` asks for `{operand}`, which no rule did before");
	}

	if let Some(modulus) = modulus
		&& right == "0"
	{
		let asks = match operand {
			"n" => format!("number.n.is_some_and(|n| n.is_multiple_of({modulus}))"),
			_ => format!("number.{operand}.is_multiple_of({modulus})"),
		};
		let asks = if equal { asks } else { format!("!{asks}") };
		return Ok(Relation::Asks(asks));
	}

	let asked = match (operand, modulus) {
		("n", None) => "number.n".to_owned(),
		("n", Some(modulus)) => format!("number.n.map(|n| n % {modulus})"),
		(_, None) => format!("number.{operand}"),
		(_, Some(modulus)) => format!("number.{operand} % {modulus}"),
	};
	let wrap = |pattern: String| {
		if operand == "n" {
			format!("Some({pattern})")
		} else {
			pattern
		}
	};

	Ok(Relation::Asks(if right.contains([',', '.']) {
		let pattern = right.replace(',', " | ").replace("..", "..=");
		let not = if equal { "" } else { "!" };
		format!("{not}matches!({asked}, {})", wrap(pattern))
	} else {
		let compares = if equal { "==" } else { "!=" };
		format!("{asked} {compares} {}", wrap(right.to_owned()))
	}))
}
