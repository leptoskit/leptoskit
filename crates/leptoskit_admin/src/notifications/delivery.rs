//! When a draft goes, on the admin's server: the delivery card's time on a
//! wall, in an IANA time zone, turned into the service's schedule, and the
//! service's schedule shown back on a wall.
//!
//! The page holds wall-clock text, `2026-12-24T09:00`, as a browser's own
//! picker writes it, and a zone's name. Only the admin's server turns them
//! into instants, with the same time zone data the notifications service
//! carries, so the page needs none.

use chrono::DateTime;
use chrono::Utc;
use leptoskit_admin_pages::model::notifications::DeliveryFields;
use leptoskit_admin_pages::model::notifications::When;
use leptoskit_notifications::LocalTime;
use leptoskit_notifications::SendSpec;

/// The cookie the composer keeps the admin's chosen time zone in, so the
/// next page shows a schedule on their wall.
pub(crate) const COOKIE: &str = "admin_zone";

/// The zone a schedule is shown in when the admin hasn't chosen one.
pub(crate) const DEFAULT_ZONE: &str = "UTC";

/// The shape of a time on the wall, as a browser's date-time field writes
/// it.
const WALL: &str = "%Y-%m-%dT%H:%M";

/// Every IANA time zone the admin knows, in order.
pub(crate) fn zones() -> Vec<String> {
	let mut zones: Vec<String> = jiff::tz::db()
		.available()
		.map(|name| name.as_str().to_owned())
		.filter(|name| !name.starts_with("posix/") && !name.starts_with("right/"))
		.collect();
	zones.sort();
	zones.dedup();
	zones
}

/// The time zone `name` names.
fn zone(name: &str) -> Result<jiff::tz::TimeZone, String> {
	let name = name.trim();

	if name.is_empty() {
		return Err("choose a time zone".to_owned());
	}

	jiff::tz::TimeZone::get(name)
		.map_err(|_| format!("`{name}` isn't a time zone: choose one from the list"))
}

/// The admin's zone from the composer's cookie, when it names one.
pub(crate) fn chosen_zone(headers: &axum::http::HeaderMap) -> Option<String> {
	headers
		.get_all(axum::http::header::COOKIE)
		.iter()
		.filter_map(|value| value.to_str().ok())
		.flat_map(|cookies| cookies.split(';'))
		.filter_map(|cookie| cookie.trim().split_once('='))
		.find(|(name, _)| *name == COOKIE)
		.map(|(_, value)| value.replace("%2F", "/").replace("%2f", "/"))
		.filter(|name| zone(name).is_ok())
}

/// The time on the wall `text` names.
fn wall(text: &str) -> Result<jiff::civil::DateTime, String> {
	let text = text.trim();

	if text.is_empty() {
		return Err("choose a date and a time".to_owned());
	}

	jiff::civil::DateTime::strptime(WALL, text)
		.map_err(|_| format!("`{text}` isn't a date and time on the wall, like 2026-12-24T09:00"))
}

/// The instant `wall` is in `zone`. A time the clocks skip is taken as
/// the moment after the gap, and one they repeat as the first time.
fn instant(
	wall: jiff::civil::DateTime,
	zone: &jiff::tz::TimeZone,
) -> Result<DateTime<Utc>, String> {
	let zoned = zone
		.to_ambiguous_zoned(wall)
		.compatible()
		.map_err(|error| error.to_string())?;

	DateTime::from_timestamp(zoned.timestamp().as_second(), 0)
		.ok_or_else(|| "that time is out of range".to_owned())
}

/// `at` on the wall of `zone`, as the delivery card's field holds it.
fn wall_of(at: DateTime<Utc>, zone: &jiff::tz::TimeZone) -> String {
	jiff::Timestamp::from_second(at.timestamp())
		.map(|stamp| stamp.to_zoned(zone.clone()).strftime(WALL).to_string())
		.unwrap_or_default()
}

/// `Thu 14 Jan 2027 at 09:00`, from a time on the wall.
fn spoken(wall: jiff::civil::DateTime) -> String {
	wall.strftime("%a %-d %b %Y at %H:%M").to_string()
}

/// `Thu 14 Jan 2027 at 09:00 (Europe/London)`.
fn spoken_in(at: DateTime<Utc>, zone_name: &str) -> String {
	let Ok(zone) = zone(zone_name) else {
		return at.to_rfc3339();
	};

	match wall(&wall_of(at, &zone)) {
		Ok(wall) => format!("{} ({zone_name})", spoken(wall)),
		Err(_) => at.to_rfc3339(),
	}
}

/// Writes `fields` into `spec` as the service's schedule, judged at `now`.
///
/// # Errors
///
/// Why it isn't a schedule, for a person: a zone or a time that isn't one,
/// a time that has passed, or an expiry that doesn't come after it shows.
pub(crate) fn schedule(
	fields: &DeliveryFields,
	spec: &mut SendSpec,
	now: DateTime<Utc>,
) -> Result<(), String> {
	let mut shows = now;
	let mut written = spec.clone();

	match fields.when {
		When::Now => {
			written.visible_at = None;
			written.local_time = None;
		}
		When::At => {
			let zone = zone(&fields.zone)?;
			let wall = wall(&fields.at)?;
			let at = instant(wall, &zone)?;

			if at <= now {
				return Err(format!(
					"{} in {} has passed: choose a new time, or send it now",
					spoken(wall),
					fields.zone.trim()
				));
			}

			written.visible_at = Some(at);
			written.local_time = None;
			shows = at;
		}
		When::Local => {
			let name = fields.zone.trim();
			zone(name)?;
			let wall = wall(&fields.at)?;
			let local = LocalTime {
				at: wall.strftime(WALL).to_string(),
				default_time_zone: Some(name.to_owned()),
			};

			// Someone whose nine o'clock has passed gets it at once; only a
			// time that has passed on every wall is refused.
			if local.latest()? <= now {
				return Err(format!(
					"{} has passed in every time zone: choose a new time, or send it now",
					spoken(wall)
				));
			}

			written.visible_at = None;
			written.local_time = Some(local.clone());
			shows = local.earliest()?.max(now);
		}
	}

	written.expires_at = if fields.expires.trim().is_empty() {
		None
	} else {
		let zone = zone(&fields.zone)?;
		let wall = wall(&fields.expires)?;
		let expires = instant(wall, &zone)?;

		if expires <= shows {
			return Err(format!(
				"it expires {} in {}, and an expiry must come after it shows",
				spoken(wall),
				fields.zone.trim()
			));
		}

		Some(expires)
	};

	*spec = written;
	Ok(())
}

/// What the delivery card holds for `spec`, on the wall of `zone_name`,
/// or of the zone a local time names.
pub(crate) fn fields_of(spec: &SendSpec, zone_name: &str) -> DeliveryFields {
	let shown = |at: Option<DateTime<Utc>>, zone_name: &str| {
		match (at, zone(zone_name)) {
			(Some(at), Ok(zone)) => wall_of(at, &zone),
			_ => String::new(),
		}
	};

	if let Some(local) = &spec.local_time {
		let zone_name = local.default_zone().to_owned();

		return DeliveryFields {
			when: When::Local,
			at: local.at.chars().take(16).collect(),
			expires: shown(spec.expires_at, &zone_name),
			zone: zone_name,
		};
	}

	DeliveryFields {
		when: if spec.visible_at.is_some() {
			When::At
		} else {
			When::Now
		},
		at: shown(spec.visible_at, zone_name),
		zone: zone_name.to_owned(),
		expires: shown(spec.expires_at, zone_name),
	}
}

/// When `spec` goes, in words, on the wall of `zone_name`.
pub(crate) fn words(spec: &SendSpec, zone_name: &str) -> String {
	let goes = match (&spec.local_time, spec.visible_at) {
		(Some(local), _) => {
			match wall(&local.at.chars().take(16).collect::<String>()) {
				Ok(wall) => {
					format!(
						"{} on each person's own clock ({} for people with no time zone)",
						spoken(wall),
						local.default_zone()
					)
				}
				Err(_) => local.at.clone(),
			}
		}
		(None, Some(at)) => spoken_in(at, zone_name),
		(None, None) => "Now".to_owned(),
	};

	match spec.expires_at {
		Some(expires) => format!("{goes}, until {}", spoken_in(expires, zone_name)),
		None => goes,
	}
}

/// Why `spec`'s schedule can't be sent at `now`: the time it names has
/// passed.
pub(crate) fn passed(spec: &SendSpec, zone_name: &str, now: DateTime<Utc>) -> Option<String> {
	if let Some(local) = &spec.local_time {
		let latest = local.latest().ok()?;

		return (latest <= now).then(|| {
			format!(
				"{} has passed in every time zone: choose a new time, or send it now.",
				words(
					&SendSpec {
						local_time: Some(local.clone()),
						..SendSpec::default()
					},
					zone_name
				)
			)
		});
	}

	let at = spec.visible_at?;

	(at <= now).then(|| {
		format!(
			"{} has passed: choose a new time, or send it now.",
			spoken_in(at, zone_name)
		)
	})
}

/// Now, on the wall of `zone_name`: the earliest time the picker offers.
pub(crate) fn now_in(zone_name: &str, now: DateTime<Utc>) -> String {
	zone(zone_name)
		.map(|zone| wall_of(now, &zone))
		.unwrap_or_default()
}

#[cfg(test)]
mod tests {
	use chrono::TimeZone as _;

	use super::*;

	fn fields(when: When, at: &str, zone: &str, expires: &str) -> DeliveryFields {
		DeliveryFields {
			when,
			at: at.to_owned(),
			zone: zone.to_owned(),
			expires: expires.to_owned(),
		}
	}

	fn now() -> DateTime<Utc> {
		Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap()
	}

	#[test]
	fn a_time_on_a_wall_is_the_instant_it_names_there_and_reads_back() {
		let mut spec = SendSpec::default();
		let at = fields(
			When::At,
			"2026-12-24T09:00",
			"America/New_York",
			"2026-12-25T09:00",
		);
		schedule(&at, &mut spec, now()).unwrap();
		assert_eq!(
			spec.visible_at,
			Some(Utc.with_ymd_and_hms(2026, 12, 24, 14, 0, 0).unwrap())
		);
		assert_eq!(fields_of(&spec, "America/New_York"), at);
		assert_eq!(
			words(&spec, "America/New_York"),
			"Thu 24 Dec 2026 at 09:00 (America/New_York), until Fri 25 Dec 2026 at 09:00 \
			 (America/New_York)"
		);
		// The same instant on another wall.
		assert_eq!(fields_of(&spec, "Europe/London").at, "2026-12-24T14:00");

		// A summer time in London is an hour ahead of UTC.
		schedule(
			&fields(When::At, "2027-07-01T09:00", "Europe/London", ""),
			&mut spec,
			now(),
		)
		.unwrap();
		assert_eq!(
			spec.visible_at,
			Some(Utc.with_ymd_and_hms(2027, 7, 1, 8, 0, 0).unwrap())
		);
		assert_eq!(spec.expires_at, None);

		// A time the clocks skip is the moment after the gap.
		schedule(
			&fields(When::At, "2027-03-28T01:30", "Europe/London", ""),
			&mut spec,
			now(),
		)
		.unwrap();
		assert_eq!(
			spec.visible_at,
			Some(Utc.with_ymd_and_hms(2027, 3, 28, 1, 30, 0).unwrap())
		);
	}

	#[test]
	fn a_local_time_keeps_its_wall_and_its_zone() {
		let mut spec = SendSpec::default();
		let local = fields(When::Local, "2026-12-24T09:00", "Europe/Paris", "");
		schedule(&local, &mut spec, now()).unwrap();
		assert_eq!(
			spec.local_time,
			Some(LocalTime {
				at: "2026-12-24T09:00".into(),
				default_time_zone: Some("Europe/Paris".into()),
			})
		);
		assert_eq!(spec.visible_at, None);
		assert_eq!(fields_of(&spec, "UTC"), local);
		assert!(words(&spec, "UTC").starts_with("Thu 24 Dec 2026 at 09:00 on each person's"));

		// Nine this morning has passed in London but not in Honolulu.
		schedule(
			&fields(When::Local, "2026-12-02T09:00", "UTC", ""),
			&mut spec,
			now(),
		)
		.unwrap();
		assert_eq!(passed(&spec, "UTC", now()), None);
		// Nine yesterday has passed everywhere.
		let refused = schedule(
			&fields(When::Local, "2026-12-01T09:00", "UTC", ""),
			&mut spec,
			now(),
		)
		.unwrap_err();
		assert!(
			refused.contains("has passed in every time zone"),
			"{refused}"
		);
	}

	#[test]
	fn what_isnt_a_schedule_says_why_and_changes_nothing() {
		let mut spec = SendSpec {
			visible_at: Some(Utc.with_ymd_and_hms(2026, 12, 24, 9, 0, 0).unwrap()),
			..SendSpec::default()
		};
		let kept = spec.clone();

		for (fields, why) in [
			(
				fields(When::At, "2026-12-01T09:00", "Europe/London", ""),
				"Tue 1 Dec 2026 at 09:00 in Europe/London has passed",
			),
			(
				fields(When::At, "2026-12-24T09:00", "Nowhere/Else", ""),
				"`Nowhere/Else` isn't a time zone",
			),
			(
				fields(When::At, "2026-12-24T09:00", "", ""),
				"choose a time zone",
			),
			(fields(When::At, "", "UTC", ""), "choose a date and a time"),
			(
				fields(When::At, "24/12/2026 09:00", "UTC", ""),
				"isn't a date and time",
			),
			(
				fields(When::At, "2026-12-24T09:00", "UTC", "2026-12-24T09:00"),
				"an expiry must come after it shows",
			),
			(
				fields(When::Now, "", "UTC", "2026-12-01T09:00"),
				"an expiry must come after it shows",
			),
		] {
			let refused = schedule(&fields, &mut spec, now()).unwrap_err();
			assert!(refused.contains(why), "{refused}");
			assert_eq!(spec, kept);
		}

		// A schedule the draft already holds that has passed says so.
		let stale = SendSpec {
			visible_at: Some(Utc.with_ymd_and_hms(2026, 12, 1, 9, 0, 0).unwrap()),
			..SendSpec::default()
		};
		assert_eq!(
			passed(&stale, "UTC", now()).as_deref(),
			Some("Tue 1 Dec 2026 at 09:00 (UTC) has passed: choose a new time, or send it now.")
		);
		assert_eq!(passed(&SendSpec::default(), "UTC", now()), None);
	}

	#[test]
	fn the_zones_are_the_iana_names() {
		let zones = zones();
		assert!(zones.iter().any(|zone| zone == "Europe/London"));
		assert!(zones.iter().any(|zone| zone == "UTC"));
		assert!(zones.windows(2).all(|pair| pair[0] < pair[1]));
		assert_eq!(now_in("Asia/Tokyo", now()), "2026-12-02T21:00");
	}
}
