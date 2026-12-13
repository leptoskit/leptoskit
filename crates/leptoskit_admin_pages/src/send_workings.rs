//! The Notifications Workings: a send's underside, in five stations.
//!
//! **Write** is the `SendSpec` as Rust; **Address** the `SendTarget` and
//! which index the fanout walks; **Check** what the service checks, the
//! bytes each provider is sent, and the count; **Fan out** the
//! `notification_sends` row, its batches, and who has a device on each
//! platform; **Deliver** when it goes and the call that sends it. The
//! composer draws them from the draft as the admin's server last saved it,
//! and a send's results from what was sent. Every value is the real one at
//! that hop; a station that has nothing to show says why.

use leptoskit_notifications::FANOUT_BATCH;
use leptoskit_notifications::SendSpec;
use leptoskit_notifications::SendTarget;
use leptoskit_notifications::condition::Condition;

use crate::components::Line;
use crate::components::Tone;
use crate::model::notifications::Estimate;
use crate::model::notifications::Held;
use crate::model::notifications::Proofs;
use crate::model::notifications::Sent;
use crate::send_code;
use crate::workings::Body;
use crate::workings::Drawer;
use crate::workings::Station;

/// The drawer's id: `workings-tab:notification`, `#workings=notification`.
pub const DRAWER: &str = "notification";

/// The stations, top to bottom.
pub const STATIONS: [&str; 5] = ["Write", "Address", "Check", "Fan out", "Deliver"];

/// What a drawer is drawn from.
#[derive(Clone, Copy, Debug)]
pub struct Bench<'a> {
	/// The send's idempotency key: the revision's launch key for a draft.
	pub key: &'a str,
	pub spec: &'a SendSpec,
	/// Who it goes to, when that is known.
	pub target: Option<&'a SendTarget>,
	/// What each provider is sent, measured, when it was.
	pub proofs: Option<&'a Proofs>,
	pub counts: Counts<'a>,
	pub deliver: Deliver<'a>,
}

/// How many people a send reaches.
#[derive(Clone, Copy, Debug)]
pub enum Counts<'a> {
	/// A draft's audience, as the meter last counted it.
	Estimated(&'a Estimate),
	/// What a send came to.
	Sent(&'a Sent),
	/// Nothing counted, and why.
	Uncounted(&'a str),
}

/// How it goes.
#[derive(Clone, Copy, Debug)]
pub enum Deliver<'a> {
	/// A draft, which launching sends.
	Launch {
		/// The campaign's id.
		id: &'a str,
		revision: u32,
		/// Who launches it: the signed-in admin.
		by: &'a str,
		/// When it goes, in words: `Now`, `Thu 14 Jan 2027 at 09:00 (UTC)`.
		when: &'a str,
	},
	/// A send that was made.
	Sent {
		/// When it went, in words.
		when: &'a str,
	},
}

/// What a drawer says about a whole send's target.
enum Walk {
	/// Named people: one transaction, no fanout.
	Named(usize),
	/// The topic index's subscribers.
	Topics,
	/// The person registry.
	Registry,
	/// The person registry, leaving out who a condition matches.
	AllBut,
	/// A condition the parser refuses.
	Refused(String),
	/// No audience yet.
	Nobody,
}

impl Walk {
	fn of(target: Option<&SendTarget>) -> Self {
		match target {
			None => Self::Nobody,
			Some(SendTarget::Recipients(people)) => Self::Named(people.len()),
			Some(SendTarget::Topic(_)) => Self::Topics,
			Some(SendTarget::Everyone) => Self::Registry,

			Some(SendTarget::EveryoneExcept(text)) => match Condition::parse(text) {
				Ok(_) => Self::AllBut,
				Err(error) => Self::Refused(error.to_string()),
			},

			Some(SendTarget::Condition(text)) => match Condition::parse(text) {
				Ok(condition) if condition.topic_anchored() => Self::Topics,
				Ok(_) => Self::Registry,
				Err(error) => Self::Refused(error.to_string()),
			},
		}
	}

	/// `walks the topic index`.
	fn short(&self) -> String {
		match self {
			Self::Named(_) => "no fanout".to_owned(),
			Self::Topics => "walks the topic index".to_owned(),
			Self::Registry | Self::AllBut => "walks the person registry".to_owned(),
			Self::Refused(_) => "refused by the parser".to_owned(),
			Self::Nobody => "no audience yet".to_owned(),
		}
	}
}

/// Code lines for a station.
fn code(lines: Vec<String>) -> Body {
	Body::Code(
		lines.into_iter().map(Line::plain).collect(),
		"Rust".to_owned(),
	)
}

/// Whether the bench is a draft's.
fn drafting(bench: &Bench<'_>) -> bool {
	matches!(bench.deliver, Deliver::Launch { .. })
}

/// The drawer for `bench`.
#[must_use]
pub fn drawer(bench: &Bench<'_>) -> Drawer {
	Drawer {
		id: DRAWER.to_owned(),

		title: if drafting(bench) {
			"This draft, as the send it makes".to_owned()
		} else {
			"This send, as it was made".to_owned()
		},

		stations: vec![
			write(bench),
			address(bench),
			check(bench),
			fan_out(bench),
			deliver(bench),
		],
	}
}

fn write(bench: &Bench<'_>) -> Station {
	let (source, why) = if drafting(bench) {
		(
			"SendSpec, as saved",
			"The message as the admin's server saved it, in Rust: what launching sends. Every \
			 field is written, `options` too, and one the composer doesn't show is kept as it is.",
		)
	} else {
		(
			"SendSpec, as stored",
			"The message the service stored for this send, in Rust, every field written.",
		)
	};

	Station::new(
		"Write",
		source,
		why,
		code(send_code::spec_lines(bench.spec)),
	)
}

fn address(bench: &Bench<'_>) -> Station {
	let walk = Walk::of(bench.target);

	let why = match &walk {
		Walk::Named(count) => {
			format!(
				"{} named: one transaction writes every row and answers at once, with no fanout.",
				people(*count as u64)
			)
		}
		Walk::Topics => {
			"Nobody without one of its topics can match, so the fanout walks the topic index: the \
			 subscribers of those topics, as it reaches them."
				.to_owned()
		}
		Walk::Registry => {
			"Someone with no topic can match, so the fanout walks the whole person registry: \
			 everyone the service knows through an attribute, a topic, a preference or a device."
				.to_owned()
		}
		Walk::AllBut => {
			"Everyone except who the condition matches: the fanout walks the whole person \
			 registry and leaves out each person `!(condition)` doesn't hold for. A device \
			 detail leaves out devices, not people. It is a broadcast whatever it counts to."
				.to_owned()
		}
		Walk::Refused(error) => format!("The condition parser refuses it: {error}."),
		Walk::Nobody => String::new(),
	};

	match bench.target {
		Some(target) => Station::new(
			"Address",
			"SendTarget",
			why,
			code(send_code::target_lines(target)),
		),
		None => Station::new(
			"Address",
			"SendTarget",
			"Who it goes to.",
			Body::Missing(if drafting(bench) {
				"No audience yet: choose who it goes to in card 2.".to_owned()
			} else {
				"The service's report keeps how many people a send named, not who.".to_owned()
			}),
		),
	}
}

/// What `check_send` and the providers' measures say.
fn checks(bench: &Bench<'_>) -> Vec<(Tone, String)> {
	let mut checks = Vec::new();

	match leptoskit_notifications::check_spec(bench.spec) {
		Ok(()) => {
			checks.push((
				Tone::Good,
				"`check_spec`: the message holds together".to_owned(),
			));
		}
		Err(why) => checks.push((Tone::Bad, format!("`check_spec`: {why}"))),
	}

	match bench.target {
		None => checks.push((Tone::Warn, "`check_target`: no audience yet".to_owned())),

		Some(target) => match leptoskit_notifications::check_target(target) {
			Ok(()) => {
				checks.push((Tone::Good, "`check_target`: the audience is one".to_owned()));
			}
			Err(why) => checks.push((Tone::Bad, format!("`check_target`: {why}"))),
		},
	}

	if let Some(proofs) = bench.proofs {
		if let Some(why) = &proofs.unmeasured {
			checks.push((
				Tone::Info,
				format!("`preview_push`: not measured yet: {why}"),
			));
		}

		for meter in &proofs.meters {
			let name = meter.provider.name();
			let bytes = format!(
				"{} of {} bytes",
				thousands(u64::from(meter.bytes)),
				thousands(u64::from(meter.limit))
			);
			checks.push(
				match (&meter.skipped, meter.fits, meter.trimmed.is_empty()) {
					(Some(why), ..) => (Tone::Info, format!("{name}: not sent: {why}")),
					(None, false, _) => (
						Tone::Bad,
						format!("{name}: {bytes}, too big even trimmed: nothing goes to it"),
					),
					(None, true, false) => (
						Tone::Warn,
						format!(
							"{name}: {bytes}, once {} trimmed",
							meter.trimmed.join(", then ")
						),
					),
					(None, true, true) => (Tone::Good, format!("{name}: {bytes}")),
				},
			);
		}
	}

	match bench.counts {
		Counts::Estimated(Estimate::Counted(reach)) => {
			let mut said = format!("`validate_only`: {}", reach.people.to_lowercase());

			if let Some(after) = &reach.after_opt_outs {
				said = format!("{said}, {after}");
			}

			checks.push((Tone::Info, said));
		}
		Counts::Estimated(Estimate::Uncounted(why)) => {
			checks.push((Tone::Info, format!("Not counted: {why}")));
		}
		Counts::Uncounted(why) => checks.push((Tone::Info, format!("Not counted: {why}"))),
		Counts::Sent(sent) => {
			let steps: Vec<String> = sent
				.people
				.iter()
				.map(|step| format!("{} {}", step.name.to_lowercase(), thousands(step.count)))
				.collect();

			if !steps.is_empty() {
				checks.push((Tone::Info, format!("Counted: {}", steps.join(" · "))));
			}
		}
	}

	checks
}

fn check(bench: &Bench<'_>) -> Station {
	Station::new(
		"Check",
		"check_send, preview_push, validate_only",
		"What the service checks before it writes anything (the admin checks the same first), \
		 what each provider is sent against its limit, and the audience a dry run counts.",
		Body::Checks(checks(bench)),
	)
}

/// How many people the fanout will walk, when it is known.
fn matched(counts: Counts<'_>) -> Option<u64> {
	match counts {
		Counts::Estimated(Estimate::Counted(reach)) => Some(u64::from(reach.matched)),
		Counts::Sent(sent) => sent.people.first().map(|step| step.count),
		_ => None,
	}
}

/// `1 batch`, `3 batches`: how many `fanout_send` batches `people` take.
fn batches(people: u64) -> String {
	let batches = people.div_ceil(FANOUT_BATCH as u64);

	if batches == 0 {
		"no batches".to_owned()
	} else if batches == 1 {
		"1 batch".to_owned()
	} else {
		format!("{} batches", thousands(batches))
	}
}

fn fan_out(bench: &Bench<'_>) -> Station {
	let walk = Walk::of(bench.target);
	let mut items = Vec::new();

	if let Walk::Named(count) = walk {
		items.push((
			Tone::Info,
			format!(
				"One `notification_sends` row keyed `{}`, and a row for each of {}, in one \
				 transaction",
				bench.key,
				people(count as u64)
			),
		));
	} else {
		items.push((
			Tone::Info,
			format!("One `notification_sends` row keyed `{}`", bench.key),
		));

		match (matched(bench.counts), bench.counts) {
			(_, Counts::Sent(sent)) => {
				items.push((
					Tone::Info,
					format!(
						"`fanout_send`: {}. {}",
						sent.fanout.text, sent.fanout.detail
					),
				));
			}
			(Some(0), _) => {
				items.push((
					Tone::Info,
					"No `fanout_send` batches: nobody to reach yet".to_owned(),
				));
			}
			(Some(people), _) => {
				let about = if drafting(bench) { "About " } else { "" };
				items.push((
					Tone::Info,
					format!(
						"{about}{} of `fanout_send`, up to {FANOUT_BATCH} people each",
						batches(people)
					),
				));
			}
			(None, _) => {
				items.push((
					Tone::Info,
					format!("`fanout_send` batches of up to {FANOUT_BATCH} people, once counted"),
				));
			}
		}
	}

	match bench.counts {
		Counts::Estimated(Estimate::Counted(reach)) => {
			if let Some(devices) = &reach.devices {
				items.push((Tone::Info, format!("Push: {}", devices.to_lowercase())));
			}

			for (platform, count) in &reach.platforms {
				items.push((
					Tone::Info,
					format!("{platform}: {count} people with a device"),
				));
			}
		}
		Counts::Sent(sent) => {
			for platform in &sent.devices {
				let states: Vec<&str> = platform
					.states
					.iter()
					.map(|(_, word)| word.as_str())
					.collect();
				items.push((
					Tone::Info,
					format!("{}: {}", platform.name, states.join(" · ")),
				));
			}
		}
		_ => {}
	}

	items.push((
		Tone::Info,
		if bench.spec.expires_at.is_some() {
			"A `wake_send` job when it shows, and another when it expires".to_owned()
		} else {
			"A `wake_send` job when it shows".to_owned()
		},
	));

	Station::new(
		"Fan out",
		"sends, fanout_send, wake_send",
		match walk {
			Walk::Named(_) => {
				"Named people need no fanout: the send and every row are written together."
			}
			_ => {
				"The send records one `notification_sends` row, then `fanout_send` walks the \
				 audience in batches, each batch's inbox rows and pushes in one transaction."
			}
		},
		Body::Checks(items),
	)
}

/// The launch, as the Rust the admin's server runs as the app.
fn launch_lines(id: &str, revision: u32, by: &str, everyone: bool) -> Vec<String> {
	vec![
		"call_as_app(leptoskit_notifications::campaign::LaunchCampaign {".to_owned(),
		format!(
			"    id: {}.parse().expect(\"a campaign's id\"),",
			send_code::string(id)
		),
		format!("    revision: {revision},"),
		format!("    by: {}.into(),", send_code::string(by)),
		format!("    broadcast: {everyone},"),
		"})".to_owned(),
		".await?".to_owned(),
	]
}

fn deliver(bench: &Bench<'_>) -> Station {
	match bench.deliver {
		Deliver::Launch {
			id,
			revision,
			by,
			when,
		} => {
			let everyone = bench.target.is_some_and(SendTarget::is_broadcast);
			Station::new(
				"Deliver",
				"launch_campaign",
				format!(
					"{when}. Launching sends revision {revision} once, as `Send` keyed `{}`: a \
					 double press or a retry sends nothing more, and saving again makes a new \
					 revision.",
					bench.key
				),
				code(launch_lines(id, revision, by, everyone)),
			)
		}
		Deliver::Sent { when } => {
			let why = format!("{when}. The send as the app's server would make it again.");

			match bench.target {
				Some(target) => {
					let text = send_code::send(bench.key, bench.spec, target, false);
					Station::new(
						"Deliver",
						"Send",
						why,
						code(text.lines().map(str::to_owned).collect()),
					)
				}
				None => Station::new(
					"Deliver",
					"Send",
					why,
					Body::Missing(
						"The service's report doesn't keep who a send to named people \
							 reached, so the call can't be written whole."
							.to_owned(),
					),
				),
			}
		}
	}
}

/// How many options a spec sets.
fn options_set(spec: &SendSpec) -> usize {
	let options = &spec.options;
	[
		options.is_data(),
		options.priority.is_some(),
		options.image.is_some(),
		options.sound.is_some(),
		options.badge.is_some(),
		options.link.is_some(),
		options.collapse_key.is_some(),
		options.push_ttl.is_some(),
		options.android.is_some(),
		options.apple.is_some(),
		options.web.is_some(),
	]
	.into_iter()
	.filter(|set| *set)
	.count()
}

/// The Workings in five lines, one per station, as the review card shows
/// them: `(station, line)`.
#[must_use]
pub fn summary(bench: &Bench<'_>) -> Vec<(&'static str, String)> {
	let spec = bench.spec;
	let title = if spec.title.trim().is_empty() {
		"no title yet".to_owned()
	} else {
		format!("“{}”", spec.title)
	};

	let options = match options_set(spec) {
		0 => "no options".to_owned(),
		1 => "1 option".to_owned(),
		count => format!("{count} options"),
	};
	let category = if spec.category.trim().is_empty() {
		"no category".to_owned()
	} else {
		format!("`{}`", spec.category)
	};

	let walk = Walk::of(bench.target);

	let address = match bench.target {
		None => "no audience yet".to_owned(),
		Some(SendTarget::Recipients(people)) => {
			format!(
				"{} named · {}",
				self::people(people.len() as u64),
				walk.short()
			)
		}
		Some(SendTarget::Topic(topic)) => format!("topic `{topic}` · {}", walk.short()),
		Some(SendTarget::Condition(_)) => format!("a condition · {}", walk.short()),
		Some(SendTarget::Everyone) => format!("everyone · {}", walk.short()),
		Some(SendTarget::EveryoneExcept(_)) => {
			format!("everyone except a condition · {}", walk.short())
		}
	};

	let checks = checks(bench);
	let problems = checks.iter().filter(|(tone, _)| *tone == Tone::Bad).count();

	let mut check = match problems {
		0 if bench.target.is_some() => "passes `check_send`".to_owned(),
		0 => "the message passes `check_spec`".to_owned(),
		1 => "1 problem".to_owned(),
		count => format!("{count} problems"),
	};

	if let Counts::Estimated(Estimate::Counted(reach)) = bench.counts {
		check = format!("{check} · {}", reach.people.to_lowercase());
	}

	let fan_out = match (&walk, matched(bench.counts)) {
		(Walk::Named(_), _) => "1 `notification_sends` row · one transaction".to_owned(),
		(_, Some(people)) => format!("1 `notification_sends` row · {}", batches(people)),
		(_, None) => "1 `notification_sends` row · batches once counted".to_owned(),
	};

	let deliver = match bench.deliver {
		Deliver::Launch { when, revision, .. } => {
			format!("{} · revision {revision}, sent once", when.to_lowercase())
		}
		Deliver::Sent { when } => when.to_lowercase(),
	};

	vec![
		("Write", format!("{category} · {title} · {options}")),
		("Address", address),
		("Check", check),
		("Fan out", fan_out),
		("Deliver", deliver),
	]
}

/// When `spec` goes, in words, from the schedule the service holds:
/// `Goes now`, `Shows Thu 14 Jan 2027 at 09:00 UTC; expires …`.
#[must_use]
pub fn when_of(spec: &SendSpec) -> String {
	let wall =
		|at: &chrono::DateTime<chrono::Utc>| at.format("%a %-d %b %Y at %H:%M UTC").to_string();

	let shows = match (&spec.visible_at, &spec.local_time) {
		(Some(at), _) => format!("Shows {}", wall(at)),
		(None, Some(local)) => {
			format!(
				"Shows at {} on each person's own clock",
				local.at.replacen('T', " at ", 1)
			)
		}
		(None, None) => "Goes now".to_owned(),
	};

	match &spec.expires_at {
		Some(at) => format!("{shows}; expires {}", wall(at)),
		None => shows,
	}
}

/// A draft in the composer: what its Workings, its review's five lines and
/// its **Copy as Rust** are drawn from.
#[derive(Clone, Copy, Debug)]
pub struct Composing<'a> {
	/// The campaign's id.
	pub id: &'a str,
	/// The revision the admin's server last saved.
	pub revision: u32,
	/// Who launching records: the signed-in admin.
	pub by: &'a str,
	/// The draft as saved.
	pub held: &'a Held,
	pub proofs: &'a Proofs,
	pub estimate: &'a Estimate,
}

impl Composing<'_> {
	/// The key launching this revision sends under.
	#[must_use]
	pub fn key(&self) -> String {
		self.id
			.parse::<uuid::Uuid>()
			.map(|id| leptoskit_notifications::campaign::launch_key(id, self.revision))
			.unwrap_or_default()
	}

	/// Draws with the draft's [`Bench`].
	fn with<R>(&self, draw: impl FnOnce(&Bench<'_>) -> R) -> R {
		let key = self.key();
		let when = when_of(&self.held.spec);

		draw(&Bench {
			key: &key,
			spec: &self.held.spec,
			target: self.held.target.as_ref(),
			proofs: Some(self.proofs),
			counts: Counts::Estimated(self.estimate),
			deliver: Deliver::Launch {
				id: self.id,
				revision: self.revision,
				by: self.by,
				when: &when,
			},
		})
	}

	/// The draft's Workings drawer.
	#[must_use]
	pub fn drawer(&self) -> Drawer {
		self.with(drawer)
	}

	/// Its Workings in five lines.
	#[must_use]
	pub fn summary(&self) -> Vec<(&'static str, String)> {
		self.with(summary)
	}

	/// **Copy as Rust**: the `Send` launching makes, once it has an
	/// audience.
	#[must_use]
	pub fn rust(&self) -> Option<String> {
		let target = self.held.target.as_ref()?;
		Some(send_code::send(&self.key(), &self.held.spec, target, false))
	}
}

/// `1 person`, `3 people`.
fn people(count: u64) -> String {
	if count == 1 {
		"1 person".to_owned()
	} else {
		format!("{} people", thousands(count))
	}
}

/// `48,213`.
fn thousands(value: u64) -> String {
	crate::analytics::format::thousands(value)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::model::notifications::Meter;
	use crate::model::notifications::Provider;
	use crate::model::notifications::Reach;

	fn spec() -> SendSpec {
		SendSpec {
			category: "news".into(),
			title: "Half price today".into(),
			body: "Everything in the shop.".into(),
			..SendSpec::default()
		}
	}

	fn reach(matched: u32) -> Estimate {
		Estimate::Counted(Reach {
			people: format!("About {matched} people"),
			matched,
			after_opt_outs: Some(format!("{matched} after opt-outs from news")),
			devices: None,
			platforms: vec![
				("iOS and macOS".to_owned(), "700".to_owned()),
				("Android".to_owned(), "500".to_owned()),
			],
			exact: true,
			broadcast: None,
		})
	}

	fn proofs() -> Proofs {
		Proofs {
			meters: vec![
				Meter {
					provider: Provider::Apns,
					bytes: 312,
					limit: 4_096,
					trimmed: Vec::new(),
					fits: true,
					skipped: None,
				},
				Meter {
					provider: Provider::Fcm,
					bytes: 4_000,
					limit: 4_096,
					trimmed: vec!["data".to_owned()],
					fits: true,
					skipped: None,
				},
			],
			unmeasured: None,
		}
	}

	fn bench<'a>(
		spec: &'a SendSpec,
		target: Option<&'a SendTarget>,
		estimate: &'a Estimate,
		proofs: &'a Proofs,
	) -> Bench<'a> {
		Bench {
			key: "campaign:7d0c6f0e-4b8a-4e8e-9d55-0b5d1f2b9c11:r3",
			spec,
			target,
			proofs: Some(proofs),
			counts: Counts::Estimated(estimate),
			deliver: Deliver::Launch {
				id: "7d0c6f0e-4b8a-4e8e-9d55-0b5d1f2b9c11",
				revision: 3,
				by: "ada@example.com",
				when: "Now",
			},
		}
	}

	fn code_of(station: &Station) -> Vec<String> {
		station.lines().map(|line| line.text.clone()).collect()
	}

	fn checks_of(station: &Station) -> Vec<(Tone, String)> {
		match &station.body {
			Body::Checks(items) => items.clone(),
			body => panic!("{}: not a checklist: {body:?}", station.name),
		}
	}

	#[test]
	fn the_drawer_has_five_stations_with_the_drafts_own_values() {
		let spec = spec();
		let target = SendTarget::Topic("news".into());
		let estimate = reach(1_201);
		let proofs = proofs();
		let drawer = drawer(&bench(&spec, Some(&target), &estimate, &proofs));

		assert_eq!(drawer.id, DRAWER);
		let names: Vec<&str> = drawer
			.stations
			.iter()
			.map(|station| station.name.as_str())
			.collect();
		assert_eq!(names, STATIONS);

		// Write is the spec, written by the generator.
		assert_eq!(code_of(&drawer.stations[0]), send_code::spec_lines(&spec));
		assert_eq!(drawer.stations[0].body, code(send_code::spec_lines(&spec)));

		// Address is the target, and the index its fanout walks.
		assert_eq!(
			code_of(&drawer.stations[1]),
			send_code::target_lines(&target)
		);
		assert!(drawer.stations[1].why.contains("topic index"));

		// Check: the shared checks, each provider's bytes, and the count.
		let checks = checks_of(&drawer.stations[2]);
		assert!(checks.contains(&(
			Tone::Good,
			"`check_spec`: the message holds together".to_owned()
		)));
		assert!(checks.contains(&(Tone::Good, "APNs: 312 of 4,096 bytes".to_owned())));
		assert!(checks.contains(&(
			Tone::Warn,
			"FCM: 4,000 of 4,096 bytes, once data trimmed".to_owned()
		)));
		assert!(checks.contains(&(
			Tone::Info,
			"`validate_only`: about 1201 people, 1201 after opt-outs from news".to_owned()
		)));

		// Fan out: ⌈1,201 / 500⌉ batches, and each platform.
		let fan_out = checks_of(&drawer.stations[3]);
		assert!(
			fan_out.contains(&(
				Tone::Info,
				"About 3 batches of `fanout_send`, up to 500 people each".to_owned()
			)),
			"{fan_out:?}"
		);
		assert!(fan_out.contains(&(Tone::Info, "Android: 500 people with a device".to_owned())));

		// Deliver: the launch, as the app makes it.
		let deliver = code_of(&drawer.stations[4]);
		assert!(
			deliver.contains(&"    revision: 3,".to_owned()),
			"{deliver:?}"
		);
		assert!(deliver.contains(&"    by: \"ada@example.com\".into(),".to_owned()));
		assert!(deliver.contains(&"    broadcast: false,".to_owned()));
		assert!(drawer.stations[4].why.contains("campaign:7d0c6f0e"));
	}

	#[test]
	fn the_address_says_which_index_the_fanout_walks() {
		let spec = spec();
		let estimate = Estimate::Uncounted("Pick one.".to_owned());
		let proofs = Proofs::default();
		let why = |target: Option<&SendTarget>| {
			drawer(&bench(&spec, target, &estimate, &proofs)).stations[1]
				.why
				.clone()
		};

		assert!(
			why(Some(&SendTarget::Condition(
				"'news' in topics && user.plan == 'pro'".into()
			)))
			.contains("topic index")
		);
		assert!(
			why(Some(&SendTarget::Condition("user.plan == 'pro'".into()))).contains("registry")
		);
		assert!(why(Some(&SendTarget::Everyone)).contains("registry"));
		assert!(why(Some(&SendTarget::Recipients(vec![uuid::Uuid::nil()]))).contains("no fanout"));
		assert!(why(Some(&SendTarget::Condition("user.plan ==".into()))).contains("refuses"));

		let none = drawer(&bench(&spec, None, &estimate, &proofs));
		assert_eq!(
			none.stations[1].body,
			Body::Missing("No audience yet: choose who it goes to in card 2.".to_owned())
		);
	}

	#[test]
	fn a_problem_is_checked_and_everyone_is_a_broadcast() {
		let mut spec = spec();
		spec.title = String::new();
		let estimate = Estimate::Uncounted("Not yet.".to_owned());
		let proofs = Proofs::default();
		let everyone = SendTarget::Everyone;
		let bench = bench(&spec, Some(&everyone), &estimate, &proofs);
		let drawer = drawer(&bench);

		assert!(checks_of(&drawer.stations[2]).iter().any(|(tone, said)| {
			*tone == Tone::Bad && said.starts_with("`check_spec`: a title")
		}));
		assert!(code_of(&drawer.stations[4]).contains(&"    broadcast: true,".to_owned()));
		assert_eq!(summary(&bench)[2], ("Check", "1 problem".to_owned()));
	}

	#[test]
	fn everyone_except_walks_the_registry_and_is_a_broadcast() {
		let spec = spec();
		let estimate = reach(3);
		let proofs = proofs();
		let target = SendTarget::EveryoneExcept("user.plan == 'pro'".into());
		let bench = bench(&spec, Some(&target), &estimate, &proofs);
		let drawer = drawer(&bench);

		assert_eq!(
			code_of(&drawer.stations[1]),
			vec![
				"leptoskit_notifications::SendTarget::EveryoneExcept(\"user.plan == 'pro'\".into())"
					.to_owned()
			]
		);
		let why = &drawer.stations[1].why;
		assert!(why.contains("person registry"), "{why}");
		assert!(why.contains("leaves out"), "{why}");
		assert!(code_of(&drawer.stations[4]).contains(&"    broadcast: true,".to_owned()));
		assert_eq!(
			summary(&bench)[1],
			(
				"Address",
				"everyone except a condition · walks the person registry".to_owned()
			)
		);

		// A condition the parser refuses is said, as for a condition.
		let refused = SendTarget::EveryoneExcept("user.plan ==".into());
		let drawer = super::drawer(&self::bench(&spec, Some(&refused), &estimate, &proofs));
		assert!(drawer.stations[1].why.contains("refuses"), "{drawer:?}");
	}

	#[test]
	fn the_summary_is_one_line_per_station() {
		let mut spec = spec();
		spec.options.priority = Some(leptoskit_notifications::SendPriority::High);
		spec.options.link = Some("/shop".into());
		let target = SendTarget::Topic("news".into());
		let estimate = reach(1_201);
		let proofs = proofs();

		assert_eq!(
			summary(&bench(&spec, Some(&target), &estimate, &proofs)),
			vec![
				(
					"Write",
					"`news` · “Half price today” · 2 options".to_owned()
				),
				("Address", "topic `news` · walks the topic index".to_owned()),
				(
					"Check",
					"passes `check_send` · about 1201 people".to_owned()
				),
				(
					"Fan out",
					"1 `notification_sends` row · 3 batches".to_owned()
				),
				("Deliver", "now · revision 3, sent once".to_owned()),
			]
		);

		// Nobody to reach is no batches, not one.
		let empty = reach(0);
		let lines = summary(&bench(&spec, Some(&target), &empty, &proofs));
		assert_eq!(
			lines[3],
			(
				"Fan out",
				"1 `notification_sends` row · no batches".to_owned()
			)
		);

		let nobody = Estimate::Uncounted("Choose who.".to_owned());
		let lines = summary(&bench(&spec, None, &nobody, &proofs));
		assert_eq!(lines[1], ("Address", "no audience yet".to_owned()));
		assert_eq!(
			lines[3],
			(
				"Fan out",
				"1 `notification_sends` row · batches once counted".to_owned()
			)
		);
	}

	#[test]
	fn a_sends_deliver_station_is_the_call_that_made_it() {
		let spec = spec();
		let target = SendTarget::Topic("news".into());
		let bench = Bench {
			key: "game-42-final",
			spec: &spec,
			target: Some(&target),
			proofs: None,
			counts: Counts::Uncounted("Its counts were pruned."),
			deliver: Deliver::Sent {
				when: "Sent 2 h ago",
			},
		};
		let drawer = drawer(&bench);

		assert_eq!(
			code_of(&drawer.stations[4]).join("\n"),
			send_code::send("game-42-final", &spec, &target, false)
		);
		assert_eq!(drawer.stations[0].source, "SendSpec, as stored");

		// Without the target, the call isn't written half.
		let unnamed = Bench {
			target: None,
			..bench
		};
		assert!(matches!(
			super::drawer(&unnamed).stations[4].body,
			Body::Missing(_)
		));
	}
}
