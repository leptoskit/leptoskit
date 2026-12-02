//! Date and time fields: a `TextInput` whose keyboard is `Date`, `Time`, or
//! `DateTime`, its `min` and `max`, and the check an app runs on its value.

use leptoskit_native::DateTimeError;
use leptoskit_native::Keyboard;
use leptoskit_native::NativeProps;
use leptoskit_native::PropValue;
use leptoskit_native::components::TextInput;

#[test]
fn each_date_and_time_kind_names_its_iso_format() {
	assert_eq!(Keyboard::Date.date_time_format(), Some("YYYY-MM-DD"));
	assert_eq!(Keyboard::Time.date_time_format(), Some("HH:MM"));
	assert_eq!(
		Keyboard::DateTime.date_time_format(),
		Some("YYYY-MM-DDTHH:MM")
	);

	for other in [
		Keyboard::Text,
		Keyboard::Email,
		Keyboard::Number,
		Keyboard::Decimal,
		Keyboard::Phone,
		Keyboard::Url,
		Keyboard::Search,
	] {
		assert_eq!(other.date_time_format(), None, "{other:?}");
	}
}

#[test]
fn a_date_field_shows_its_format_until_the_app_names_a_placeholder() {
	let date = TextInput().keyboard(Keyboard::Date);
	assert_eq!(date.props.placeholder.as_deref(), Some("YYYY-MM-DD"));

	let time = TextInput().keyboard(Keyboard::Time);
	assert_eq!(time.props.placeholder.as_deref(), Some("HH:MM"));

	let local = TextInput().keyboard(Keyboard::DateTime);
	assert_eq!(local.props.placeholder.as_deref(), Some("YYYY-MM-DDTHH:MM"));

	// The app's own placeholder wins, whichever it sets first.
	let named_first = TextInput()
		.placeholder("Send at")
		.keyboard(Keyboard::DateTime);
	assert_eq!(named_first.props.placeholder.as_deref(), Some("Send at"));
	let named_after = TextInput()
		.keyboard(Keyboard::DateTime)
		.placeholder("Send at");
	assert_eq!(named_after.props.placeholder.as_deref(), Some("Send at"));

	// Other keyboards leave the placeholder alone.
	let email = TextInput().keyboard(Keyboard::Email);
	assert_eq!(email.props.placeholder, None);
}

#[test]
fn bounds_are_kept_in_the_props_and_read_back_when_well_formed() {
	let field = TextInput()
		.keyboard(Keyboard::DateTime)
		.min("2026-12-02T09:00")
		.max("2026-12-31T23:59");

	assert_eq!(field.props.min(), Some("2026-12-02T09:00"));
	assert_eq!(field.props.max(), Some("2026-12-31T23:59"));
	assert_eq!(
		field.props.extra.get(NativeProps::MIN),
		Some(&PropValue::Str("2026-12-02T09:00".into()))
	);
	assert_eq!(
		field.props.extra.get(NativeProps::MAX),
		Some(&PropValue::Str("2026-12-31T23:59".into()))
	);

	// The order of the calls doesn't matter.
	let bounded_first = TextInput()
		.min("2026-12-02")
		.max("2027-01-31")
		.keyboard(Keyboard::Date);
	assert_eq!(bounded_first.props.min(), Some("2026-12-02"));
	assert_eq!(bounded_first.props.max(), Some("2027-01-31"));

	// A bound in another kind's shape, or in no shape, is no bound, as a
	// browser ignores a `min` it can't parse.
	let mismatched = TextInput()
		.keyboard(Keyboard::Time)
		.min("2026-12-02")
		.max("noon");
	assert_eq!(mismatched.props.min(), None);
	assert_eq!(mismatched.props.max(), None);

	// Only date and time fields have bounds.
	let text = TextInput().min("a").max("z");
	assert_eq!(text.props.min(), None);
	assert_eq!(text.props.max(), None);
}

#[test]
fn a_date_value_is_checked_against_its_shape_and_the_calendar() {
	let date = Keyboard::Date;

	assert_eq!(date.check("2026-12-02", None, None), Ok(()));
	assert_eq!(date.check("2028-02-29", None, None), Ok(()), "a leap day");
	assert_eq!(date.check("2000-02-29", None, None), Ok(()), "a 400th year");
	assert_eq!(date.check("0001-01-01", None, None), Ok(()));
	assert_eq!(date.check("9999-12-31", None, None), Ok(()));

	assert_eq!(date.check("", None, None), Err(DateTimeError::Empty));

	for malformed in [
		"2026-02-29",
		"1900-02-29",
		"2026-04-31",
		"2026-13-01",
		"2026-00-10",
		"2026-12-00",
		"0000-01-01",
		"2026-1-02",
		"2026/12/02",
		"20261202",
		"2026-12-02T09:30",
		" 2026-12-02",
		"２０２６-12-02",
		"२०२६-12-02",
	] {
		assert_eq!(
			date.check(malformed, None, None),
			Err(DateTimeError::Malformed),
			"{malformed:?}"
		);
	}
}

#[test]
fn a_time_value_is_hours_and_minutes_on_a_day() {
	let time = Keyboard::Time;

	assert_eq!(time.check("00:00", None, None), Ok(()));
	assert_eq!(time.check("09:30", None, None), Ok(()));
	assert_eq!(time.check("23:59", None, None), Ok(()));

	for malformed in [
		"24:00", "12:60", "9:30", "09:3", "0930", "09.30", "09:30:00", "09:30 ",
	] {
		assert_eq!(
			time.check(malformed, None, None),
			Err(DateTimeError::Malformed),
			"{malformed:?}"
		);
	}
}

#[test]
fn a_local_date_time_joins_the_two_with_a_t() {
	let local = Keyboard::DateTime;

	assert_eq!(local.check("2026-12-02T09:30", None, None), Ok(()));
	assert_eq!(local.check("2028-02-29T23:59", None, None), Ok(()));

	for malformed in [
		"2026-12-02 09:30",
		"2026-12-02t09:30",
		"2026-12-02T09:30:00",
		"2026-12-02T09:30Z",
		"2026-12-02T09:30+01:00",
		"2026-02-30T09:30",
		"2026-12-02T24:00",
		"2026-12-02",
	] {
		assert_eq!(
			local.check(malformed, None, None),
			Err(DateTimeError::Malformed),
			"{malformed:?}"
		);
	}
}

#[test]
fn bounds_are_inclusive_and_a_malformed_bound_is_ignored() {
	let local = Keyboard::DateTime;
	let min = Some("2026-12-02T09:00");
	let max = Some("2026-12-31T23:59");

	assert_eq!(local.check("2026-12-02T09:00", min, max), Ok(()));
	assert_eq!(local.check("2026-12-31T23:59", min, max), Ok(()));
	assert_eq!(local.check("2026-12-15T12:00", min, max), Ok(()));
	assert_eq!(
		local.check("2026-12-02T08:59", min, max),
		Err(DateTimeError::BeforeMin)
	);
	assert_eq!(
		local.check("2027-01-01T00:00", min, max),
		Err(DateTimeError::AfterMax)
	);
	// The shape is checked before the bounds.
	assert_eq!(
		local.check("2027-02-30T00:00", min, max),
		Err(DateTimeError::Malformed)
	);
	// A bound the browser would ignore is ignored here too.
	assert_eq!(
		local.check("1999-01-01T00:00", Some("yesterday"), Some("2026-12-31")),
		Ok(())
	);

	let time = Keyboard::Time;
	assert_eq!(
		time.check("08:00", Some("09:00"), Some("17:00")),
		Err(DateTimeError::BeforeMin)
	);
	assert_eq!(
		time.check("17:01", Some("09:00"), Some("17:00")),
		Err(DateTimeError::AfterMax)
	);
}

#[test]
fn other_keyboards_accept_any_text() {
	for other in [Keyboard::Text, Keyboard::Email, Keyboard::Number] {
		assert_eq!(other.check("", None, None), Ok(()), "{other:?}");
		assert_eq!(other.check("anything", Some("b"), Some("a")), Ok(()));
	}
}

#[cfg(feature = "serde")]
#[test]
fn the_kinds_and_bounds_cross_the_wire_in_snake_case() {
	for (keyboard, name) in [
		(Keyboard::Date, "date"),
		(Keyboard::Time, "time"),
		(Keyboard::DateTime, "date_time"),
	] {
		let json = serde_json::to_value(keyboard).expect("a keyboard serializes");
		assert_eq!(json, name);
		let back: Keyboard = serde_json::from_value(json).expect("a keyboard deserializes");
		assert_eq!(back, keyboard);
	}

	let props = TextInput()
		.keyboard(Keyboard::DateTime)
		.min("2026-12-02T09:00")
		.max("2026-12-31T23:59")
		.value("2026-12-24T18:30")
		.props;
	let json = serde_json::to_value(&props).expect("props serialize");

	assert_eq!(json["keyboard"], "date_time");
	assert_eq!(json["placeholder"], "YYYY-MM-DDTHH:MM");
	assert_eq!(json["value"], "2026-12-24T18:30");
	assert_eq!(json["extra"]["min"]["Str"], "2026-12-02T09:00");
	assert_eq!(json["extra"]["max"]["Str"], "2026-12-31T23:59");

	let back: NativeProps = serde_json::from_value(json).expect("props deserialize");
	assert_eq!(back, props);
	assert_eq!(back.min(), Some("2026-12-02T09:00"));
	assert_eq!(back.value.as_deref(), Some("2026-12-24T18:30"));
}
