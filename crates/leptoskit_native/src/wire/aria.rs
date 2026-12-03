//! ARIA properties as packed bytes
//! ([`WIRE_PACKED_ARIA`](super::WIRE_PACKED_ARIA)).
//!
//! A `u32` holds one bit per [`Aria`] field, in the order the struct declares
//! them, and the set fields follow in that order: strings as a `u32` length
//! and UTF-8, lists as a `u32` count and their strings, numbers little-endian,
//! a role by its wire name, and the other enumerations as one-byte codes that
//! never change meaning.

use std::collections::BTreeMap;

use super::Cursor;
use super::put_str;
use crate::aria::Aria;
use crate::aria::Current;
use crate::aria::HasPopup;
use crate::aria::Invalid;
use crate::aria::Live;
use crate::aria::Orientation;
use crate::aria::Role;
use crate::aria::Tristate;

const LABELLED_BY: u32 = 1 << 0;
const DESCRIPTION: u32 = 1 << 1;
const DESCRIBED_BY: u32 = 1 << 2;
const ROLE_DESCRIPTION: u32 = 1 << 3;
const ROLE: u32 = 1 << 4;
const LEVEL: u32 = 1 << 5;
const POS_IN_SET: u32 = 1 << 6;
const SET_SIZE: u32 = 1 << 7;
const ORIENTATION: u32 = 1 << 8;
const HIDDEN: u32 = 1 << 9;
const BUSY: u32 = 1 << 10;
const CHECKED: u32 = 1 << 11;
const PRESSED: u32 = 1 << 12;
const SELECTED: u32 = 1 << 13;
const EXPANDED: u32 = 1 << 14;
const CURRENT: u32 = 1 << 15;
const MODAL: u32 = 1 << 16;
const REQUIRED: u32 = 1 << 17;
const INVALID: u32 = 1 << 18;
const READ_ONLY: u32 = 1 << 19;
const MULTILINE: u32 = 1 << 20;
const HAS_POPUP: u32 = 1 << 21;
const VALUE_NOW: u32 = 1 << 22;
const VALUE_MIN: u32 = 1 << 23;
const VALUE_MAX: u32 = 1 << 24;
const VALUE_TEXT: u32 = 1 << 25;
const LIVE: u32 = 1 << 26;
const ATOMIC: u32 = 1 << 27;
const LIVE_TEXT: u32 = 1 << 28;
const CONTROLS: u32 = 1 << 29;
const TAB_INDEX: u32 = 1 << 30;
const EXTRA: u32 = 1 << 31;

/// Appends `aria` packed.
#[expect(
	clippy::too_many_lines,
	reason = "one flat pass writes each set field and its bit together"
)]
pub(super) fn write_packed_aria(out: &mut Vec<u8>, aria: &Aria) {
	let Aria {
		labelled_by,
		description,
		described_by,
		role_description,
		role,
		level,
		pos_in_set,
		set_size,
		orientation,
		hidden,
		busy,
		checked,
		pressed,
		selected,
		expanded,
		current,
		modal,
		required,
		invalid,
		read_only,
		multiline,
		has_popup,
		value_now,
		value_min,
		value_max,
		value_text,
		live,
		atomic,
		live_text,
		controls,
		tab_index,
		extra,
	} = aria;
	let mask_at = out.len();
	out.extend_from_slice(&[0; 4]);
	let mut mask = 0;

	put_strings(out, &mut mask, LABELLED_BY, labelled_by);
	put_string(out, &mut mask, DESCRIPTION, description.as_deref());
	put_strings(out, &mut mask, DESCRIBED_BY, described_by);
	put_string(
		out,
		&mut mask,
		ROLE_DESCRIPTION,
		role_description.as_deref(),
	);
	put_string(out, &mut mask, ROLE, role.map(Role::wire_name));

	for (bit, value) in [
		(LEVEL, level),
		(POS_IN_SET, pos_in_set),
		(SET_SIZE, set_size),
	] {
		if let Some(value) = value {
			mask |= bit;
			out.extend_from_slice(&value.to_le_bytes());
		}
	}

	put_code(
		out,
		&mut mask,
		ORIENTATION,
		orientation.map(|value| {
			match value {
				Orientation::Horizontal => 0,
				Orientation::Vertical => 1,
			}
		}),
	);
	put_code(out, &mut mask, HIDDEN, hidden.map(u8::from));
	put_code(out, &mut mask, BUSY, busy.map(u8::from));
	put_code(out, &mut mask, CHECKED, checked.map(tristate_code));
	put_code(out, &mut mask, PRESSED, pressed.map(tristate_code));
	put_code(out, &mut mask, SELECTED, selected.map(u8::from));
	put_code(out, &mut mask, EXPANDED, expanded.map(u8::from));
	put_code(
		out,
		&mut mask,
		CURRENT,
		current.map(|value| {
			match value {
				Current::False => 0,
				Current::True => 1,
				Current::Page => 2,
				Current::Step => 3,
				Current::Location => 4,
				Current::Date => 5,
				Current::Time => 6,
			}
		}),
	);
	put_code(out, &mut mask, MODAL, modal.map(u8::from));
	put_code(out, &mut mask, REQUIRED, required.map(u8::from));
	put_code(
		out,
		&mut mask,
		INVALID,
		invalid.map(|value| {
			match value {
				Invalid::False => 0,
				Invalid::True => 1,
				Invalid::Grammar => 2,
				Invalid::Spelling => 3,
			}
		}),
	);
	put_code(out, &mut mask, READ_ONLY, read_only.map(u8::from));
	put_code(out, &mut mask, MULTILINE, multiline.map(u8::from));
	put_code(
		out,
		&mut mask,
		HAS_POPUP,
		has_popup.map(|value| {
			match value {
				HasPopup::False => 0,
				HasPopup::True => 1,
				HasPopup::Menu => 2,
				HasPopup::ListBox => 3,
				HasPopup::Tree => 4,
				HasPopup::Grid => 5,
				HasPopup::Dialog => 6,
			}
		}),
	);

	for (bit, value) in [
		(VALUE_NOW, value_now),
		(VALUE_MIN, value_min),
		(VALUE_MAX, value_max),
	] {
		if let Some(value) = value {
			mask |= bit;
			out.extend_from_slice(&value.to_le_bytes());
		}
	}

	put_string(out, &mut mask, VALUE_TEXT, value_text.as_deref());
	put_code(
		out,
		&mut mask,
		LIVE,
		live.map(|value| {
			match value {
				Live::Off => 0,
				Live::Polite => 1,
				Live::Assertive => 2,
			}
		}),
	);
	put_code(out, &mut mask, ATOMIC, atomic.map(u8::from));
	put_string(out, &mut mask, LIVE_TEXT, live_text.as_deref());
	put_strings(out, &mut mask, CONTROLS, controls);

	if let Some(value) = tab_index {
		mask |= TAB_INDEX;
		out.extend_from_slice(&value.to_le_bytes());
	}
	if !extra.is_empty() {
		mask |= EXTRA;
		put_len(out, extra.len());

		for (name, value) in extra {
			put_str(out, name);
			put_str(out, value);
		}
	}

	out[mask_at..mask_at + 4].copy_from_slice(&mask.to_le_bytes());
}

#[inline]
fn put_len(out: &mut Vec<u8>, len: usize) {
	out.extend_from_slice(&(len as u32).to_le_bytes());
}

#[inline]
fn put_string(out: &mut Vec<u8>, mask: &mut u32, bit: u32, value: Option<&str>) {
	if let Some(value) = value {
		*mask |= bit;
		put_str(out, value);
	}
}

fn put_strings(out: &mut Vec<u8>, mask: &mut u32, bit: u32, list: &[String]) {
	if !list.is_empty() {
		*mask |= bit;
		put_len(out, list.len());

		for value in list {
			put_str(out, value);
		}
	}
}

#[inline]
fn put_code(out: &mut Vec<u8>, mask: &mut u32, bit: u32, code: Option<u8>) {
	if let Some(code) = code {
		*mask |= bit;
		out.push(code);
	}
}

const fn tristate_code(value: Tristate) -> u8 {
	match value {
		Tristate::False => 0,
		Tristate::True => 1,
		Tristate::Mixed => 2,
	}
}

/// Reads packed ARIA properties at `cursor`. A role this version does not
/// know reads as no role, as it does from JSON.
#[expect(
	clippy::cognitive_complexity,
	reason = "one flat pass reads each field its bit marks set"
)]
pub(super) fn read_packed_aria(cursor: &mut Cursor<'_>) -> Result<Aria, String> {
	let mask = cursor.u32()?;
	let has = |bit: u32| mask & bit != 0;
	let mut aria = Aria::EMPTY;

	if has(LABELLED_BY) {
		aria.labelled_by = cursor.strings()?;
	}
	if has(DESCRIPTION) {
		aria.description = Some(cursor.string()?);
	}
	if has(DESCRIBED_BY) {
		aria.described_by = cursor.strings()?;
	}
	if has(ROLE_DESCRIPTION) {
		aria.role_description = Some(cursor.string()?);
	}
	if has(ROLE) {
		aria.role = Role::from_wire(cursor.str()?);
	}
	if has(LEVEL) {
		aria.level = Some(cursor.u32()?);
	}
	if has(POS_IN_SET) {
		aria.pos_in_set = Some(cursor.u32()?);
	}
	if has(SET_SIZE) {
		aria.set_size = Some(cursor.u32()?);
	}
	if has(ORIENTATION) {
		aria.orientation = Some(match cursor.u8()? {
			0 => Orientation::Horizontal,
			1 => Orientation::Vertical,
			other => return Err(format!("invalid aria orientation code {other}")),
		});
	}
	if has(HIDDEN) {
		aria.hidden = Some(cursor.bool()?);
	}
	if has(BUSY) {
		aria.busy = Some(cursor.bool()?);
	}
	if has(CHECKED) {
		aria.checked = Some(tristate(cursor)?);
	}
	if has(PRESSED) {
		aria.pressed = Some(tristate(cursor)?);
	}
	if has(SELECTED) {
		aria.selected = Some(cursor.bool()?);
	}
	if has(EXPANDED) {
		aria.expanded = Some(cursor.bool()?);
	}
	if has(CURRENT) {
		aria.current = Some(match cursor.u8()? {
			0 => Current::False,
			1 => Current::True,
			2 => Current::Page,
			3 => Current::Step,
			4 => Current::Location,
			5 => Current::Date,
			6 => Current::Time,
			other => return Err(format!("invalid aria current code {other}")),
		});
	}
	if has(MODAL) {
		aria.modal = Some(cursor.bool()?);
	}
	if has(REQUIRED) {
		aria.required = Some(cursor.bool()?);
	}
	if has(INVALID) {
		aria.invalid = Some(match cursor.u8()? {
			0 => Invalid::False,
			1 => Invalid::True,
			2 => Invalid::Grammar,
			3 => Invalid::Spelling,
			other => return Err(format!("invalid aria invalid code {other}")),
		});
	}
	if has(READ_ONLY) {
		aria.read_only = Some(cursor.bool()?);
	}
	if has(MULTILINE) {
		aria.multiline = Some(cursor.bool()?);
	}
	if has(HAS_POPUP) {
		aria.has_popup = Some(match cursor.u8()? {
			0 => HasPopup::False,
			1 => HasPopup::True,
			2 => HasPopup::Menu,
			3 => HasPopup::ListBox,
			4 => HasPopup::Tree,
			5 => HasPopup::Grid,
			6 => HasPopup::Dialog,
			other => return Err(format!("invalid aria has_popup code {other}")),
		});
	}
	if has(VALUE_NOW) {
		aria.value_now = Some(cursor.f64()?);
	}
	if has(VALUE_MIN) {
		aria.value_min = Some(cursor.f64()?);
	}
	if has(VALUE_MAX) {
		aria.value_max = Some(cursor.f64()?);
	}
	if has(VALUE_TEXT) {
		aria.value_text = Some(cursor.string()?);
	}
	if has(LIVE) {
		aria.live = Some(match cursor.u8()? {
			0 => Live::Off,
			1 => Live::Polite,
			2 => Live::Assertive,
			other => return Err(format!("invalid aria live code {other}")),
		});
	}
	if has(ATOMIC) {
		aria.atomic = Some(cursor.bool()?);
	}
	if has(LIVE_TEXT) {
		aria.live_text = Some(cursor.string()?);
	}
	if has(CONTROLS) {
		aria.controls = cursor.strings()?;
	}
	if has(TAB_INDEX) {
		aria.tab_index = Some(cursor.u32()?.cast_signed());
	}
	if has(EXTRA) {
		let len = cursor.u32()? as usize;
		// Each entry takes at least its two lengths' eight bytes.
		if len > cursor.rest().len() / 8 {
			return Err("binary wire payload truncated".to_owned());
		}
		let mut extra = BTreeMap::new();

		for _ in 0..len {
			let name = cursor.string()?;
			extra.insert(name, cursor.string()?);
		}

		aria.extra = extra;
	}

	Ok(aria)
}

fn tristate(cursor: &mut Cursor<'_>) -> Result<Tristate, String> {
	Ok(match cursor.u8()? {
		0 => Tristate::False,
		1 => Tristate::True,
		2 => Tristate::Mixed,
		other => return Err(format!("invalid aria tristate code {other}")),
	})
}
