//! Count serialized batches before retaining another owned mutation copy.

use std::io;
use std::io::Write;
use std::sync::LazyLock;

use super::Mutation;
use crate::aria::Aria;
use crate::props::NativeKind;
use crate::props::NativeProps;

static EMPTY_PROPS: LazyLock<NativeProps> = LazyLock::new(NativeProps::default);

/// What a recorder may still hold before it fails, in bytes of the JSON its
/// undrained batches serialize to.
///
/// Serializing each batch's props only to count them took 1 to 5% of a
/// frame's host time, so batches are first charged a bound of their size,
/// which for most props takes a few field checks. A batch the bounds leave no
/// room for has the batches held since the last drain counted exactly, and from
/// then on until the next drain every batch is counted exactly: a recorder
/// fails at the same byte either way.
pub(super) struct LogBudget {
	limit: usize,
	/// What is left of `limit`: after bounds while `exact` is unset, after
	/// exact counts once it is set.
	remaining: usize,
	/// Whether `remaining` holds exact counts.
	exact: bool,
	/// Where each batch charged a bound since the last drain starts in the
	/// log, and its length, for the exact count.
	batches: Vec<(usize, usize)>,
	exceeded: bool,
}

impl LogBudget {
	pub fn new(limit: usize) -> Self {
		Self {
			limit,
			remaining: limit,
			exact: false,
			batches: Vec::new(),
			exceeded: false,
		}
	}

	/// Charges `mutations`, which the recorder appends to the log it holds,
	/// `held`, if they fit.
	pub fn admit(&mut self, held: &[Mutation], mutations: &[Mutation]) -> bool {
		if mutations.is_empty() {
			return !self.exceeded;
		}

		if self.exceeded {
			return false;
		}

		if !self.exact {
			let bound = batch_bound(mutations);

			if bound <= self.remaining {
				self.remaining -= bound;
				self.batches.push((held.len(), mutations.len()));
				return true;
			}

			if !self.count_exactly(held) {
				return false;
			}
		}

		self.charge_exactly(mutations)
	}

	/// Replaces the bounds charged since the last drain with exact counts of
	/// the batches they charged, which sit in `held`.
	fn count_exactly(&mut self, held: &[Mutation]) -> bool {
		let mut exact = Self::new(self.limit);
		exact.exact = true;

		for &(start, len) in &self.batches {
			if !exact.charge_exactly(&held[start..start + len]) {
				self.exceeded = true;
				return false;
			}
		}

		self.remaining = exact.remaining;
		self.exact = true;
		true
	}

	fn charge_exactly(&mut self, mutations: &[Mutation]) -> bool {
		// JSON array framing: `[` + `]` + (len - 1) commas = len + 1 bytes.
		let framing = mutations.len() + 1;

		if framing > self.remaining {
			self.exceeded = true;
			return false;
		}

		self.remaining -= framing;

		for mutation in mutations {
			if !self.charge_mutation(mutation) {
				self.exceeded = true;
				return false;
			}
		}

		true
	}

	#[inline]
	fn charge_bytes(&mut self, bytes: usize) -> bool {
		if bytes > self.remaining {
			return false;
		}

		self.remaining -= bytes;
		true
	}

	#[inline]
	fn charge_mutation(&mut self, mutation: &Mutation) -> bool {
		match mutation {
			Mutation::Delete { id } => {
				// `{"Delete":{"id":` (16) + digits + `}}` (2)
				self.charge_bytes(18 + usize_digits(id.index()))
			}
			Mutation::RemoveChild { parent, child } => {
				// `{"RemoveChild":{"parent":` (25) + p + `,"child":` (9) + c +
				// `}}` (2)
				self.charge_bytes(36 + usize_digits(parent.index()) + usize_digits(child.index()))
			}
			Mutation::InsertChild {
				parent,
				child,
				index,
			} => {
				// `{"InsertChild":{"parent":` (25) + p + `,"child":` (9) + c +
				// `,"index":` (9) + i + `}}` (2)
				self.charge_bytes(
					45 + usize_digits(parent.index())
						+ usize_digits(child.index())
						+ usize_digits(*index),
				)
			}
			Mutation::UpdateLayout {
				id,
				x,
				y,
				width,
				height,
			} => {
				if let (Some(lx), Some(ly), Some(lw), Some(lh)) = (
					fast_f32_json_len(*x),
					fast_f32_json_len(*y),
					fast_f32_json_len(*width),
					fast_f32_json_len(*height),
				) {
					// `{"UpdateLayout":{"id":` (22) + id + `,"x":` (5) + x +
					// `,"y":` (5) + y
					// + `,"width":` (9) + w + `,"height":` (10) + h + `}}` (2)
					//   = 53
					self.charge_bytes(53 + usize_digits(id.index()) + lx + ly + lw + lh)
				} else {
					serde_json::to_writer(&mut *self, mutation).is_ok()
				}
			}
			Mutation::Create { id, kind, props } => {
				if matches!(kind, NativeKind::Custom(_)) {
					return serde_json::to_writer(&mut *self, mutation).is_ok();
				}

				// `{"Create":{"id":` (16) + id + `,"kind":"` (9) + wire_name +
				// `","props":` (10) + props + `}}` (2) = 37
				let prefix = 37 + usize_digits(id.index()) + kind.wire_name().len();

				if props.motion.is_none() && **props == *EMPTY_PROPS {
					self.charge_bytes(prefix + 2)
				} else {
					self.charge_bytes(prefix) && serde_json::to_writer(&mut *self, props).is_ok()
				}
			}
			Mutation::UpdateProps { id, props } => {
				// `{"UpdateProps":{"id":` (21) + id + `,"props":` (9) + props +
				// `}}` (2) = 32
				let prefix = 32 + usize_digits(id.index());

				if props.motion.is_none() && **props == *EMPTY_PROPS {
					self.charge_bytes(prefix + 2)
				} else {
					self.charge_bytes(prefix) && serde_json::to_writer(&mut *self, props).is_ok()
				}
			}
		}
	}

	pub fn exceeded(&self) -> bool {
		self.exceeded
	}

	/// About how many bytes were charged since the last drain: a bound while
	/// there is room for one.
	pub fn spent(&self) -> usize {
		self.limit - self.remaining
	}

	/// Lowers the limit to `limit` when that is stricter; `held` is the
	/// recorder's log.
	pub fn restrict(&mut self, limit: usize, held: &[Mutation]) {
		if !self.exact && self.spent() > limit && !self.count_exactly(held) {
			return;
		}

		let spent = self.spent();
		self.limit = self.limit.min(limit);
		self.remaining = self.limit.saturating_sub(spent);
		self.exceeded |= spent > self.limit;
	}

	pub fn drain(&mut self) {
		self.remaining = self.limit;
		self.exact = false;
		self.batches.clear();
	}
}

/// At least the JSON size of `mutations` as an array.
fn batch_bound(mutations: &[Mutation]) -> usize {
	mutations
		.iter()
		.fold(mutations.len() + 1, |bound, mutation| {
			bound.saturating_add(mutation_bound(mutation))
		})
}

/// At least the JSON size of `mutation`: the size itself when the bound
/// takes serializing it.
fn mutation_bound(mutation: &Mutation) -> usize {
	plain_bound(mutation).unwrap_or_else(|| {
		let mut counted = LogBudget::new(usize::MAX);
		let _ = serde_json::to_writer(&mut counted, mutation);
		usize::MAX - counted.remaining
	})
}

/// At least the JSON size of `mutation`: exact for the mutations without
/// props, a bound for props, or `None` for props too involved to bound.
fn plain_bound(mutation: &Mutation) -> Option<usize> {
	Some(match mutation {
		Mutation::Delete { id } => 18 + usize_digits(id.index()),
		Mutation::RemoveChild { parent, child } => {
			36 + usize_digits(parent.index()) + usize_digits(child.index())
		}
		Mutation::InsertChild {
			parent,
			child,
			index,
		} => 45 + usize_digits(parent.index()) + usize_digits(child.index()) + usize_digits(*index),
		Mutation::UpdateLayout { id, .. } => 53 + usize_digits(id.index()) + 4 * F32_BOUND,
		Mutation::Create { id, kind, props } => {
			if matches!(kind, NativeKind::Custom(_)) {
				return None;
			}

			37 + usize_digits(id.index()) + kind.wire_name().len() + props_bound(props)?
		}
		Mutation::UpdateProps { id, props } => 32 + usize_digits(id.index()) + props_bound(props)?,
	})
}

/// The most bytes `serde_json` writes for an `f32`: a sign, nine digits, a
/// point, and an exponent, or `null`.
const F32_BOUND: usize = 24;

/// The most bytes a set prop other than a string adds besides its key: a
/// number, a bool, a color, or a short enum.
const VALUE_BOUND: usize = 64;

/// The most bytes a prop's key adds: the longest key, `accessibility_label`,
/// its quotes, the colon, and a comma.
const KEY_BOUND: usize = 24;

/// The most bytes an ARIA key adds: the longest, `aria_role_description`,
/// its quotes, the colon, and a comma.
const ARIA_KEY_BOUND: usize = 32;

/// At least the JSON size of `props`, or `None` when they set a rarely set
/// prop, a font family, or ARIA relations, which only serializing them
/// sizes.
fn props_bound(props: &NativeProps) -> Option<usize> {
	let NativeProps {
		text,
		color,
		background,
		enabled,
		corner_radius,
		hidden,
		clip,
		font_size,
		font_weight,
		italic,
		text_align,
		direction,
		rare,
	} = props;

	let (extra_bytes, rare_set) = match rare.get_if_set() {
		Some(rare) => rare_props_bound(rare)?,
		None => (0, 0),
	};

	let set = [
		color.is_some(),
		background.is_some(),
		enabled.is_some(),
		corner_radius.is_some(),
		hidden.is_some(),
		clip.is_some(),
		font_size.is_some(),
		font_weight.is_some(),
		italic.is_some(),
		text_align.is_some(),
		direction.is_some(),
	]
	.into_iter()
	.filter(|&set| set)
	.count()
		+ rare_set;

	Some(2 + string_bound(text.as_deref()) + extra_bytes + set * (KEY_BOUND + VALUE_BOUND))
}

fn rare_props_bound(rare: &crate::props::RareProps) -> Option<(usize, usize)> {
	let crate::props::RareProps {
		source,
		accessibility_label,
		aria,
		id,
		border_width,
		border_color,
		opacity,
		line_height,
		font_family,
		rive,
		scene3d,
		canvas,
		video,
		camera,
		map,
		live_photo,
		canvist_editor,
		placeholder,
		autocomplete,
		keyboard,
		read_only,
		max_length,
		capitalize,
		backdrop,
		autocorrect,
		submit_label,
		value,
		checked,
		radio_group,
		select_options,
		tooltip,
		tracks_hover,
		tracks_context_menu,
		slider,
		progress,
		running,
		drawing,
		border_widths,
		content_insets,
		corner_radii,
		box_shadow,
		z_index,
		theme_vars,
		transform,
		animation,
		spans,
		focused,
		focus_request,
		reveal,
		scroll_offset,
		overlay,
		motion,
		appearance,
		extra,
	} = rare;

	if rive.is_some()
		|| scene3d.is_some()
		|| canvas.is_some()
		|| video.is_some()
		|| camera.is_some()
		|| map.is_some()
		|| live_photo.is_some()
		|| canvist_editor.is_some()
		|| placeholder.is_some()
		|| autocomplete.is_some()
		|| keyboard.is_some()
		|| read_only.is_some()
		|| max_length.is_some()
		|| capitalize.is_some()
		|| backdrop.is_some()
		|| autocorrect.is_some()
		|| submit_label.is_some()
		|| value.is_some()
		|| checked.is_some()
		|| radio_group.is_some()
		|| select_options.is_some()
		|| tooltip.is_some()
		|| tracks_hover.is_some()
		|| tracks_context_menu.is_some()
		|| slider.is_some()
		|| progress.is_some()
		|| running.is_some()
		|| drawing.is_some()
		|| border_widths.is_some()
		|| content_insets.is_some()
		|| corner_radii.is_some()
		|| box_shadow.is_some()
		|| z_index.is_some()
		|| theme_vars.is_some()
		|| transform.is_some()
		|| animation.is_some()
		|| spans.is_some()
		|| focused.is_some()
		|| focus_request.is_some()
		|| reveal.is_some()
		|| scroll_offset.is_some()
		|| overlay.is_some()
		|| motion.is_some()
		|| appearance.is_some()
		|| !extra.is_empty()
	{
		return None;
	}

	let aria_bytes = match aria {
		Some(aria) => aria_bound(aria)?,
		None => 0,
	};
	let rare_set = [
		border_width.is_some(),
		border_color.is_some(),
		opacity.is_some(),
		line_height.is_some(),
		font_family.is_some(),
	]
	.into_iter()
	.filter(|&set| set)
	.count();
	let extra_bytes = string_bound(source.as_deref())
		+ string_bound(accessibility_label.as_deref())
		+ string_bound(id.as_deref())
		+ aria_bytes;

	Some((extra_bytes, rare_set))
}

/// At least what a string prop adds: its key, and its value escaped to at
/// most six bytes per byte (`\u001f`), in quotes.
fn string_bound(value: Option<&str>) -> usize {
	value.map_or(0, |value| KEY_BOUND + 2 + 6 * value.len())
}

/// At least what `aria` adds to its props as their `aria` object, or `None`
/// when it relates elements or sets extra attributes, which only
/// serializing them sizes. Virtual list rows set a role and their place in
/// the set, so this keeps their props from being serialized.
fn aria_bound(aria: &Aria) -> Option<usize> {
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

	if !labelled_by.is_empty()
		|| !described_by.is_empty()
		|| !controls.is_empty()
		|| !extra.is_empty()
	{
		return None;
	}

	let set = [
		role.is_some(),
		level.is_some(),
		pos_in_set.is_some(),
		set_size.is_some(),
		orientation.is_some(),
		hidden.is_some(),
		busy.is_some(),
		checked.is_some(),
		pressed.is_some(),
		selected.is_some(),
		expanded.is_some(),
		current.is_some(),
		modal.is_some(),
		required.is_some(),
		invalid.is_some(),
		read_only.is_some(),
		multiline.is_some(),
		has_popup.is_some(),
		value_now.is_some(),
		value_min.is_some(),
		value_max.is_some(),
		live.is_some(),
		atomic.is_some(),
		tab_index.is_some(),
	]
	.into_iter()
	.filter(|&set| set)
	.count();
	let string = |value: &Option<String>| {
		value
			.as_ref()
			.map_or(0, |value| ARIA_KEY_BOUND + 2 + 6 * value.len())
	};

	// `"aria":{` and `},`, then each key and value.
	Some(
		KEY_BOUND
			+ 2 + string(description)
			+ string(role_description)
			+ string(value_text)
			+ string(live_text)
			+ set * (ARIA_KEY_BOUND + VALUE_BOUND),
	)
}

#[inline]
const fn usize_digits(n: usize) -> usize {
	if n < 10 {
		1
	} else if n < 100 {
		2
	} else if n < 1_000 {
		3
	} else if n < 10_000 {
		4
	} else if n < 100_000 {
		5
	} else if n < 1_000_000 {
		6
	} else {
		let mut value = n / 1_000_000;
		let mut digits = 6;

		while value > 0 {
			digits += 1;
			value /= 10;
		}

		digits
	}
}

/// Exact `serde_json` (ryu) byte length for common layout coordinates:
/// non-negative finite integers strictly below `1_000_000.0`, which `ryu`
/// formats as `<digits>.0`. Returns `None` for negative zero, negative
/// values, fractions, large exponents, or non-finite floats so the caller
/// falls back to `serde_json::to_writer`.
#[inline]
fn fast_f32_json_len(value: f32) -> Option<usize> {
	if value.to_bits() == 0 {
		return Some(3); // "0.0"
	}

	if value > 0.0 && value < 1_000_000.0 && value.fract() == 0.0 {
		Some(usize_digits(value as usize) + 2)
	} else {
		None
	}
}

impl Write for LogBudget {
	#[inline]
	fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
		if bytes.len() > self.remaining {
			return Err(io::Error::other("render mutation limit exceeded"));
		}

		self.remaining -= bytes.len();
		Ok(bytes.len())
	}

	#[inline]
	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::HeadlessBackend;
	use crate::MutationList;
	use crate::NativeBackend;
	use crate::props::Color;

	#[test]
	fn draining_returns_capacity_but_cannot_revive_a_failed_recorder() {
		let id = leptoskit_yoga::Yoga::new().create_node();
		let mut batch = MutationList::new();
		batch.push(Mutation::UpdateLayout {
			id,
			x: 0.0,
			y: 0.0,
			width: 1.0,
			height: 1.0,
		});
		let size = serde_json::to_vec(batch.mutations()).unwrap().len();
		let mut backend = HeadlessBackend::new().with_log_limit(size);
		backend.apply(&batch);
		assert_eq!(backend.take_log().len(), 1);
		backend.apply(&batch);

		assert!(backend.render_error().is_none());
		backend.limit_mutation_log(size * 2);
		backend.apply(&batch);
		assert!(backend.render_error().is_some());
		assert_eq!(
			backend.take_log().len(),
			1,
			"an excessive batch is rejected atomically"
		);
		backend.limit_mutation_log(usize::MAX);
		backend.apply(&batch);
		assert_eq!(backend.log(), []);

		assert!(backend.render_error().is_some());
	}

	#[test]
	fn fast_byte_accounting_matches_serde_json_exactly() {
		let mut yoga = leptoskit_yoga::Yoga::new();
		let n0 = yoga.create_node();
		let n1 = yoga.create_node();
		let mut styled = NativeProps::text("hello \"world\"");
		styled.color = Some(Color(0x1122_33FF));
		let motion_only = NativeProps {
			rare: crate::props::RareProps {
				motion: Some(Box::default()),
				..crate::props::RareProps::default()
			}
			.into(),
			..NativeProps::default()
		};

		let cases = vec![
			Mutation::Delete { id: n0 },
			Mutation::RemoveChild {
				parent: n0,
				child: n1,
			},
			Mutation::InsertChild {
				parent: n0,
				child: n1,
				index: 42,
			},
			Mutation::UpdateLayout {
				id: n1,
				x: 0.0,
				y: 12.0,
				width: 390.0,
				height: 999_999.0,
			},
			Mutation::UpdateLayout {
				id: n1,
				x: -0.0,
				y: 1.5,
				width: 1_000_000.0,
				height: -42.25,
			},
			Mutation::Create {
				id: n0,
				kind: NativeKind::View,
				props: Box::new(NativeProps::default()),
			},
			Mutation::Create {
				id: n1,
				kind: NativeKind::Text,
				props: Box::new(styled.clone()),
			},
			Mutation::Create {
				id: n1,
				kind: NativeKind::Custom("acme\"widget"),
				props: Box::new(NativeProps::default()),
			},
			Mutation::UpdateProps {
				id: n0,
				props: Box::new(NativeProps::default()),
			},
			Mutation::UpdateProps {
				id: n0,
				props: Box::new(motion_only),
			},
			Mutation::UpdateProps {
				id: n1,
				props: Box::new(styled),
			},
		];

		for mutation in &cases {
			let slice = std::slice::from_ref(mutation);
			let expected = serde_json::to_vec(slice).unwrap().len();
			let mut budget = LogBudget::new(expected);
			assert!(
				budget.admit(&[], slice),
				"exact budget should admit {mutation:?} ({expected} bytes)"
			);
			assert_eq!(
				budget.remaining, 0,
				"exact budget should leave 0 bytes for {mutation:?}"
			);
			let mut short = LogBudget::new(expected - 1);
			assert!(
				!short.admit(&[], slice),
				"one byte short must reject {mutation:?}"
			);
		}

		// Also verify multi-element array framing matches serde_json::to_vec.
		let expected_all = serde_json::to_vec(&cases).unwrap().len();
		let mut budget = LogBudget::new(expected_all);
		assert!(budget.admit(&[], &cases));
		assert_eq!(budget.remaining, 0);
	}

	#[test]
	fn bounds_never_undercount_and_recorders_fail_at_the_same_byte() {
		use crate::props::FontWeight;
		use crate::props::LineHeight;
		use crate::props::TextAlign;

		let mut yoga = leptoskit_yoga::Yoga::new();
		let ids: Vec<_> = (0..1_234).map(|_| yoga.create_node()).collect();
		let mut every = NativeProps::text("a \"quoted\"\n\u{1f} line \u{2713}\\");
		every.source = Some("asset://x\\y\u{7}".into());
		every.accessibility_label = Some("label".into());
		every.id = Some("row-7".into());
		every.color = Some(Color(u32::MAX));
		every.background = Some(Color(0));
		every.border_color = Some(Color(0x8000_0000));
		every.enabled = Some(false);
		every.hidden = Some(true);
		every.clip = Some(true);
		every.italic = Some(true);
		every.corner_radius = Some(-1.234_567_9e-30);
		every.border_width = Some(f32::NAN);
		every.opacity = Some(-f32::MIN_POSITIVE);
		every.font_size = Some(f32::MAX);
		every.font_weight = Some(FontWeight::ExtraLight);
		every.line_height = Some(LineHeight::Relative(-3.402_823_5e38));
		every.text_align = Some(TextAlign::Center);
		every.direction = Some(leptoskit_yoga::Direction::Rtl);
		every.aria = Some(Box::new(Aria {
			description: Some("a\u{0}\"".into()),
			role_description: Some("slide".into()),
			role: Some(crate::aria::Role::ListItem),
			level: Some(u32::MAX),
			pos_in_set: Some(u32::MAX),
			set_size: Some(u32::MAX),
			has_popup: Some(crate::aria::HasPopup::ListBox),
			live: Some(crate::aria::Live::Assertive),
			value_now: Some(-f64::MAX),
			value_min: Some(f64::MIN_POSITIVE),
			value_max: Some(f64::NAN),
			value_text: Some("\u{1}".into()),
			live_text: Some(String::new()),
			tab_index: Some(i32::MIN),
			..Aria::EMPTY
		}));
		let mut plain = NativeProps::text("12");
		plain.color = Some(Color(0x1122_33FF));
		plain.aria = Some(Box::new(Aria {
			role: Some(crate::aria::Role::ListItem),
			pos_in_set: Some(1),
			set_size: Some(10_000),
			..Aria::EMPTY
		}));

		let batches = [
			Mutation::Create {
				id: ids[1_233],
				kind: NativeKind::Text,
				props: Box::new(every.clone()),
			},
			Mutation::UpdateProps {
				id: ids[3],
				props: Box::new(every),
			},
			Mutation::UpdateProps {
				id: ids[4],
				props: Box::new(NativeProps::default()),
			},
			Mutation::UpdateProps {
				id: ids[6],
				props: Box::new(NativeProps {
					rare: crate::props::RareProps {
						checked: Some(true),
						..crate::props::RareProps::default()
					}
					.into(),
					..NativeProps::default()
				}),
			},
			Mutation::Create {
				id: ids[5],
				kind: NativeKind::View,
				props: Box::new(plain),
			},
			Mutation::UpdateLayout {
				id: ids[999],
				x: -1.5e-7,
				y: f32::NAN,
				width: f32::MAX,
				height: -0.0,
			},
			Mutation::InsertChild {
				parent: ids[1_000],
				child: ids[7],
				index: 123_456_789,
			},
			Mutation::RemoveChild {
				parent: ids[1_000],
				child: ids[7],
			},
			Mutation::Delete { id: ids[1_200] },
		];
		let mut total = 0;

		for mutation in &batches {
			let slice = std::slice::from_ref(mutation);
			let exact = serde_json::to_vec(slice).unwrap().len();
			let bound = batch_bound(slice);
			assert!(bound >= exact, "{bound} < {exact} for {mutation:?}");
			assert!(
				!matches!(mutation, Mutation::Create { .. }) || plain_bound(mutation).is_some(),
				"{mutation:?} is bounded without serializing it"
			);
			total += exact;
		}

		// Each batch alone fits within the bound, so the recorder only finds
		// out the log is full by counting it exactly.
		for (limit, admitted) in [(total, batches.len()), (total - 1, batches.len() - 1)] {
			let mut backend = HeadlessBackend::new().with_log_limit(limit);

			for (index, mutation) in batches.iter().enumerate() {
				let mut batch = MutationList::new();
				batch.push(mutation.clone());

				if index % 2 == 0 {
					backend.apply(&batch);
				} else {
					backend.apply_owned(batch);
				}
			}

			assert_eq!(backend.log().len(), admitted, "limit {limit}");
			assert_eq!(backend.render_error().is_some(), admitted < batches.len());
		}

		// Lowering the limit below what the bounds charged counts the log
		// exactly too.
		let mut backend = HeadlessBackend::new().with_log_limit(usize::MAX);

		for mutation in &batches {
			let mut batch = MutationList::new();
			batch.push(mutation.clone());
			backend.apply(&batch);
		}

		backend.limit_mutation_log(total);
		assert!(backend.render_error().is_none());
		backend.limit_mutation_log(total - 1);
		assert!(backend.render_error().is_some());
	}
}
