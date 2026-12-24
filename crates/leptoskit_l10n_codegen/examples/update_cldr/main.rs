//! Rewrites what comes from Unicode's CLDR: `src/cldr/data.jsonl`, the number
//! and date formats the generator embeds, and the plural rules
//! `leptoskit_l10n` counts by, in its `src/plural` folder.
//!
//! Download the `cldr-core`, `cldr-numbers-full`, and `cldr-dates-full`
//! packages of one release from npm, unpack each into a directory of its
//! name, and pass the directory that holds the three:
//!
//! ```bash
//! mkdir -p /tmp/cldr && cd /tmp/cldr
//! for package in cldr-core cldr-numbers-full cldr-dates-full; do
//! 	mkdir -p "$package"
//! 	curl -sS "https://registry.npmjs.org/$package/-/$package-49.0.0.tgz" |
//! 		tar -xz -C "$package"
//! done
//! cd -
//! cargo run -p leptoskit_l10n_codegen --example update_cldr -- /tmp/cldr
//! cargo run -p leptoskit_fmt --features cli --bin leptoskit-fmt
//! ```
//!
//! The first line of the data holds what every locale shares; each line after
//! it is one locale with only what differs from its parent, so a new release
//! reads as a list of what changed.

mod plurals;

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

/// The locale every other one inherits from in the end.
const ROOT: &str = "und";

fn main() -> Result<()> {
	let mut arguments = std::env::args_os().skip(1).map(PathBuf::from);
	let release = arguments
		.next()
		.context("pass the directory that holds the three CLDR packages")?;
	let codegen = Path::new(env!("CARGO_MANIFEST_DIR"));
	let output = codegen.join("src/cldr/data.jsonl");
	let core = release.join("cldr-core/package");
	let numbers = release.join("cldr-numbers-full/package/main");
	let dates = release.join("cldr-dates-full/package/main");

	let mut tags = BTreeSet::new();

	for entry in std::fs::read_dir(&numbers).context("cldr-numbers-full is not unpacked there")? {
		tags.insert(entry?.file_name().to_string_lossy().into_owned());
	}

	let shared = shared(&core, &tags)?;
	let mut locales = BTreeMap::new();

	for tag in &tags {
		let mut locale = Map::new();
		read_numbers(
			&numbers.join(tag).join("numbers.json"),
			tag,
			&shared,
			&mut locale,
		)?;
		read_currencies(&numbers.join(tag).join("currencies.json"), tag, &mut locale)?;
		read_dates(&dates.join(tag).join("ca-gregorian.json"), tag, &mut locale)?;
		locales.insert(tag.clone(), locale);
	}

	let mut lines = format!("{}\n", Value::Object(shared.clone()));

	for (tag, locale) in &locales {
		let own = match parent(tag, &shared, &tags) {
			Some(parent) => differences(locale, &locales[&parent]),
			None => locale.clone(),
		};

		let _ = writeln!(lines, "{}", json!({ tag: own }));
	}

	std::fs::write(&output, &lines)?;
	println!(
		"wrote {} locales, {} KiB, to {}",
		locales.len(),
		lines.len() / 1024,
		output.display()
	);

	plurals::write(
		&core,
		text(&shared, "version")?,
		&codegen.join("../leptoskit_l10n/src/plural"),
	)
}

fn read_json(path: &Path) -> Result<Value> {
	let text = std::fs::read_to_string(path)
		.with_context(|| format!("could not read {}", path.display()))?;
	serde_json::from_str(&text).with_context(|| format!("{} is not JSON", path.display()))
}

fn object<'v>(value: &'v Value, pointer: &str) -> Result<&'v Map<String, Value>> {
	value
		.pointer(pointer)
		.and_then(Value::as_object)
		.with_context(|| format!("the release has no `{pointer}`"))
}

fn text<'v>(object: &'v Map<String, Value>, key: &str) -> Result<&'v str> {
	object
		.get(key)
		.and_then(Value::as_str)
		.with_context(|| format!("the release has no `{key}`"))
}

/// What no single locale owns: which locale inherits from which, how many
/// digits a currency has, which clock a region reads, and when each part of
/// the day starts.
fn shared(core: &Path, tags: &BTreeSet<String>) -> Result<Map<String, Value>> {
	let supplemental = core.join("supplemental");
	let read = |name: &str| read_json(&supplemental.join(name));

	let package = read_json(&core.join("package.json"))?;
	let version = package
		.get("version")
		.and_then(Value::as_str)
		.context("cldr-core has no version")?;

	let parents = read("parentLocales.json")?;
	let parents: Map<String, Value> = object(&parents, "/supplemental/parentLocales/parentLocale")?
		.iter()
		.filter(|(tag, _)| tags.contains(*tag))
		.map(|(tag, parent)| (tag.clone(), parent.clone()))
		.collect();

	let currency = read("currencyData.json")?;
	let mut digits = Map::new();

	for (code, fraction) in object(&currency, "/supplemental/currencyData/fractions")? {
		let count: u8 = fraction
			.get("_digits")
			.and_then(Value::as_str)
			.context("a currency has no digits")?
			.parse()?;

		if count != 2 {
			digits.insert(code.clone(), count.into());
		}
	}

	let systems = read("numberingSystems.json")?;
	let mut zeros = Map::new();

	for (system, spec) in object(&systems, "/supplemental/numberingSystems")? {
		if let Some(all) = spec.get("_digits").and_then(Value::as_str) {
			let zero = all
				.chars()
				.next()
				.context("a numbering system has no digits")?;
			zeros.insert(system.clone(), zero.to_string().into());
		}
	}

	let likely = read("likelySubtags.json")?;
	let likely = object(&likely, "/supplemental/likelySubtags")?;
	let (regions, scripts) = likely_subtags(likely, tags);

	let clocks = read("timeData.json")?;
	let mut twelve_hours = Vec::new();
	let mut exceptions = Map::new();
	let clocks = object(&clocks, "/supplemental/timeData")?;

	for (place, clock) in clocks {
		let preferred = text(
			clock.as_object().context("a clock is not an object")?,
			"_preferred",
		)?;

		if place.contains('-') {
			exceptions.insert(place.clone(), preferred.into());
		} else if preferred == "h" {
			twelve_hours.push(place.clone());
		}
	}

	twelve_hours.sort_unstable();

	Ok(Map::from_iter([
		("version".to_owned(), version.into()),
		("parents".to_owned(), parents.into()),
		("regions".to_owned(), regions.into()),
		("scripts".to_owned(), scripts.into()),
		("currencyDigits".to_owned(), digits.into()),
		("zeros".to_owned(), zeros.into()),
		("twelveHours".to_owned(), twelve_hours.join(" ").into()),
		("hours".to_owned(), exceptions.into()),
		(
			"dayPeriods".to_owned(),
			day_periods(&read("dayPeriods.json")?)?.into(),
		),
	]))
}

/// The region each language is mostly read in, and the script a region
/// writes a language in where that is not the language's usual one or where
/// CLDR names the locale with it.
fn likely_subtags(
	likely: &Map<String, Value>,
	tags: &BTreeSet<String>,
) -> (Map<String, Value>, Map<String, Value>) {
	let split = |value: &Value| {
		let parts: Vec<String> = value
			.as_str()
			.unwrap_or_default()
			.split('-')
			.map(str::to_owned)
			.collect();
		<[String; 3]>::try_from(parts).ok()
	};
	let mut regions = Map::new();
	let mut scripts = Map::new();

	for tag in tags {
		let language = tag.split('-').next().unwrap_or_default();

		if let Some([_, _, region]) = likely.get(tag).and_then(split)
			&& tag != ROOT
		{
			regions.insert(tag.clone(), region.into());
		}

		let Some([_, usual, _]) = likely.get(language).and_then(split) else {
			continue;
		};

		for (key, value) in likely {
			let Some((written, region)) = key.split_once('-') else {
				continue;
			};

			if written == language
				&& region.len() == 2
				&& let Some([_, script, _]) = split(value)
				&& script != usual
				&& tags.contains(&format!("{language}-{script}"))
			{
				scripts.insert(key.clone(), script.into());
			}
		}

		if let Some(region) = tag.strip_prefix(&format!("{language}-{usual}-")) {
			scripts.insert(format!("{language}-{region}"), usual.into());
		}
	}

	(regions, scripts)
}

/// For each language, the part of the day every hour belongs to, as names
/// separated by spaces: `night1 night1 ... morning1`.
fn day_periods(data: &Value) -> Result<Map<String, Value>> {
	let mut languages = Map::new();

	for (language, rules) in object(data, "/supplemental/dayPeriodRuleSet")? {
		let mut hours = vec![""; 24];

		for (period, rule) in rules
			.as_object()
			.context("a day period rule is not an object")?
		{
			let hour = |key: &str| -> Option<usize> {
				rule.get(key)?.as_str()?.split(':').next()?.parse().ok()
			};

			if let (Some(from), Some(before)) = (hour("_from"), hour("_before")) {
				let mut at = from % 24;

				while at != before % 24 {
					hours[at] = period;
					at = (at + 1) % 24;
				}
			}
		}
		languages.insert(language.clone(), hours.join(" ").into());
	}

	Ok(languages)
}

/// The locale `tag` inherits from: the one CLDR names, else the tag without
/// its last subtag.
fn parent(tag: &str, shared: &Map<String, Value>, tags: &BTreeSet<String>) -> Option<String> {
	if tag == ROOT {
		return None;
	}

	if let Some(named) = shared["parents"].get(tag).and_then(Value::as_str) {
		return Some(named.to_owned());
	}

	let mut shorter = tag;

	while let Some((rest, _)) = shorter.rsplit_once('-') {
		if tags.contains(rest) {
			return Some(rest.to_owned());
		}

		shorter = rest;
	}

	Some(ROOT.to_owned())
}

/// What `locale` says differently from `parent`, with `null` for what it
/// leaves out.
fn differences(locale: &Map<String, Value>, parent: &Map<String, Value>) -> Map<String, Value> {
	let mut own: Map<String, Value> = locale
		.iter()
		.filter(|(key, value)| parent.get(*key) != Some(value))
		.map(|(key, value)| (key.clone(), value.clone()))
		.collect();

	for key in parent.keys().filter(|key| !locale.contains_key(*key)) {
		own.insert(key.clone(), Value::Null);
	}

	own
}

fn read_numbers(
	path: &Path,
	tag: &str,
	shared: &Map<String, Value>,
	locale: &mut Map<String, Value>,
) -> Result<()> {
	let file = read_json(path)?;
	let numbers = object(&file, &format!("/main/{tag}/numbers"))?;
	let system = text(numbers, "defaultNumberingSystem")?;
	let section = |name: &str| {
		numbers
			.get(&format!("{name}-numberSystem-{system}"))
			.and_then(Value::as_object)
			.with_context(|| format!("{tag} has no {name} for {system}"))
	};
	let symbols = section("symbols")?;
	let decimals = section("decimalFormats")?;
	let currency = section("currencyFormats")?;
	let zero = shared["zeros"]
		.get(system)
		.with_context(|| format!("{tag} uses {system}, which has no digits"))?;

	let mut set = |key: &str, value: Value| locale.insert(key.to_owned(), value);
	set("zero", zero.clone());
	set("decimal", text(symbols, "decimal")?.into());
	set("group", text(symbols, "group")?.into());
	set("minus", text(symbols, "minusSign")?.into());
	set("percent", text(symbols, "percentSign")?.into());
	for (name, key) in [
		("currencyDecimal", "currencyDecimal"),
		("currencyGroup", "currencyGroup"),
	] {
		if let Some(symbol) = symbols.get(key) {
			set(name, symbol.clone());
		}
	}
	set(
		"minimumGrouping",
		text(numbers, "minimumGroupingDigits")?
			.parse::<u8>()?
			.into(),
	);
	set("decimalPattern", text(decimals, "standard")?.into());
	set(
		"percentPattern",
		text(section("percentFormats")?, "standard")?.into(),
	);
	set("currencyPattern", text(currency, "standard")?.into());

	for width in ["short", "long"] {
		let formats = decimals
			.get(width)
			.and_then(|width| width.get("decimalFormat"))
			.and_then(Value::as_object)
			.with_context(|| format!("{tag} has no {width} numbers"))?;
		set(&format!("compact-{width}"), compact(formats)?);
	}

	Ok(())
}

/// The patterns for 10^3 to 10^14, in order: one string when every plural
/// form reads the same, and an object by form otherwise.
fn compact(formats: &Map<String, Value>) -> Result<Value> {
	let mut patterns = Vec::new();

	for exponent in 3..15 {
		let magnitude = format!("1{}", "0".repeat(exponent));
		let forms: Map<String, Value> = formats
			.iter()
			.filter_map(|(key, pattern)| {
				let form = key.strip_prefix(&magnitude)?.strip_prefix("-count-")?;
				Some((form.to_owned(), pattern.clone()))
			})
			.collect();
		let other = forms
			.get("other")
			.with_context(|| format!("no `other` form for {magnitude}"))?
			.clone();
		let differ: Map<String, Value> = forms
			.into_iter()
			.filter(|(form, pattern)| form == "other" || *pattern != other)
			.collect();
		patterns.push(if differ.len() == 1 {
			other
		} else {
			differ.into()
		});
	}

	Ok(patterns.into())
}

fn read_currencies(path: &Path, tag: &str, locale: &mut Map<String, Value>) -> Result<()> {
	let file = read_json(path)?;

	for (code, currency) in object(&file, &format!("/main/{tag}/numbers/currencies"))? {
		let symbol = currency
			.get("symbol")
			.and_then(Value::as_str)
			.unwrap_or(code);
		let narrow = currency
			.get("symbol-alt-narrow")
			.and_then(Value::as_str)
			.unwrap_or(symbol);
		// Even one written as its own code, so the data lists every currency.
		locale.insert(format!("${code}"), symbol.into());

		if narrow != symbol {
			locale.insert(format!("${code}-narrow"), narrow.into());
		}
	}

	Ok(())
}

fn read_dates(path: &Path, tag: &str, locale: &mut Map<String, Value>) -> Result<()> {
	let file = read_json(path)?;
	let calendar = format!("/main/{tag}/dates/calendars/gregorian");

	let months: Vec<String> = (1..=12).map(|month| month.to_string()).collect();
	let days = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"].map(str::to_owned);
	let quarters: Vec<String> = (1..=4).map(|quarter| quarter.to_string()).collect();
	for (field, section, context, width, names) in [
		("MMM", "months", "format", "abbreviated", months.as_slice()),
		("MMMM", "months", "format", "wide", &months),
		("MMMMM", "months", "format", "narrow", &months),
		("LLL", "months", "stand-alone", "abbreviated", &months),
		("LLLL", "months", "stand-alone", "wide", &months),
		("LLLLL", "months", "stand-alone", "narrow", &months),
		("EEE", "days", "format", "abbreviated", &days),
		("EEEE", "days", "format", "wide", &days),
		("EEEEE", "days", "format", "narrow", &days),
		("EEEEEE", "days", "format", "short", &days),
		("ccc", "days", "stand-alone", "abbreviated", &days),
		("cccc", "days", "stand-alone", "wide", &days),
		("ccccc", "days", "stand-alone", "narrow", &days),
		("cccccc", "days", "stand-alone", "short", &days),
		("QQQ", "quarters", "format", "abbreviated", &quarters),
		("QQQQ", "quarters", "format", "wide", &quarters),
		("qqq", "quarters", "stand-alone", "abbreviated", &quarters),
		("qqqq", "quarters", "stand-alone", "wide", &quarters),
	] {
		let table = object(&file, &format!("{calendar}/{section}/{context}/{width}"))?;
		let names = names
			.iter()
			.map(|name| text(table, name).map(Value::from))
			.collect::<Result<Vec<_>>>()?;
		locale.insert(field.to_owned(), names.into());
	}

	let periods = object(&file, &format!("{calendar}/dayPeriods/format/abbreviated"))?;
	locale.insert(
		"a".to_owned(),
		json!([text(periods, "am")?, text(periods, "pm")?]),
	);

	// Thai names the era in its long dates. Every year a message shows is in
	// the common one.
	let eras = object(&file, &format!("{calendar}/eras/eraAbbr"))?;
	locale.insert("G".to_owned(), text(eras, "1")?.into());

	let dates = object(&file, &format!("{calendar}/dateFormats"))?;

	for width in ["full", "long", "medium", "short"] {
		locale.insert(format!("date-{width}"), pattern(&dates[width])?.into());
	}

	let times = object(&file, &format!("{calendar}/timeFormats"))?;

	for width in ["medium", "short"] {
		locale.insert(format!("time-{width}"), pattern(&times[width])?.into());
	}

	let both = object(
		&file,
		&format!("{calendar}/dateTimeFormats-atTime/standard"),
	)?;

	for width in ["full", "long", "medium", "short"] {
		locale.insert(format!("both-{width}"), text(both, width)?.into());
	}

	let mut uses_day_parts = times
		.values()
		.any(|time| pattern(time).is_ok_and(|time| letters(time).any(|letter| letter == 'B')));
	for (skeleton, written) in object(
		&file,
		&format!("{calendar}/dateTimeFormats/availableFormats"),
	)? {
		// Weeks, time zones, and ordinal days, and the variants of a
		// pattern for old fonts, are not something a message can ask for.
		if skeleton.contains('-')
			|| skeleton.contains("ddd")
			|| skeleton.contains(['G', 'B', 'W', 'w', 'v'])
		{
			continue;
		}
		let written = pattern(written)?;
		uses_day_parts |= letters(written).any(|letter| letter == 'B');
		locale.insert(format!("~{skeleton}"), written.into());
	}

	if uses_day_parts {
		let names: Map<String, Value> = periods
			.iter()
			.filter(|(name, _)| !name.contains("-alt-") && *name != "am" && *name != "pm")
			.map(|(name, period)| (name.clone(), period.clone()))
			.collect();
		locale.insert("B".to_owned(), names.into());
	}

	Ok(())
}

/// A date pattern, which one locale writes with a numbering of its own.
fn pattern(value: &Value) -> Result<&str> {
	match value {
		Value::String(pattern) => Ok(pattern),
		Value::Object(spec) => text(spec, "_value"),
		_ => bail!("a date pattern is not text"),
	}
}

/// The field letters of a date pattern, outside quotes.
fn letters(pattern: &str) -> impl Iterator<Item = char> {
	let mut quoted = false;
	pattern.chars().filter(move |letter| {
		quoted ^= *letter == '\'';
		!quoted && letter.is_ascii_alphabetic()
	})
}
