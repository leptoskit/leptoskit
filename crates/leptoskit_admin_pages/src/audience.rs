//! Who a draft goes to: the audience card's logic, which the admin's server
//! and the page share.
//!
//! "People who match…" is built as a [`Sentence`] and sent as a condition's
//! text. [`write`] turns a sentence into the text the service reads, the
//! same text [`Condition`]'s `Display` writes, and [`sentence_of`] turns a
//! parsed condition back into a sentence when the builder can show it. A
//! sentence is parts joined by one word, each part one clause or a group in
//! brackets joined by the other word, then "unless" clauses joined by "or":
//! one level of grouping, which is what the builder offers. Anything deeper
//! is written by hand.
//!
//! A sentence of "unless" clauses alone is everyone except the people they
//! name. Its text is one `!( … )` around the whole, which a condition target
//! refuses as an everyone audience in disguise, so it is sent as
//! [`SendTarget::EveryoneExcept`] with the condition inside. [`read`] reads
//! either shape.
//!
//! Every check is the service's own: [`Condition::parse`] for a condition,
//! with the byte offset it stopped at, and
//! [`check_target`](leptoskit_notifications::check_target) for a target.

use std::collections::BTreeSet;

use leptoskit_notifications::SendTarget;
use leptoskit_notifications::condition::Condition;
use leptoskit_notifications::condition::DeviceKey;
use leptoskit_notifications::condition::NumericOp;
use leptoskit_notifications::condition::Test;
use leptoskit_notifications::condition::quoted;
use leptoskit_notifications::push::PushPlatform;

use crate::model::notifications::AudienceFields;
use crate::model::notifications::AudienceKind;
use crate::model::notifications::Clause;
use crate::model::notifications::Join;
use crate::model::notifications::Op;
use crate::model::notifications::Sentence;
use crate::model::notifications::Subject;

/// What stands in the text where something isn't picked yet.
pub const GAP: &str = "…";

/// The device details a clause can ask about, by their names after
/// `device.`.
#[must_use]
pub fn device_keys() -> Vec<&'static str> {
	DeviceKey::ALL.iter().map(|key| key.as_str()).collect()
}

/// The platforms `device.platform` can be, by the names a condition uses.
#[must_use]
pub fn platforms() -> [&'static str; 3] {
	[
		PushPlatform::Apns.as_str(),
		PushPlatform::Fcm.as_str(),
		PushPlatform::WebPush.as_str(),
	]
}

/// Why a sentence or a condition can't be sent yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
	/// What's wrong, in words.
	pub message: String,
	/// Where in the text, in bytes, when the parser said.
	pub offset: Option<usize>,
}

impl Problem {
	/// The problem as a sentence: `Not a condition yet: an unclosed `(`
	/// (at byte 12).`
	#[must_use]
	pub fn words(&self) -> String {
		match self.offset {
			Some(offset) => format!("Not a condition yet: {} (at byte {offset}).", self.message),
			None => self.message.clone(),
		}
	}
}

/// A sentence as condition text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
	/// The condition's text: the service's own spelling once it parses,
	/// with [`GAP`] where something isn't picked yet.
	pub text: String,
	/// Why it can't be sent yet, when it can't.
	pub problem: Option<Problem>,
}

/// One clause as condition text, and what it still needs, when anything.
fn clause_text(clause: &Clause) -> (String, Option<String>) {
	if clause.subject == Subject::Topic {
		return if clause.key.is_empty() {
			(
				format!("'{GAP}' in topics"),
				Some("Pick a topic.".to_owned()),
			)
		} else {
			(format!("'{}' in topics", clause.key), None)
		};
	}

	let (subject, nothing) = match clause.subject {
		Subject::Device => ("device", "Pick a device detail."),
		_ => ("user", "Pick an attribute."),
	};

	let mut missing = clause.key.is_empty().then(|| nothing.to_owned());
	let key = if clause.key.is_empty() {
		GAP
	} else {
		clause.key.as_str()
	};

	let path = format!("{subject}.{key}");

	if clause.op == Op::Has {
		return (format!("has({path})"), missing);
	}

	if clause.values.is_empty() {
		missing.get_or_insert_with(|| format!("Pick a value for {key}."));
	}

	let value = clause
		.values
		.first()
		.map_or_else(|| GAP.to_owned(), |value| quoted(value));

	let text = match clause.op {
		Op::Is => format!("{path} == {value}"),
		Op::IsNot => format!("{path} != {value}"),
		Op::Less => format!("{path} < {value}"),
		Op::AtMost => format!("{path} <= {value}"),
		Op::More => format!("{path} > {value}"),
		Op::AtLeast => format!("{path} >= {value}"),

		Op::OneOf if clause.values.is_empty() => format!("{path} in [{GAP}]"),
		Op::OneOf | Op::Has => {
			let values: Vec<String> = clause.values.iter().map(|value| quoted(value)).collect();
			format!("{path} in [{}]", values.join(", "))
		}
	};

	(text, missing)
}

/// The operator a join is written with.
fn operator(join: Join) -> &'static str {
	match join {
		Join::And => " && ",
		Join::Or => " || ",
	}
}

/// The parts that hold a clause, and the word between them. A sentence
/// whose only part is a group means the group's own word over its
/// clauses.
fn shape(sentence: &Sentence) -> (Join, Vec<Vec<&Clause>>) {
	let parts: Vec<&Vec<Clause>> = sentence
		.parts
		.iter()
		.filter(|part| !part.is_empty())
		.collect();

	match parts.as_slice() {
		[group] if group.len() > 1 => (
			sentence.join.other(),
			group.iter().map(|clause| vec![clause]).collect(),
		),
		_ => (
			sentence.join,
			parts.iter().map(|part| part.iter().collect()).collect(),
		),
	}
}

/// `sentence` as the condition text the service reads, with what stops it
/// from being sent, when anything does.
///
/// A whole sentence is written the way [`Condition`]'s `Display` writes
/// it, brackets only where the meaning needs them, and checked by
/// [`Condition::parse`]: what comes back is the parsed condition's own
/// text, or the parser's complaint with the byte it stopped at. A sentence
/// with something left to pick isn't parsed; [`GAP`] marks the place.
#[must_use]
pub fn write(sentence: &Sentence) -> Written {
	let (join, parts) = shape(sentence);
	let mut missing: Option<String> = None;
	let mut clause = |one: &Clause| {
		let (text, needs) = clause_text(one);

		if missing.is_none() {
			missing = needs;
		}

		text
	};
	let rendered: Vec<String> = parts
		.iter()
		.map(|part| {
			let inner: Vec<String> = part.iter().map(|one| clause(one)).collect();

			match inner.as_slice() {
				[one] => one.clone(),
				// An `||` group under `&&` needs its brackets; an `&&`
				// group under `||` binds tighter without them.
				_ if join == Join::And => format!("({})", inner.join(operator(Join::Or))),
				_ => inner.join(operator(Join::And)),
			}
		})
		.collect();
	let unless: Vec<String> = sentence.unless.iter().map(clause).collect();
	let mut text = rendered.join(operator(join));

	if !unless.is_empty() {
		let ruled_out = format!("!({})", unless.join(operator(Join::Or)));

		text = match parts.len() {
			0 => ruled_out,
			1 => format!("{text} && {ruled_out}"),

			_ if join == Join::Or => format!("({text}) && {ruled_out}"),
			_ => format!("{text} && {ruled_out}"),
		};
	}

	let problem = if parts.is_empty() && unless.is_empty() {
		Some("Add a clause: who must people be to get it?".to_owned())
	} else {
		missing
	};

	if let Some(message) = problem {
		return Written {
			text,
			problem: Some(Problem {
				message,
				offset: None,
			}),
		};
	}

	match read(&text) {
		Ok(condition) => Written {
			text: condition.to_string(),
			problem: None,
		},
		Err(problem) => Written {
			text,
			problem: Some(problem),
		},
	}
}

/// The condition inside `text`, when `text` is
/// one `!( … )` around the whole: the `(` after the `!` is closed by the
/// last thing in it. A bracket inside a quoted value doesn't count, and a
/// doubled quote inside one opens and closes again, which counts the same.
fn negated_whole(text: &str) -> Option<&str> {
	let trimmed = text.trim_end();
	let start = trimmed.len() - trimmed.trim_start().len();
	let after_not = trimmed[start..].strip_prefix('!')?;
	let open = trimmed.len() - after_not.trim_start().len();

	if trimmed.as_bytes().get(open) != Some(&b'(') {
		return None;
	}

	let (mut depth, mut quoted) = (0_usize, false);

	for (at, byte) in trimmed.bytes().enumerate().skip(open) {
		match byte {
			b'\'' => quoted = !quoted,
			b'(' if !quoted => depth += 1,
			b')' if !quoted => {
				depth -= 1;

				if depth == 0 {
					return (at + 1 == trimmed.len()).then(|| &trimmed[open + 1..at]);
				}
			}
			_ => {}
		}
	}

	None
}

/// The condition `text` says: one the service takes as a condition, or one
/// `!( … )` around a condition it takes, which is everyone except the
/// people that condition matches.
///
/// # Errors
///
/// The parser's complaint about the whole text, with the byte it stopped
/// at.
pub fn read(text: &str) -> Result<Condition, Problem> {
	let error = match Condition::parse(text) {
		Ok(condition) => return Ok(condition),
		Err(error) => error,
	};

	negated_whole(text)
		.and_then(|inner| Condition::parse(inner).ok())
		.map(|left_out| Condition::Not(Box::new(left_out)))
		.ok_or(Problem {
			message: error.message,
			offset: Some(error.offset),
		})
}

/// The target a checked condition's text is: the condition itself, or
/// everyone except what one `!( … )` around the whole holds.
fn addressed(text: String) -> SendTarget {
	if Condition::parse(&text).is_ok() {
		return SendTarget::Condition(text);
	}

	match negated_whole(&text) {
		Some(inner) => SendTarget::EveryoneExcept(inner.to_owned()),
		None => SendTarget::Condition(text),
	}
}

/// A condition written by hand, checked: its own text as the service
/// writes it, or why it isn't one, with the byte the parser stopped at.
///
/// # Errors
///
/// The parser's complaint, or a note when nothing is written yet.
pub fn check(text: &str) -> Result<String, Problem> {
	if text.trim().is_empty() {
		return Err(Problem {
			message: "Write a condition, such as 'news.sports' in topics && user.plan == 'pro'."
				.to_owned(),
			offset: None,
		});
	}

	read(text).map(|condition| condition.to_string())
}

/// A numeric bound as `Display` writes it: plain digits, or exponent form
/// once plain digits would be longer than 24.
fn number(bound: f64) -> String {
	let plain = bound.to_string();

	if plain.len() <= 24 {
		plain
	} else {
		format!("{bound:e}")
	}
}

/// One predicate as a clause, or `None` for anything that isn't one.
fn clause_of(condition: &Condition) -> Option<Clause> {
	let (subject, key, test) = match condition {
		Condition::Topic(topic) => {
			return Some(Clause {
				key: topic.clone(),
				..Clause::new(Subject::Topic)
			});
		}
		Condition::Attribute { key, test } => (Subject::Attribute, key.clone(), test),
		Condition::Device { key, test } => (Subject::Device, key.as_str().to_owned(), test),
		_ => return None,
	};

	let ordering = |op: NumericOp| match op {
		NumericOp::Less => Op::Less,
		NumericOp::LessEq => Op::AtMost,
		NumericOp::Greater => Op::More,
		NumericOp::GreaterEq => Op::AtLeast,
	};

	let (op, values) = match test {
		Test::Equals(value) => (Op::Is, vec![value.clone()]),
		Test::NotEquals(value) => (Op::IsNot, vec![value.clone()]),
		Test::AnyOf(values) => (Op::OneOf, values.clone()),
		Test::Has => (Op::Has, Vec::new()),
		Test::Numeric { op, bound } => (ordering(*op), vec![number(*bound)]),
		Test::Version { op, bound } => (ordering(*op), vec![bound.clone()]),
	};

	Some(Clause {
		subject,
		key,
		op,
		values,
	})
}

/// The operands of a chain of `join`, left to right: the parser groups `a
/// && b && c` to the left.
fn chain(condition: &Condition, join: Join) -> Vec<&Condition> {
	let mut operands = Vec::new();
	let mut node = condition;

	loop {
		match (node, join) {
			(Condition::And(left, right), Join::And) | (Condition::Or(left, right), Join::Or) => {
				operands.push(right.as_ref());
				node = left;
			}
			_ => {
				operands.push(node);
				break;
			}
		}
	}

	operands.reverse();
	operands
}

/// The clauses of a chain of `join` whose every operand is a predicate.
fn clauses_of(condition: &Condition, join: Join) -> Option<Vec<Clause>> {
	chain(condition, join).into_iter().map(clause_of).collect()
}

/// The join a node is a chain of, if it is one.
fn join_of(condition: &Condition) -> Option<Join> {
	match condition {
		Condition::And(..) => Some(Join::And),
		Condition::Or(..) => Some(Join::Or),
		_ => None,
	}
}

/// The sentence a parsed condition reads as, or `None` when the builder
/// can't show it: a `!` other than one "unless" at the end, brackets
/// inside a group, or an "unless" whose clauses aren't joined by "or". One
/// `!` around the whole is a sentence of "unless" alone: everyone except.
#[must_use]
pub fn sentence_of(condition: &Condition) -> Option<Sentence> {
	if let Condition::Not(inner) = condition {
		return match join_of(inner) {
			Some(Join::And) => None,
			_ => Some(Sentence {
				unless: clauses_of(inner, Join::Or)?,
				..Sentence::default()
			}),
		};
	}

	let (main, unless) = match condition {
		Condition::And(left, right) => match right.as_ref() {
			Condition::Not(inner) => (left.as_ref(), Some(inner.as_ref())),
			_ => (condition, None),
		},

		_ => (condition, None),
	};

	let unless = match unless {
		None => Vec::new(),

		Some(inner) if join_of(inner) == Some(Join::And) => return None,
		Some(inner) => clauses_of(inner, Join::Or)?,
	};

	let join = join_of(main).unwrap_or_default();
	let parts = chain(main, join)
		.into_iter()
		.map(|operand| match join_of(operand) {
			Some(inner) if inner != join => clauses_of(operand, inner),
			Some(_) => None,
			None => clause_of(operand).map(|clause| vec![clause]),
		})
		.collect::<Option<Vec<_>>>()?;

	Some(Sentence {
		join,
		parts,
		unless,
	})
}

/// The people a pasted list names: ids separated by lines, spaces, commas,
/// or semicolons, each once, at most `most` of them.
///
/// # Errors
///
/// What isn't an id, or that there are none or too many.
pub fn people_of(text: &str, most: usize) -> Result<Vec<uuid::Uuid>, String> {
	let mut seen = BTreeSet::new();
	let mut people = Vec::new();
	let mut wrong = Vec::new();

	for word in text
		.split(|character: char| character.is_whitespace() || matches!(character, ',' | ';'))
		.filter(|word| !word.is_empty())
	{
		match word.parse::<uuid::Uuid>() {
			Ok(id) => {
				if seen.insert(id) {
					people.push(id);
				}
			}
			Err(_) => wrong.push(word),
		}
	}

	if let Some(first) = wrong.first() {
		let more = match wrong.len() {
			1 => String::new(),
			2 => " and 1 more".to_owned(),
			n => format!(" and {} more", n - 1),
		};

		return Err(format!(
			"`{first}`{more} isn't a person's id. Ids are the ones your app names people by in \
			 the service, UUIDs such as 0a0a0000-0000-7000-8000-000000000001."
		));
	}

	if people.is_empty() {
		return Err("Paste the ids of the people it goes to, one per line.".to_owned());
	}

	if people.len() > most {
		return Err(format!(
			"These are {} people, and a send names at most {}. For more, use a topic or a \
			 condition.",
			crate::analytics::format::thousands(people.len() as u64),
			crate::analytics::format::thousands(most as u64)
		));
	}

	Ok(people)
}

/// A condition's text for `fields`: written by hand, or built.
///
/// # Errors
///
/// Why it can't be sent yet.
pub fn condition_of(fields: &AudienceFields) -> Result<String, Problem> {
	if fields.by_hand {
		return check(&fields.text);
	}

	let written = write(&fields.sentence);

	match written.problem {
		Some(problem) => Err(problem),
		None => Ok(written.text),
	}
}

/// `text` with its first letter in capitals, for a check's message.
fn sentence_case(text: &str) -> String {
	let mut characters = text.chars();

	match characters.next() {
		Some(first) => first.to_uppercase().chain(characters).collect(),
		None => String::new(),
	}
}

/// The target `fields` make, once they make one, checked as a send's
/// target is.
///
/// # Errors
///
/// Why it isn't one yet, in words.
pub fn target_of(fields: &AudienceFields, most: usize) -> Result<SendTarget, String> {
	let target = match fields.kind {
		None => return Err("Choose who it goes to.".to_owned()),
		Some(AudienceKind::Everyone) => SendTarget::Everyone,
		Some(AudienceKind::Topic) => {
			let topic = fields.topic.trim();

			if topic.is_empty() {
				return Err("Pick a topic.".to_owned());
			}

			SendTarget::Topic(topic.to_owned())
		}
		Some(AudienceKind::Matching) => {
			addressed(condition_of(fields).map_err(|problem| problem.words())?)
		}
		Some(AudienceKind::People) => SendTarget::Recipients(people_of(&fields.people, most)?),
	};

	leptoskit_notifications::check_target(&target)
		.map_err(|problem| format!("{}.", sentence_case(&problem)))?;

	Ok(target)
}

/// What the card holds for a draft that goes to `target`. A condition the
/// builder can show is a sentence; any other is written by hand. Everyone
/// except is a sentence of "unless" alone, or `!( … )` by hand.
#[must_use]
pub fn fields_of(target: Option<&SendTarget>) -> AudienceFields {
	let Some(target) = target else {
		return AudienceFields::default();
	};

	match target {
		SendTarget::Everyone => AudienceFields {
			kind: Some(AudienceKind::Everyone),
			..AudienceFields::default()
		},
		SendTarget::Topic(topic) => AudienceFields {
			kind: Some(AudienceKind::Topic),
			topic: topic.clone(),
			..AudienceFields::default()
		},
		SendTarget::Condition(text) => {
			let sentence = Condition::parse(text)
				.ok()
				.and_then(|condition| sentence_of(&condition));

			AudienceFields {
				kind: Some(AudienceKind::Matching),
				by_hand: sentence.is_none(),
				sentence: sentence.unwrap_or_default(),
				text: text.clone(),
				..AudienceFields::default()
			}
		}
		SendTarget::EveryoneExcept(inner) => {
			let left_out = Condition::parse(inner).ok();
			let sentence = left_out
				.clone()
				.and_then(|condition| sentence_of(&Condition::Not(Box::new(condition))));

			AudienceFields {
				kind: Some(AudienceKind::Matching),
				by_hand: sentence.is_none(),
				sentence: sentence.unwrap_or_default(),
				text: left_out.map_or_else(
					|| format!("!({inner})"),
					|condition| Condition::Not(Box::new(condition)).to_string(),
				),
				..AudienceFields::default()
			}
		}
		SendTarget::Recipients(people) => AudienceFields {
			kind: Some(AudienceKind::People),
			people: people
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
				.join("\n"),
			..AudienceFields::default()
		},
	}
}

/// A saved target in words, for the line that says what the draft keeps:
/// `everyone`, `topic news.sports`, `3 named people`.
#[must_use]
pub fn words(target: Option<&SendTarget>) -> String {
	match target {
		None => "no audience".to_owned(),
		Some(SendTarget::Everyone) => "everyone".to_owned(),
		Some(SendTarget::EveryoneExcept(text)) => {
			format!("everyone except people who match {text}")
		}
		Some(SendTarget::Topic(topic)) => format!("topic {topic}"),
		Some(SendTarget::Condition(text)) => format!("people who match {text}"),

		Some(SendTarget::Recipients(people)) if people.len() == 1 => "1 named person".to_owned(),
		Some(SendTarget::Recipients(people)) => {
			format!(
				"{} named people",
				crate::analytics::format::thousands(people.len() as u64)
			)
		}
	}
}

/// Where `after` differs from `before`, as a range of `after`'s bytes on
/// character boundaries: what a change wrote. `None` when nothing was
/// written, only removed or nothing at all.
#[must_use]
pub fn changed(before: &str, after: &str) -> Option<std::ops::Range<usize>> {
	let start = before
		.char_indices()
		.zip(after.chars())
		.find(|((_, one), two)| one != two)
		.map_or_else(|| before.len().min(after.len()), |((index, _), _)| index);
	let tail = before[start..]
		.chars()
		.rev()
		.zip(after[start..].chars().rev())
		.take_while(|(one, two)| one == two)
		.map(|(one, _)| one.len_utf8())
		.sum::<usize>();
	let end = after.len() - tail;

	(start < end).then_some(start..end)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn topic(name: &str) -> Clause {
		Clause {
			key: name.into(),
			..Clause::new(Subject::Topic)
		}
	}

	fn attribute(key: &str, op: Op, values: &[&str]) -> Clause {
		Clause {
			subject: Subject::Attribute,
			key: key.into(),
			op,
			values: values.iter().map(|value| (*value).to_owned()).collect(),
		}
	}

	fn device(key: &str, op: Op, values: &[&str]) -> Clause {
		Clause {
			subject: Subject::Device,
			..attribute(key, op, values)
		}
	}

	/// Sentences the builder makes, with the text each is sent as.
	fn sentences() -> Vec<(Sentence, &'static str)> {
		vec![
			(
				Sentence {
					join: Join::And,
					parts: vec![
						vec![topic("news.sports")],
						vec![attribute("plan", Op::Is, &["pro"])],
					],
					unless: Vec::new(),
				},
				"'news.sports' in topics && user.plan == 'pro'",
			),
			(
				Sentence {
					join: Join::And,
					parts: vec![
						vec![topic("news.sports")],
						vec![
							attribute("plan", Op::Is, &["pro"]),
							attribute("plan", Op::Is, &["team"]),
						],
					],
					unless: vec![topic("news.muted"), attribute("country", Op::Is, &["FR"])],
				},
				"'news.sports' in topics && (user.plan == 'pro' || user.plan == 'team') && \
				 !('news.muted' in topics || user.country == 'FR')",
			),
			(
				Sentence {
					join: Join::Or,
					parts: vec![
						vec![topic("billing")],
						vec![
							attribute("seats", Op::AtLeast, &["10"]),
							device("platform", Op::Is, &["apns"]),
						],
					],
					unless: vec![device("app_version", Op::Less, &["2.1"])],
				},
				"('billing' in topics || user.seats >= '10' && device.platform == 'apns') && \
				 !(device.app_version < '2.1')",
			),
			(
				Sentence {
					join: Join::Or,
					parts: vec![
						vec![attribute("city", Op::OneOf, &["New York", "Coeur d'Alene"])],
						vec![attribute("beta", Op::Has, &[])],
						vec![attribute("plan", Op::IsNot, &["free"])],
					],
					unless: Vec::new(),
				},
				"user.city in ['New York', 'Coeur d''Alene'] || has(user.beta) || user.plan != \
				 'free'",
			),
			(
				Sentence {
					join: Join::And,
					parts: vec![
						vec![device("language", Op::Is, &["fr"])],
						vec![attribute("visits", Op::More, &["2.5"])],
						vec![attribute("age", Op::AtMost, &["30"])],
						vec![device("locale", Op::Has, &[])],
					],
					unless: vec![topic("a"), topic("b")],
				},
				"device.language == 'fr' && user.visits > '2.5' && user.age <= '30' && \
				 has(device.locale) && !('a' in topics || 'b' in topics)",
			),
		]
	}

	#[test]
	fn a_sentence_is_written_as_the_service_writes_it_and_read_back() {
		for (sentence, expected) in sentences() {
			let written = write(&sentence);
			assert_eq!(written.problem, None, "{expected}");
			assert_eq!(written.text, expected);

			// The service reads it, writes it the same way, and the tree it
			// read is the sentence again.
			let parsed = Condition::parse(&written.text).unwrap();
			assert_eq!(parsed.to_string(), expected);
			assert_eq!(sentence_of(&parsed).as_ref(), Some(&sentence), "{expected}");

			// So is the target a draft saves.
			let fields = AudienceFields {
				kind: Some(AudienceKind::Matching),
				sentence: sentence.clone(),
				..AudienceFields::default()
			};
			let target = target_of(&fields, 1_000).unwrap();
			assert_eq!(target, SendTarget::Condition(expected.to_owned()));
			assert_eq!(
				fields_of(Some(&target)),
				AudienceFields {
					text: expected.to_owned(),
					..fields
				}
			);
		}
	}

	#[test]
	fn a_lone_group_is_its_own_word_over_its_clauses() {
		let sentence = Sentence {
			join: Join::And,
			parts: vec![vec![topic("a"), topic("b")], Vec::new()],
			unless: Vec::new(),
		};
		let written = write(&sentence);
		assert_eq!(written.text, "'a' in topics || 'b' in topics");
		assert_eq!(
			sentence_of(&Condition::parse(&written.text).unwrap()),
			Some(Sentence {
				join: Join::Or,
				parts: vec![vec![topic("a")], vec![topic("b")]],
				unless: Vec::new(),
			})
		);
	}

	#[test]
	fn what_isnt_picked_yet_is_said_and_marked_in_the_text() {
		let sentence = Sentence {
			join: Join::And,
			parts: vec![
				vec![topic("news")],
				vec![attribute("plan", Op::Is, &[])],
				vec![Clause::new(Subject::Attribute)],
			],
			unless: Vec::new(),
		};
		let written = write(&sentence);
		assert_eq!(
			written.text,
			"'news' in topics && user.plan == … && user.… == …"
		);
		assert_eq!(
			written.problem,
			Some(Problem {
				message: "Pick a value for plan.".into(),
				offset: None,
			})
		);

		let empty = write(&Sentence::default());
		assert!(empty.problem.unwrap().message.starts_with("Add a clause"));
	}

	#[test]
	fn a_sentence_that_starts_with_unless_is_everyone_except() {
		let sentence = Sentence {
			unless: vec![topic("news.muted"), attribute("plan", Op::Is, &["free"])],
			..Sentence::default()
		};
		let written = write(&sentence);
		assert_eq!(written.problem, None);
		assert_eq!(
			written.text,
			"!('news.muted' in topics || user.plan == 'free')"
		);

		// The text reads back as the same sentence.
		let read_back = read(&written.text).unwrap();
		assert_eq!(sentence_of(&read_back).as_ref(), Some(&sentence));

		// It is sent as everyone except who the clauses name, and a draft
		// saved that way opens as the same sentence.
		let fields = AudienceFields {
			kind: Some(AudienceKind::Matching),
			sentence: sentence.clone(),
			..AudienceFields::default()
		};
		let target = target_of(&fields, 1_000).unwrap();
		assert_eq!(
			target,
			SendTarget::EveryoneExcept("'news.muted' in topics || user.plan == 'free'".into())
		);
		assert_eq!(
			fields_of(Some(&target)),
			AudienceFields {
				text: written.text.clone(),
				..fields
			}
		);
		assert_eq!(
			words(Some(&target)),
			"everyone except people who match 'news.muted' in topics || user.plan == 'free'"
		);

		// An unless clause still to pick is said, as any clause is.
		let unpicked = write(&Sentence {
			unless: vec![Clause::new(Subject::Topic)],
			..Sentence::default()
		});
		assert_eq!(unpicked.text, "!('…' in topics)");
		assert_eq!(unpicked.problem.unwrap().message, "Pick a topic.");
	}

	#[test]
	fn everyone_except_is_written_by_hand_as_one_negation_of_the_whole() {
		// Spaces, and a bracket inside a quoted value, are the text's own.
		assert_eq!(
			check(" ! ( user.city == 'a)b' || 'news' in topics ) "),
			Ok("!(user.city == 'a)b' || 'news' in topics)".to_owned())
		);
		let fields = AudienceFields {
			kind: Some(AudienceKind::Matching),
			by_hand: true,
			text: "!(user.plan == 'pro' && has(user.beta))".into(),
			..AudienceFields::default()
		};
		let target = target_of(&fields, 1_000).unwrap();
		assert_eq!(
			target,
			SendTarget::EveryoneExcept("user.plan == 'pro' && has(user.beta)".into())
		);

		// The builder can't show an `&&` after unless, so it stays by hand.
		assert_eq!(fields_of(Some(&target)), fields);

		// Two negations aren't one of the whole: the service's refusal
		// stands, and so does where the parser stopped in the text.
		let problem = check("!('a' in topics) && !('b' in topics)").unwrap_err();
		assert!(problem.message.contains("no topics"), "{problem:?}");
		let problem = check("!('a' in topics && )").unwrap_err();
		assert_eq!(problem.offset, Some(19), "{problem:?}");
		let problem = check("!(!('a' in topics))").map(|text| {
			// Already anchored: a plain condition, not everyone except.
			target_of(
				&AudienceFields {
					kind: Some(AudienceKind::Matching),
					by_hand: true,
					text,
					..AudienceFields::default()
				},
				1_000,
			)
		});
		assert!(
			matches!(problem, Ok(Ok(SendTarget::Condition(_)))),
			"{problem:?}"
		);
	}

	#[test]
	fn the_parsers_complaint_keeps_its_byte_offset() {
		// A value that isn't a number, compared as one.
		let sentence = Sentence {
			parts: vec![
				vec![topic("news")],
				vec![attribute("seats", Op::More, &["many"])],
			],
			..Sentence::default()
		};
		let written = write(&sentence);
		assert_eq!(written.text, "'news' in topics && user.seats > 'many'");
		let problem = written.problem.unwrap();
		assert_eq!(
			problem.offset,
			Some(34),
			"the value, inside its quotes: {problem:?}"
		);
		assert!(problem.words().ends_with("(at byte 34)."), "{problem:?}");

		// By hand, the same.
		let problem = check("'news' in topics && (user.plan == 'pro'").unwrap_err();
		assert_eq!(problem.offset, Some(39), "{problem:?}");
		assert_eq!(
			check("user.plan=='pro'&&'a' in topics"),
			Ok("user.plan == 'pro' && 'a' in topics".to_owned())
		);
	}

	#[test]
	fn what_the_builder_cant_show_is_written_by_hand() {
		for text in [
			"'a' in topics && ('b' in topics || ('c' in topics && 'd' in topics))",
			"'a' in topics && !('b' in topics) && 'c' in topics",
			"'a' in topics && !('b' in topics && 'c' in topics)",
			"'a' in topics && ('b' in topics && 'c' in topics)",
			"'a' in topics && ('b' in topics || !('c' in topics))",
		] {
			let condition = Condition::parse(text).unwrap();
			assert_eq!(sentence_of(&condition), None, "{text}");

			let fields = fields_of(Some(&SendTarget::Condition(text.into())));
			assert!(fields.by_hand, "{text}");
			assert_eq!(fields.text, text);
			assert_eq!(
				target_of(&fields, 1_000),
				Ok(SendTarget::Condition(condition.to_string()))
			);
		}
	}

	#[test]
	fn every_audience_is_a_target_and_back() {
		let ada = uuid::Uuid::from_u128(1);
		let grace = uuid::Uuid::from_u128(2);

		for target in [
			SendTarget::Everyone,
			SendTarget::Topic("news.sports".into()),
			SendTarget::Condition("user.plan == 'pro'".into()),
			SendTarget::Recipients(vec![ada, grace]),
			SendTarget::EveryoneExcept("user.plan == 'pro'".into()),
		] {
			assert_eq!(target_of(&fields_of(Some(&target)), 1_000), Ok(target));
		}

		assert_eq!(fields_of(None).kind, None);
		assert_eq!(
			target_of(&AudienceFields::default(), 1_000),
			Err("Choose who it goes to.".to_owned())
		);
		let no_topic = AudienceFields {
			kind: Some(AudienceKind::Topic),
			..AudienceFields::default()
		};
		assert_eq!(target_of(&no_topic, 1_000), Err("Pick a topic.".to_owned()));
		let bad_topic = AudienceFields {
			topic: "news sports".into(),
			..no_topic
		};
		assert!(
			target_of(&bad_topic, 1_000)
				.unwrap_err()
				.starts_with("A topic name uses"),
			"{bad_topic:?}"
		);
	}

	#[test]
	fn pasted_people_are_checked_and_counted_once() {
		let ada = uuid::Uuid::from_u128(1);
		let grace = uuid::Uuid::from_u128(2);
		let pasted = format!("{ada}\n{grace}, {ada};\n\n");
		assert_eq!(people_of(&pasted, 1_000), Ok(vec![ada, grace]));

		let wrong = people_of(&format!("{ada}\nada@example.com\nbob"), 1_000).unwrap_err();
		assert!(
			wrong.starts_with("`ada@example.com` and 1 more isn't a person's id"),
			"{wrong}"
		);
		assert!(people_of("  ", 1_000).unwrap_err().starts_with("Paste"));
		let many = people_of(&format!("{ada} {grace}"), 1).unwrap_err();
		assert!(many.contains("at most 1."), "{many}");
	}

	#[test]
	fn a_change_is_where_the_text_differs() {
		assert_eq!(
			changed("user.plan == 'pro'", "user.plan == 'team'"),
			Some(14..18)
		);
		assert_eq!(
			changed("'a' in topics", "'a' in topics && 'b' in topics"),
			Some(13..30)
		);
		assert_eq!(changed("abc", "abc"), None);
		assert_eq!(changed("abcd", "abd"), None, "only removed");
		assert_eq!(changed("'é'", "'éa'"), Some(3..4));
		assert_eq!(changed("", "x"), Some(0..1));
	}
}
