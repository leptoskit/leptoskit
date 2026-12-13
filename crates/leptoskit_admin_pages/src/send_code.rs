//! **Copy as Rust**: a send, written as the `call_as_app` call that makes
//! it.
//!
//! The composer's Workings and its review show the draft as the code an
//! app's server would write to send the same thing. Every field is written
//! out, `options` included, so the code says everything the send holds and
//! stops compiling when the service's types gain a field. Strings are
//! written as Rust literals: escaped, or raw when they hold quotes or
//! backslashes, as JSON data usually does.

use std::fmt::Write as _;

use leptoskit_notifications::AndroidOptions;
use leptoskit_notifications::AppleOptions;
use leptoskit_notifications::BadgeSetting;
use leptoskit_notifications::InterruptionLevel;
use leptoskit_notifications::LocalTime;
use leptoskit_notifications::MessageKind;
use leptoskit_notifications::MessageOptions;
use leptoskit_notifications::NotificationSound;
use leptoskit_notifications::SendPriority;
use leptoskit_notifications::SendSpec;
use leptoskit_notifications::SendTarget;
use leptoskit_notifications::TextDirection;
use leptoskit_notifications::Variant;
use leptoskit_notifications::WebOptions;

/// The crate every path names.
const CRATE: &str = "leptoskit_notifications";

/// One level of indentation, as `rustfmt` writes Rust in the guide.
const INDENT: &str = "    ";

/// The call that sends `spec` to `target` under `key`, as Rust:
/// `call_as_app(leptoskit_notifications::Send { … })` and its `.await?`.
#[must_use]
pub fn send(key: &str, spec: &SendSpec, target: &SendTarget, validate_only: bool) -> String {
	let mut rust = Rust::default();
	rust.open(format!("call_as_app({CRATE}::Send {{"));
	rust.field("idempotency_key", owned(key));
	rust.nested("spec: ", spec_lines(spec), ",");
	rust.nested("target: ", target_lines(target), ",");
	rust.field("validate_only", validate_only.to_string());
	rust.close("})");
	rust.line(".await?");

	rust.lines.join("\n")
}

/// `spec` as a Rust expression, one line per entry, every field written.
#[must_use]
pub fn spec_lines(spec: &SendSpec) -> Vec<String> {
	// Named one by one, so a field the service adds stops this compiling
	// until it is written too.
	let SendSpec {
		category,
		title,
		body,
		data,
		visible_at,
		expires_at,
		options,
		variants,
		local_time,
		label,
	} = spec;
	let mut rust = Rust::default();
	rust.open(format!("{CRATE}::SendSpec {{"));
	rust.field("category", owned(category));
	rust.field("title", owned(title));
	rust.field("body", owned(body));
	rust.field("data", maybe(data.as_deref(), owned));
	rust.field("visible_at", maybe(visible_at.as_ref(), timestamp));

	rust.field("expires_at", maybe(expires_at.as_ref(), timestamp));
	rust.nested("options: ", options_lines(options), ",");
	rust.nested("variants: ", variants_lines(variants), ",");

	match local_time {
		None => rust.field("local_time", "None"),
		Some(local) => rust.nested("local_time: Some(", local_lines(local), "),"),
	}

	rust.field("label", maybe(label.as_deref(), owned));
	rust.close("}");
	rust.lines
}

/// `target` as a Rust expression, one line per entry.
#[must_use]
pub fn target_lines(target: &SendTarget) -> Vec<String> {
	let kind = format!("{CRATE}::SendTarget");

	match target {
		SendTarget::Recipients(people) if people.is_empty() => {
			vec![format!("{kind}::Recipients(vec![])")]
		}

		SendTarget::Recipients(people) => {
			let mut rust = Rust::default();
			rust.open(format!("{kind}::Recipients(vec!["));

			for person in people {
				rust.line(format!(
					"{}.parse().expect(\"a person's id\"),",
					string(&person.to_string())
				));
			}

			rust.close("])");
			rust.lines
		}
		SendTarget::Topic(topic) => vec![format!("{kind}::Topic({})", owned(topic))],
		SendTarget::Condition(text) => vec![format!("{kind}::Condition({})", owned(text))],
		SendTarget::Everyone => vec![format!("{kind}::Everyone")],
		SendTarget::EveryoneExcept(text) => {
			vec![format!("{kind}::EveryoneExcept({})", owned(text))]
		}
	}
}

/// `options` as a Rust expression, every field written.
fn options_lines(options: &MessageOptions) -> Vec<String> {
	let MessageOptions {
		kind,
		priority,
		image,
		sound,
		badge,
		link,
		collapse_key,
		push_ttl,
		android,
		apple,
		web,
	} = options;
	let mut rust = Rust::default();
	rust.open(format!("{CRATE}::MessageOptions {{"));
	rust.field(
		"kind",
		format!(
			"{CRATE}::MessageKind::{}",
			match kind {
				MessageKind::Notification => "Notification",
				MessageKind::Data => "Data",
			}
		),
	);
	rust.field(
		"priority",
		maybe(priority.as_ref(), |priority| priority_of(*priority)),
	);
	rust.field("image", maybe(image.as_deref(), owned));
	rust.field("sound", maybe(sound.as_ref(), sound_of));
	rust.field("badge", maybe(badge.as_ref(), |badge| badge_of(*badge)));

	rust.field("link", maybe(link.as_deref(), owned));
	rust.field("collapse_key", maybe(collapse_key.as_deref(), owned));
	rust.field("push_ttl", maybe(push_ttl.as_ref(), |ttl| number_of(*ttl)));

	match android {
		None => rust.field("android", "None"),
		Some(android) => rust.nested("android: Some(", android_lines(android), "),"),
	}

	match apple {
		None => rust.field("apple", "None"),
		Some(apple) => rust.nested("apple: Some(", apple_lines(apple), "),"),
	}

	match web {
		None => rust.field("web", "None"),
		Some(web) => rust.nested("web: Some(", web_lines(web), "),"),
	}

	rust.close("}");
	rust.lines
}

fn priority_of(priority: SendPriority) -> String {
	format!(
		"{CRATE}::SendPriority::{}",
		match priority {
			SendPriority::High => "High",
			SendPriority::Normal => "Normal",
		}
	)
}

fn sound_of(sound: &NotificationSound) -> String {
	match sound {
		NotificationSound::Default => format!("{CRATE}::NotificationSound::Default"),
		NotificationSound::Silent => format!("{CRATE}::NotificationSound::Silent"),
		NotificationSound::Named(name) => {
			format!("{CRATE}::NotificationSound::Named({})", owned(name))
		}
	}
}

fn badge_of(badge: BadgeSetting) -> String {
	match badge {
		BadgeSetting::Set(number) => format!("{CRATE}::BadgeSetting::Set({})", number_of(number)),
		BadgeSetting::Unread => format!("{CRATE}::BadgeSetting::Unread"),
	}
}

fn android_lines(android: &AndroidOptions) -> Vec<String> {
	let AndroidOptions {
		channel_id,
		raw_channel_id,
		color,
		icon,
		tag,
		sticky,
	} = android;
	let mut rust = Rust::default();
	rust.open(format!("{CRATE}::AndroidOptions {{"));
	rust.field("channel_id", maybe(channel_id.as_deref(), owned));
	rust.field("raw_channel_id", maybe(raw_channel_id.as_deref(), owned));
	rust.field("color", maybe(color.as_deref(), owned));
	rust.field("icon", maybe(icon.as_deref(), owned));
	rust.field("tag", maybe(tag.as_deref(), owned));

	rust.field("sticky", maybe(sticky.as_ref(), bool::to_string));
	rust.close("}");
	rust.lines
}

fn apple_lines(apple: &AppleOptions) -> Vec<String> {
	let AppleOptions {
		subtitle,
		thread_id,
		category,
		interruption_level,
		relevance_score,
	} = apple;
	let mut rust = Rust::default();
	rust.open(format!("{CRATE}::AppleOptions {{"));
	rust.field("subtitle", maybe(subtitle.as_deref(), owned));
	rust.field("thread_id", maybe(thread_id.as_deref(), owned));
	rust.field("category", maybe(category.as_deref(), owned));
	rust.field(
		"interruption_level",
		maybe(interruption_level.as_ref(), |level| {
			format!(
				"{CRATE}::InterruptionLevel::{}",
				match level {
					InterruptionLevel::Passive => "Passive",
					InterruptionLevel::Active => "Active",
					InterruptionLevel::TimeSensitive => "TimeSensitive",
					InterruptionLevel::Critical => "Critical",
				}
			)
		}),
	);
	rust.field(
		"relevance_score",
		maybe(relevance_score.as_ref(), |score| float(*score)),
	);

	rust.close("}");
	rust.lines
}

fn web_lines(web: &WebOptions) -> Vec<String> {
	let WebOptions {
		icon,
		badge_icon,
		actions,
		require_interaction,
		dir,
		lang,
	} = web;
	let mut rust = Rust::default();
	rust.open(format!("{CRATE}::WebOptions {{"));
	rust.field("icon", maybe(icon.as_deref(), owned));
	rust.field("badge_icon", maybe(badge_icon.as_deref(), owned));

	if actions.is_empty() {
		rust.field("actions", "vec![]");
	} else {
		rust.open("actions: vec![");

		for action in actions {
			rust.open(format!("{CRATE}::WebPushAction {{"));
			rust.field("action", owned(&action.action));
			rust.field("title", owned(&action.title));
			rust.close("},");
		}

		rust.close("],");
	}

	rust.field(
		"require_interaction",
		maybe(require_interaction.as_ref(), bool::to_string),
	);
	rust.field(
		"dir",
		maybe(dir.as_ref(), |dir| {
			format!(
				"{CRATE}::TextDirection::{}",
				match dir {
					TextDirection::Auto => "Auto",
					TextDirection::Ltr => "Ltr",
					TextDirection::Rtl => "Rtl",
				}
			)
		}),
	);
	rust.field("lang", maybe(lang.as_deref(), owned));
	rust.close("}");
	rust.lines
}

fn variants_lines(variants: &std::collections::BTreeMap<String, Variant>) -> Vec<String> {
	if variants.is_empty() {
		return vec!["std::collections::BTreeMap::new()".to_owned()];
	}

	let mut rust = Rust::default();
	rust.open("std::collections::BTreeMap::from([");

	for (language, variant) in variants {
		let Variant {
			title,
			body,
			subtitle,
			actions,
		} = variant;
		rust.open("(");
		rust.line(format!("{},", owned(language)));
		rust.open(format!("{CRATE}::Variant {{"));
		rust.field("title", maybe(title.as_deref(), owned));
		rust.field("body", maybe(body.as_deref(), owned));
		rust.field("subtitle", maybe(subtitle.as_deref(), owned));

		if actions.is_empty() {
			rust.field("actions", "std::collections::BTreeMap::new()");
		} else {
			rust.open("actions: std::collections::BTreeMap::from([");

			for (action, title) in actions {
				rust.line(format!("({}, {}),", owned(action), owned(title)));
			}

			rust.close("]),");
		}

		rust.close("},");
		rust.close("),");
	}

	rust.close("])");
	rust.lines
}

fn local_lines(local: &LocalTime) -> Vec<String> {
	let LocalTime {
		at,
		default_time_zone,
	} = local;
	let mut rust = Rust::default();
	rust.open(format!("{CRATE}::LocalTime {{"));
	rust.field("at", owned(at));
	rust.field(
		"default_time_zone",
		maybe(default_time_zone.as_deref(), owned),
	);
	rust.close("}");
	rust.lines
}

/// `Some(…)` of `value` written by `write`, or `None`.
fn maybe<T: ?Sized>(value: Option<&T>, write: impl FnOnce(&T) -> String) -> String {
	value.map_or_else(
		|| "None".to_owned(),
		|value| format!("Some({})", write(value)),
	)
}

/// An owned `String` holding `text`: `"news".into()`, or `String::new()`.
fn owned(text: &str) -> String {
	if text.is_empty() {
		"String::new()".to_owned()
	} else {
		format!("{}.into()", string(text))
	}
}

/// An instant, as its RFC 3339 text parsed, to the nanosecond it holds.
fn timestamp(at: &chrono::DateTime<chrono::Utc>) -> String {
	format!(
		"{}.parse().expect(\"an RFC 3339 time\")",
		string(&at.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true))
	)
}

/// A whole number, its thousands set apart past four digits: `86_400`.
fn number_of(number: u32) -> String {
	let digits = number.to_string();

	if digits.len() < 5 {
		return digits;
	}

	let mut grouped = String::new();

	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index).is_multiple_of(3) {
			grouped.push('_');
		}

		grouped.push(digit);
	}

	grouped
}

/// A float as Rust reads it back.
fn float(value: f64) -> String {
	if value.is_nan() {
		"f64::NAN".to_owned()
	} else if value.is_infinite() && value > 0.0 {
		"f64::INFINITY".to_owned()
	} else if value.is_infinite() {
		"f64::NEG_INFINITY".to_owned()
	} else {
		format!("{value:?}")
	}
}

/// Whether rustc refuses `character` written as itself in a literal: a
/// control character, or one that changes which way text runs.
fn escaped(character: char) -> bool {
	character.is_control() || matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// `text` as a Rust string literal. Text with quotes or backslashes and
/// nothing to escape is written raw, with as few `#` as it needs;
/// anything else is escaped.
#[must_use]
pub fn string(text: &str) -> String {
	let awkward = text.contains(['"', '\\']);

	if awkward && !text.chars().any(escaped) {
		// One more `#` than the longest run after a quote.
		let hashes = text
			.match_indices('"')
			.map(|(index, _)| {
				text[index + 1..]
					.chars()
					.take_while(|character| *character == '#')
					.count()
			})
			.max()
			.map_or(0, |run| run + 1);
		let fence = "#".repeat(hashes);

		return format!("r{fence}\"{text}\"{fence}");
	}

	let mut literal = String::with_capacity(text.len() + 2);
	literal.push('"');

	for character in text.chars() {
		match character {
			'"' => literal.push_str("\\\""),
			'\\' => literal.push_str("\\\\"),
			'\n' => literal.push_str("\\n"),
			'\r' => literal.push_str("\\r"),
			'\t' => literal.push_str("\\t"),
			'\0' => literal.push_str("\\0"),

			character if escaped(character) => {
				let _ = write!(literal, "\\u{{{:x}}}", u32::from(character));
			}

			character => literal.push(character),
		}
	}

	literal.push('"');
	literal
}

/// Rust being written, a line at a time, indented as it nests.
#[derive(Default)]
struct Rust {
	lines: Vec<String>,
	depth: usize,
}

impl Rust {
	fn line(&mut self, text: impl AsRef<str>) {
		self.lines
			.push(format!("{}{}", INDENT.repeat(self.depth), text.as_ref()));
	}

	/// A line that opens a block: what follows is one level in.
	fn open(&mut self, text: impl AsRef<str>) {
		self.line(text);
		self.depth += 1;
	}

	/// A line that closes a block.
	fn close(&mut self, text: impl AsRef<str>) {
		self.depth = self.depth.saturating_sub(1);
		self.line(text);
	}

	/// `name: value,`.
	fn field(&mut self, name: &str, value: impl AsRef<str>) {
		self.line(format!("{name}: {},", value.as_ref()));
	}

	/// `lines`, an expression of several lines, after `before` and with
	/// `after` on its last line.
	fn nested(&mut self, before: &str, lines: Vec<String>, after: &str) {
		let count = lines.len();

		for (index, line) in lines.into_iter().enumerate() {
			let line = if index == 0 {
				format!("{before}{line}")
			} else {
				line
			};
			let line = if index + 1 == count {
				format!("{line}{after}")
			} else {
				line
			};

			self.line(line);
		}
	}
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;

	use leptoskit_notifications::AndroidOptions;
	use leptoskit_notifications::AppleOptions;
	use leptoskit_notifications::BadgeSetting;
	use leptoskit_notifications::InterruptionLevel;
	use leptoskit_notifications::LocalTime;
	use leptoskit_notifications::MessageKind;
	use leptoskit_notifications::MessageOptions;
	use leptoskit_notifications::NotificationSound;
	use leptoskit_notifications::Send;
	use leptoskit_notifications::SendPriority;
	use leptoskit_notifications::TextDirection;
	use leptoskit_notifications::Variant;
	use leptoskit_notifications::WebOptions;
	use leptoskit_notifications::WebPushAction;

	use super::*;

	/// A send, built by hand.
	fn built(key: &str, spec: SendSpec, target: SendTarget, validate_only: bool) -> Send {
		Send {
			idempotency_key: key.into(),
			spec,
			target,
			validate_only,
		}
	}

	fn minimal() -> Send {
		built(
			"campaign:7d0c6f0e-4b8a-4e8e-9d55-0b5d1f2b9c11:r3",
			SendSpec {
				category: "news".into(),
				title: "Half price today".into(),
				body: "Everything in the shop, today only.".into(),
				..SendSpec::default()
			},
			SendTarget::Topic("news".into()),
			false,
		)
	}

	fn full_options() -> Send {
		built(
			"spring-sale-2027",
			SendSpec {
				category: "marketing".into(),
				title: "Spring sale".into(),
				body: "Half price on everything.".into(),
				data: Some(r#"{"sale":"spring"}"#.into()),
				options: MessageOptions {
					kind: MessageKind::Notification,
					priority: Some(SendPriority::High),
					image: Some("https://cdn.notes.example/sale.png".into()),
					sound: Some(NotificationSound::Named("chime.aiff".into())),
					badge: Some(BadgeSetting::Set(3)),
					link: Some("/shop".into()),
					collapse_key: Some("spring".into()),
					push_ttl: Some(86_400),
					android: Some(AndroidOptions {
						channel_id: Some("offers".into()),
						raw_channel_id: None,
						color: Some("#e5304f".into()),
						icon: None,
						tag: Some("sale".into()),
						sticky: Some(false),
					}),
					apple: Some(AppleOptions {
						subtitle: Some("Today only".into()),
						thread_id: Some("sales".into()),
						category: None,
						interruption_level: Some(InterruptionLevel::TimeSensitive),
						relevance_score: Some(0.5),
					}),
					web: Some(WebOptions {
						icon: Some("https://cdn.notes.example/icon.png".into()),
						badge_icon: None,
						actions: vec![WebPushAction {
							action: "open".into(),
							title: "Open".into(),
						}],
						require_interaction: Some(true),
						dir: Some(TextDirection::Ltr),
						lang: Some("en".into()),
					}),
				},
				variants: BTreeMap::from([(
					"fr".to_owned(),
					Variant {
						title: Some("Soldes de printemps".into()),
						body: Some("Moitié prix sur tout.".into()),
						subtitle: None,
						actions: BTreeMap::from([("open".to_owned(), "Ouvrir".to_owned())]),
					},
				)]),
				local_time: None,
				label: Some("spring-sale".into()),
				..SendSpec::default()
			},
			SendTarget::Condition("user.plan == 'pro' && 'news' in topics".into()),
			false,
		)
	}

	fn recipients() -> Send {
		built(
			"invoice-paid-42",
			SendSpec {
				category: "billing".into(),
				title: "Invoice paid".into(),
				body: "Invoice #42 is settled.".into(),
				..SendSpec::default()
			},
			SendTarget::Recipients(vec![
				uuid::uuid!("67e55044-10b1-426f-9247-bb680e5fe0c8"),
				uuid::uuid!("0b7f3c2e-9a41-4d0b-8f6e-2c5d8e1a9b30"),
			]),
			false,
		)
	}

	fn everyone() -> Send {
		built(
			"terms-v2",
			SendSpec {
				category: "account".into(),
				title: "Terms of service changed".into(),
				body: "The new terms take effect next month.".into(),
				..SendSpec::default()
			},
			SendTarget::Everyone,
			true,
		)
	}

	fn everyone_except() -> Send {
		built(
			"terms-v2-reminder",
			SendSpec {
				category: "account".into(),
				title: "Terms of service changed".into(),
				body: "A reminder: the new terms take effect next week.".into(),
				..SendSpec::default()
			},
			SendTarget::EveryoneExcept("'terms.accepted' in topics || user.plan == 'free'".into()),
			false,
		)
	}

	fn silent() -> Send {
		built(
			"sync-now",
			SendSpec {
				category: "sync".into(),
				title: "Sync".into(),
				data: Some(r#"{"sync":"inbox"}"#.into()),
				options: MessageOptions {
					kind: MessageKind::Data,
					priority: Some(SendPriority::High),
					..MessageOptions::default()
				},
				..SendSpec::default()
			},
			SendTarget::Topic("devices.sync".into()),
			false,
		)
	}

	fn scheduled() -> Send {
		let at = |text: &str| {
			Some(
				chrono::DateTime::parse_from_rfc3339(text)
					.unwrap()
					.with_timezone(&chrono::Utc),
			)
		};

		built(
			"weekly-summary",
			SendSpec {
				category: "summaries".into(),
				title: "Your weekly summary".into(),
				visible_at: at("2027-01-14T09:00:00Z"),
				expires_at: at("2027-01-15T09:00:00Z"),
				..SendSpec::default()
			},
			SendTarget::Everyone,
			false,
		)
	}

	fn local() -> Send {
		built(
			"update-to-2.1",
			SendSpec {
				category: "app".into(),
				title: "Update available".into(),
				body: "Version 2.1 fixes the sign-in bug.".into(),
				local_time: Some(LocalTime {
					at: "2027-01-14T09:00".into(),
					default_time_zone: Some("Europe/London".into()),
				}),
				..SendSpec::default()
			},
			SendTarget::Condition("device.platform == 'apns' && device.app_version < '2.1'".into()),
			false,
		)
	}

	fn escaping() -> Send {
		built(
			r#"quote-"and"-back\slash"#,
			SendSpec {
				category: "news".into(),
				title: r#"She said "hi" \o/"#.into(),
				body: "Line one\nLine two\tand a tab, an emoji 🎉, braces {} and a \u{202e}flip"
					.into(),
				data: Some(r##"{"quote":"\"#"}"##.into()),
				..SendSpec::default()
			},
			SendTarget::Condition("user.country == 'United Kingdom'".into()),
			false,
		)
	}

	/// The fixtures under `send_code/fixtures/`: what the generator writes,
	/// compiled as the code an app's server would hold.
	#[expect(
		clippy::unused_async,
		reason = "the generated code awaits the call, as an app's server does"
	)]
	mod compiled {
		/// Stands in for `leptoskit::rpc::client::call_as_app`: answers the
		/// send the code built, instead of sending it.
		async fn call_as_app(
			send: leptoskit_notifications::Send,
		) -> Result<leptoskit_notifications::Send, std::convert::Infallible> {
			Ok(send)
		}

		macro_rules! fixtures {
			($($name:ident),* $(,)?) => {
				$(
					pub(super) fn $name() -> leptoskit_notifications::Send {
						let built = async {
							Ok::<_, std::convert::Infallible>(include!(concat!(
								"send_code/fixtures/",
								stringify!($name),
								".rs"
							)))
						};

						match futures::executor::block_on(built) {
							Ok(send) => send,
						}
					}
				)*
			};
		}

		fixtures!(
			minimal,
			full_options,
			recipients,
			everyone,
			everyone_except,
			silent,
			scheduled,
			local,
			escaping,
		);
	}

	/// Each draft, built by hand; what its generated Rust builds; and the
	/// fixture's text.
	fn drafts() -> Vec<(&'static str, Send, Send, &'static str)> {
		vec![
			(
				"minimal",
				minimal(),
				compiled::minimal(),
				include_str!("send_code/fixtures/minimal.rs"),
			),
			(
				"full_options",
				full_options(),
				compiled::full_options(),
				include_str!("send_code/fixtures/full_options.rs"),
			),
			(
				"recipients",
				recipients(),
				compiled::recipients(),
				include_str!("send_code/fixtures/recipients.rs"),
			),
			(
				"everyone",
				everyone(),
				compiled::everyone(),
				include_str!("send_code/fixtures/everyone.rs"),
			),
			(
				"everyone_except",
				everyone_except(),
				compiled::everyone_except(),
				include_str!("send_code/fixtures/everyone_except.rs"),
			),
			(
				"silent",
				silent(),
				compiled::silent(),
				include_str!("send_code/fixtures/silent.rs"),
			),
			(
				"scheduled",
				scheduled(),
				compiled::scheduled(),
				include_str!("send_code/fixtures/scheduled.rs"),
			),
			(
				"local",
				local(),
				compiled::local(),
				include_str!("send_code/fixtures/local.rs"),
			),
			(
				"escaping",
				escaping(),
				compiled::escaping(),
				include_str!("send_code/fixtures/escaping.rs"),
			),
		]
	}

	#[test]
	fn each_draft_is_written_as_its_snapshot() {
		for (name, by_hand, _, fixture) in drafts() {
			let written = send(
				&by_hand.idempotency_key,
				&by_hand.spec,
				&by_hand.target,
				by_hand.validate_only,
			);
			assert_eq!(
				written,
				fixture.trim_end(),
				"{name}: the generated Rust isn't send_code/fixtures/{name}.rs"
			);
		}
	}

	#[test]
	fn the_generated_rust_builds_the_send_it_was_written_from() {
		for (name, by_hand, from_code, _) in drafts() {
			assert_eq!(
				serde_json::to_value(&from_code).unwrap(),
				serde_json::to_value(&by_hand).unwrap(),
				"{name}: the compiled code built another send"
			);
		}
	}

	#[test]
	fn every_option_is_written_even_when_it_is_unset() {
		let lines = spec_lines(&minimal().spec);
		let text = lines.join("\n");

		for field in [
			"options: leptoskit_notifications::MessageOptions {",
			"kind: leptoskit_notifications::MessageKind::Notification,",
			"android: None,",
			"variants: std::collections::BTreeMap::new(),",
			"label: None,",
		] {
			assert!(text.contains(field), "{field}\n{text}");
		}

		assert_eq!(
			lines.first().map(String::as_str),
			Some("leptoskit_notifications::SendSpec {")
		);
		assert_eq!(lines.last().map(String::as_str), Some("}"));
		assert_eq!(
			target_lines(&SendTarget::Everyone),
			vec!["leptoskit_notifications::SendTarget::Everyone".to_owned()]
		);
	}

	#[test]
	fn a_string_is_written_as_a_rust_literal() {
		assert_eq!(string("news"), "\"news\"");
		assert_eq!(string(""), "\"\"");
		assert_eq!(string("a\nb\tc\rd\0"), "\"a\\nb\\tc\\rd\\0\"");
		assert_eq!(string("bell\u{7}"), "\"bell\\u{7}\"");
		// Text that turns the line around is refused in a literal by rustc,
		// so it's escaped.
		assert_eq!(string("\u{202e}x\u{2066}"), "\"\\u{202e}x\\u{2066}\"");
		assert_eq!(string("é 🎉 {}"), "\"é 🎉 {}\"");
		// Quotes and backslashes read better raw, with enough hashes.
		assert_eq!(string(r#"say "hi""#), "r#\"say \"hi\"\"#");
		assert_eq!(string(r"C:\path"), "r\"C:\\path\"");

		assert_eq!(string(r##"a "# b"##), r###"r##"a "# b"##"###);
		// A quote beside a control character is escaped instead.
		assert_eq!(string("\"\n"), "\"\\\"\\n\"");
		assert_eq!(string("back\\slash\n"), "\"back\\\\slash\\n\"");
	}
}
