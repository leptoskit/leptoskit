use std::path::PathBuf;

use leptoskit_native::Color;
use leptoskit_native::FontWeight;
use leptoskit_native::Mutation;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::ScrollOffset;
use leptoskit_native::TextAlign;
use leptoskit_native::animation::Animation;
use leptoskit_native::animation::Curve;
use leptoskit_native::animation::Easing;
use leptoskit_native::animation::Edge;
use leptoskit_native::animation::Iterations;
use leptoskit_native::animation::Keyframe;
use leptoskit_native::animation::Keyframes;
use leptoskit_native::animation::Offset;
use leptoskit_native::animation::Presence;
use leptoskit_native::animation::Properties;
use leptoskit_native::animation::Spring;
use leptoskit_native::animation::Transform;
use leptoskit_native::animation::Transition;
use leptoskit_native::animation::Visual;
use leptoskit_yoga::NodeId;
use leptoskit_yoga::Yoga;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use super::encode;

/// Reads the binary transaction's parts back into their typed forms.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
	fn take(&mut self, len: usize) -> &[u8] {
		let (head, tail) = self.0.split_at(len);
		self.0 = tail;
		head
	}

	fn u8(&mut self) -> u8 {
		self.take(1)[0]
	}

	fn u16(&mut self) -> u16 {
		u16::from_le_bytes(self.take(2).try_into().unwrap())
	}

	fn u32(&mut self) -> u32 {
		u32::from_le_bytes(self.take(4).try_into().unwrap())
	}

	fn i32(&mut self) -> i32 {
		i32::from_le_bytes(self.take(4).try_into().unwrap())
	}

	fn u64(&mut self) -> u64 {
		u64::from_le_bytes(self.take(8).try_into().unwrap())
	}

	fn f32(&mut self) -> f32 {
		f32::from_le_bytes(self.take(4).try_into().unwrap())
	}

	fn f64(&mut self) -> f64 {
		f64::from_le_bytes(self.take(8).try_into().unwrap())
	}

	fn str8(&mut self) -> String {
		let len = usize::from(self.u8());
		String::from_utf8(self.take(len).to_vec()).unwrap()
	}

	fn string(&mut self) -> String {
		let len = self.u32() as usize;
		String::from_utf8(self.take(len).to_vec()).unwrap()
	}

	fn font_weight(&mut self) -> &'static str {
		[
			"regular",
			"medium",
			"semibold",
			"bold",
			"thin",
			"extra_light",
			"light",
			"extra_bold",
			"black",
		][self.u8() as usize]
	}

	fn transform(&mut self) -> Transform {
		Transform {
			translate_x: Offset {
				points: self.f32(),
				percent: self.f32(),
			},
			translate_y: Offset {
				points: self.f32(),
				percent: self.f32(),
			},
			scale_x: self.f32(),
			scale_y: self.f32(),
			rotate: self.f32(),
		}
	}

	fn easing(&mut self) -> Easing {
		match self.u8() {
			0 => Easing::Linear,
			1 => Easing::CubicBezier([self.f32(), self.f32(), self.f32(), self.f32()]),
			tag => panic!("unknown easing {tag}"),
		}
	}

	fn curve(&mut self) -> Curve {
		match self.u8() {
			0 => Curve::Timing {
				duration_ms: self.f32(),
				easing: self.easing(),
			},
			1 => Curve::Spring(Spring {
				mass: self.f32(),
				stiffness: self.f32(),
				damping: self.f32(),
			}),
			tag => panic!("unknown curve {tag}"),
		}
	}

	fn visual(&mut self) -> Visual {
		let present = self.u8();
		Visual {
			opacity: (present & 1 != 0).then(|| self.f32()),
			transform: (present & 2 != 0).then(|| self.transform()),
		}
	}

	fn presence(&mut self) -> Presence {
		Presence {
			visual: self.visual(),
			delay_ms: self.f32(),
			curve: self.curve(),
		}
	}

	fn animation(&mut self) -> Animation {
		let parts = self.u8();
		let has = |bit: u8| parts & (1 << bit) != 0;
		Animation {
			transition: has(0).then(|| {
				let properties = Properties::from_bits(self.u8());
				let delay_ms = self.f32();
				Transition {
					properties,
					curve: self.curve(),
					delay_ms,
				}
			}),
			keyframes: has(1).then(|| {
				let duration_ms = self.f32();
				let delay_ms = self.f32();
				let iterations = match self.f32() {
					f32::INFINITY => Iterations::Infinite,
					count => Iterations::Count(count),
				};

				let alternate = self.u8() != 0;
				let easing = self.easing();
				let frames = (0..self.u8())
					.map(|_| Keyframe {
						offset: self.f32(),
						visual: self.visual(),
						easing: (self.u8() != 0).then(|| self.easing()),
					})
					.collect();
				Keyframes {
					frames,
					duration_ms,
					delay_ms,
					iterations,
					alternate,
					easing,
				}
			}),
			entering: has(2).then(|| self.presence()),
			exiting: has(3).then(|| self.presence()),
			layout: has(4).then(|| self.curve()),
		}
	}

	fn props(&mut self) -> Value {
		let present = self.u32();
		let has = |bit: u32| present & (1 << bit) != 0;
		let mut props = Map::new();

		for (bit, key) in [
			(0, "text"),
			(1, "source"),
			(2, "placeholder"),
			(3, "value"),
			(4, "accessibility_label"),
		] {
			if has(bit) {
				props.insert(key.into(), self.string().into());
			}
		}

		for (bit, key) in [(5, "color"), (6, "background"), (7, "border_color")] {
			if has(bit) {
				props.insert(key.into(), self.u32().into());
			}
		}

		for (bit, key) in [(8, "enabled"), (9, "hidden"), (10, "clip")] {
			if has(bit) {
				props.insert(key.into(), (self.u8() != 0).into());
			}
		}

		for (bit, key) in [
			(11, "corner_radius"),
			(12, "border_width"),
			(13, "opacity"),
			(14, "font_size"),
		] {
			if has(bit) {
				props.insert(key.into(), self.f32().into());
			}
		}

		if has(15) {
			props.insert("font_weight".into(), self.font_weight().into());
		}

		if has(16) {
			let align = ["start", "center", "end"][self.u8() as usize];
			props.insert("text_align".into(), align.into());
		}

		if has(17) {
			props.insert(
				"transform".into(),
				serde_json::to_value(self.transform()).unwrap(),
			);
		}

		if has(18) {
			props.insert(
				"animation".into(),
				serde_json::to_value(self.animation()).unwrap(),
			);
		}

		self.props_extended(present, &mut props);
		Value::Object(props)
	}

	fn props_extended(&mut self, present: u32, props: &mut Map<String, Value>) {
		let has = |bit: u32| present & (1 << bit) != 0;

		if has(19) {
			let dir = ["Ltr", "Rtl"][self.u8() as usize];
			props.insert("direction".into(), dir.into());
		}

		if has(20) {
			props.insert("italic".into(), (self.u8() != 0).into());
		}

		if has(21) {
			let height = match self.u8() {
				0 => json!({ "relative": self.f32() }),
				1 => json!({ "fixed": self.f32() }),
				tag => panic!("unknown line_height {tag}"),
			};

			props.insert("line_height".into(), height);
		}

		if has(22) {
			let family = match self.u8() {
				0 => json!("system"),
				1 => json!({ "declared": self.u32() }),
				tag => panic!("unknown font_family {tag}"),
			};

			props.insert("font_family".into(), family);
		}

		if has(23) {
			props.insert("checked".into(), (self.u8() != 0).into());
		}

		if has(24) {
			props.insert("running".into(), (self.u8() != 0).into());
		}

		if has(25) {
			props.insert(
				"border_widths".into(),
				json!({
					"top": self.f32(),
					"right": self.f32(),
					"bottom": self.f32(),
					"left": self.f32(),
				}),
			);
		}

		if has(26) {
			props.insert("spans".into(), self.spans());
		}

		if has(27) {
			props.insert("id".into(), self.string().into());
		}

		if has(28) {
			let mut offset = Map::new();
			offset.insert("x".into(), self.f32().into());
			offset.insert("y".into(), self.f32().into());

			if self.u8() != 0 {
				offset.insert("animated".into(), true.into());
			}

			props.insert("scroll_offset".into(), Value::Object(offset));
		}

		if has(29) {
			props.insert("focused".into(), (self.u8() != 0).into());
		}

		if has(30) {
			self.props_ext(props);
		}

		if has(31) {
			let Value::Object(rest) = serde_json::from_str(&self.string()).unwrap() else {
				panic!("the rest of the props is an object");
			};

			for (key, value) in rest {
				assert!(props.insert(key, value).is_none(), "a property sent twice");
			}
		}
	}

	fn props_ext(&mut self, props: &mut Map<String, Value>) {
		let ext = self.u32();
		let has = |bit: u32| ext & (1 << bit) != 0;

		if has(0) {
			props.insert("focus_request".into(), self.u64().into());
		}

		if has(1) {
			let mut overlay = Map::new();
			overlay.insert("open".into(), (self.u8() != 0).into());
			let flags = self.u8();

			if flags & 1 != 0 {
				overlay.insert("anchor".into(), self.string().into());
			}

			if flags & 2 != 0 {
				let placement = [
					"below_start",
					"below",
					"below_end",
					"above_start",
					"above",
					"above_end",
				][self.u8() as usize];

				overlay.insert("placement".into(), placement.into());
			}

			if flags & 4 != 0 {
				overlay.insert("initial_focus".into(), self.string().into());
			}

			props.insert("overlay".into(), Value::Object(overlay));
		}

		if has(2) {
			let mut slider = Map::new();
			slider.insert("min".into(), self.f64().into());
			slider.insert("max".into(), self.f64().into());
			slider.insert("value".into(), self.f64().into());

			if self.u8() != 0 {
				slider.insert("step".into(), self.f64().into());
			}

			props.insert("slider".into(), Value::Object(slider));
		}

		if has(3) {
			let progress = match self.u8() {
				0 => json!("indeterminate"),
				1 => json!({ "determinate": self.f64() }),
				tag => panic!("unknown progress {tag}"),
			};

			props.insert("progress".into(), progress);
		}

		if has(4) {
			props.insert("read_only".into(), (self.u8() != 0).into());
		}

		if has(5) {
			props.insert("max_length".into(), self.u32().into());
		}

		if has(6) {
			props.insert("autocorrect".into(), (self.u8() != 0).into());
		}

		if has(7) {
			props.insert("autocomplete".into(), self.string().into());
		}

		if has(8) {
			let kb = [
				"text",
				"email",
				"number",
				"decimal",
				"phone",
				"url",
				"search",
				"date",
				"time",
				"date_time",
			][self.u8() as usize];
			props.insert("keyboard".into(), kb.into());
		}

		if has(9) {
			let cap = ["none", "words", "sentences", "characters"][self.u8() as usize];
			props.insert("capitalize".into(), cap.into());
		}

		if has(10) {
			let label = ["done", "go", "next", "search", "send"][self.u8() as usize];
			props.insert("submit_label".into(), label.into());
		}

		if has(11) {
			props.insert("aria".into(), self.aria());
		}

		if has(12) {
			props.insert(
				"content_insets".into(),
				json!({
					"top": self.f32(),
					"right": self.f32(),
					"bottom": self.f32(),
					"left": self.f32(),
				}),
			);
		}
	}

	fn aria(&mut self) -> Value {
		let mask = self.u32();
		let has = |bit: u32| mask & (1 << bit) != 0;
		let mut aria = Map::new();

		if has(0) {
			aria.insert("role".into(), self.str8().into());
		}

		if has(1) {
			aria.insert("aria_level".into(), self.u32().into());
		}

		if has(2) {
			aria.insert("aria_hidden".into(), (self.u8() != 0).into());
		}

		if has(3) {
			let live = ["off", "polite", "assertive"][self.u8() as usize];

			aria.insert("aria_live".into(), live.into());
		}

		if has(4) {
			aria.insert("aria_live_text".into(), self.string().into());
		}

		if has(5) {
			aria.insert("aria_expanded".into(), (self.u8() != 0).into());
		}

		if has(6) {
			aria.insert("aria_selected".into(), (self.u8() != 0).into());
		}

		if has(7) {
			let checked = ["false", "true", "mixed"][self.u8() as usize];
			aria.insert("aria_checked".into(), checked.into());
		}

		if has(8) {
			let pressed = ["false", "true", "mixed"][self.u8() as usize];
			aria.insert("aria_pressed".into(), pressed.into());
		}

		if has(9) {
			aria.insert("aria_busy".into(), (self.u8() != 0).into());
		}

		if has(10) {
			let invalid = ["false", "true", "grammar", "spelling"][self.u8() as usize];
			aria.insert("aria_invalid".into(), invalid.into());
		}

		if has(11) {
			aria.insert("aria_required".into(), (self.u8() != 0).into());
		}

		if has(12) {
			aria.insert("aria_read_only".into(), (self.u8() != 0).into());
		}

		if has(13) {
			aria.insert("aria_modal".into(), (self.u8() != 0).into());
		}

		if has(14) {
			let current =
				["false", "true", "page", "step", "location", "date", "time"][self.u8() as usize];
			aria.insert("aria_current".into(), current.into());
		}

		if has(15) {
			aria.insert("aria_pos_in_set".into(), self.u32().into());
		}

		if has(16) {
			aria.insert("aria_set_size".into(), self.u32().into());
		}

		if has(17) {
			aria.insert("aria_description".into(), self.string().into());
		}

		if has(18) {
			aria.insert("aria_role_description".into(), self.string().into());
		}

		if has(19) {
			aria.insert("aria_value_text".into(), self.string().into());
		}

		if has(20) {
			aria.insert("tab_index".into(), self.i32().into());
		}

		Value::Object(aria)
	}

	fn spans(&mut self) -> Value {
		let count = self.u16();
		let mut spans = Vec::with_capacity(usize::from(count));

		for _ in 0..count {
			let mut span = Map::new();
			span.insert("text".into(), self.string().into());
			let flags = self.u8();

			if flags & 1 != 0 {
				span.insert("color".into(), self.u32().into());
			}

			if flags & 2 != 0 {
				span.insert("background".into(), self.u32().into());
			}

			if flags & 4 != 0 {
				span.insert("font_weight".into(), self.font_weight().into());
			}

			if flags & 8 != 0 {
				span.insert("italic".into(), (self.u8() != 0).into());
			}

			spans.push(Value::Object(span));
		}

		Value::Array(spans)
	}
}

/// Reads a binary transaction back into the JSON transaction's shape, the
/// reference the Swift and Kotlin decoders are held to.
fn decode(bytes: &[u8]) -> Value {
	let mut reader = Reader(bytes);
	assert_eq!(reader.take(4), super::MAGIC);
	let root = i64::from_le_bytes(reader.take(8).try_into().unwrap());
	let count = reader.u32();
	let mutations: Vec<Value> = (0..count)
		.map(|_| match reader.u8() {
			1 => {
				let id = reader.u32();
				let len = usize::from(reader.u8());
				let kind = String::from_utf8(reader.take(len).to_vec()).unwrap();
				json!({ "Create": { "id": id, "kind": kind, "props": reader.props() } })
			}
			2 => json!({ "UpdateProps": { "id": reader.u32(), "props": reader.props() } }),
			3 => {
				json!({ "UpdateLayout": {
						"id": reader.u32(), "x": reader.f32(), "y": reader.f32(),
						"width": reader.f32(), "height": reader.f32(),
					} })
			}
			4 => {
				json!({ "InsertChild": {
						"parent": reader.u32(), "child": reader.u32(), "index": reader.u32(),
					} })
			}
			5 => json!({ "RemoveChild": { "parent": reader.u32(), "child": reader.u32() } }),
			6 => json!({ "Delete": { "id": reader.u32() } }),
			op => panic!("unknown mutation {op}"),
		})
		.collect();
	assert!(reader.0.is_empty(), "trailing bytes");

	json!({
		"version": 1,
		"root": if root < 0 { Value::Null } else { root.into() },
		"mutations": mutations,
	})
}

/// Every typed property, properties sent in the JSON form, and every kind of
/// mutation.
#[expect(
	clippy::too_many_lines,
	reason = "fixture populates every typed property and mutation kind in one sample"
)]
fn sample() -> (Option<usize>, Vec<Mutation>) {
	let mut yoga = Yoga::new();
	let ids: Vec<NodeId> = (0..5).map(|_| yoga.create_node()).collect();
	let full = NativeProps {
		text: Some("Card 7 — ✓".into()),
		color: Some(Color(0x1122_33ff)),
		background: Some(Color(0xffff_ff00)),
		enabled: Some(false),
		hidden: Some(true),
		clip: Some(true),
		corner_radius: Some(8.5),
		font_size: Some(13.0),
		font_weight: Some(FontWeight::Semibold),
		text_align: Some(TextAlign::End),
		direction: Some(leptoskit_yoga::Direction::Rtl),
		italic: Some(true),
		rare: leptoskit_native::RareProps {
			source: Some("file:///image.png".into()),
			accessibility_label: Some("Seventh card".into()),
			border_color: Some(Color(0x0000_0080)),
			border_width: Some(1.0),
			opacity: Some(0.25),
			id: Some("card-7".into()),
			line_height: Some(leptoskit_native::LineHeight::Relative(1.5)),
			font_family: Some(leptoskit_native::FontFamily::Declared(2)),
			placeholder: Some("Search".into()),
			value: Some("typed".into()),
			checked: Some(true),
			running: Some(false),
			border_widths: Some(leptoskit_native::BorderWidths {
				top: 1.0,
				right: 2.0,
				bottom: 3.0,
				left: 4.0,
			}),
			content_insets: Some(leptoskit_yoga::Rect {
				top: 5.0,
				right: 6.0,
				bottom: 7.0,
				left: 8.0,
			}),
			spans: Some(vec![
				leptoskit_native::TextSpan::new("Card ")
					.color(Color(0x2233_44ff))
					.weight(FontWeight::Bold),
				leptoskit_native::TextSpan::new("7")
					.background(Color(0xffee_00ff))
					.italic(),
			]),
			scroll_offset: Some(ScrollOffset::new(0.0, 120.5).animated()),
			transform: Some(
				Transform::IDENTITY
					.translated(Offset::percent(-50.0), Offset::points(4.5))
					.rotated(15.0),
			),
			animation: Some(Box::new(Animation {
				transition: Some(
					Transition::new(Properties::OPACITY | Properties::TRANSFORM).delay(20.0),
				),
				keyframes: Some(Keyframes::bounce().alternate()),
				entering: Some(Presence::fade().slide_by(0.0, 16.0)),
				exiting: Some(Presence::slide(Edge::Left).spring(Spring::SNAPPY)),
				layout: Some(Curve::spring(Spring::DEFAULT)),
			})),
			..leptoskit_native::RareProps::default()
		}
		.into(),
	};
	let mutations = vec![
		Mutation::Create {
			id: ids[0],
			kind: NativeKind::ScrollView,
			props: Box::new(NativeProps::default()),
		},
		Mutation::Create {
			id: ids[1],
			kind: NativeKind::Text,
			props: Box::new(full),
		},
		Mutation::Create {
			id: ids[2],
			kind: NativeKind::Custom("map_view"),
			props: Box::new(NativeProps::text("only text")),
		},
		Mutation::Create {
			id: ids[4],
			kind: NativeKind::PasswordInput,
			props: Box::new(NativeProps {
				rare: leptoskit_native::RareProps {
					aria: Some(Box::new(leptoskit_native::aria::Aria {
						role: Some(leptoskit_native::aria::Role::ListItem),
						level: Some(2),
						hidden: Some(false),
						live: Some(leptoskit_native::aria::Live::Polite),
						live_text: Some("Updated".into()),
						expanded: Some(true),
						selected: Some(true),
						checked: Some(leptoskit_native::aria::Tristate::Mixed),
						pressed: Some(leptoskit_native::aria::Tristate::True),
						busy: Some(false),
						invalid: Some(leptoskit_native::aria::Invalid::Spelling),
						required: Some(true),
						read_only: Some(false),
						modal: Some(true),
						current: Some(leptoskit_native::aria::Current::Page),
						pos_in_set: Some(7),
						set_size: Some(100),
						description: Some("Password field".into()),
						role_description: Some("item".into()),
						value_text: Some("strong".into()),
						tab_index: Some(0),
						..leptoskit_native::aria::Aria::default()
					})),
					placeholder: Some("Password".into()),
					autocomplete: Some("new-password".into()),
					focused: Some(true),
					focus_request: Some(42),
					read_only: Some(false),
					max_length: Some(64),
					autocorrect: Some(false),
					keyboard: Some(leptoskit_native::Keyboard::Email),
					capitalize: Some(leptoskit_native::Capitalize::Words),
					submit_label: Some(leptoskit_native::SubmitLabel::Send),
					slider: Some(
						leptoskit_native::SliderState::new(0.0, 100.0, 25.0, Some(5.0)).unwrap(),
					),
					progress: Some(leptoskit_native::Progress::Determinate(
						leptoskit_native::ProgressValue::new(0.75).unwrap(),
					)),
					overlay: Some(leptoskit_native::Overlay {
						open: true,
						anchor: Some("card-7".into()),
						placement: leptoskit_native::Placement::AboveEnd,
						initial_focus: Some("card-7".into()),
					}),
					extra: std::collections::BTreeMap::from([(
						"focus_ring".into(),
						leptoskit_native::PropValue::Str("drawn".into()),
					)]),
					..leptoskit_native::RareProps::default()
				}
				.into(),
				..NativeProps::default()
			}),
		},
		Mutation::UpdateProps {
			id: ids[2],
			props: Box::new(NativeProps {
				font_weight: Some(FontWeight::Bold),
				text_align: Some(TextAlign::Center),
				..NativeProps::default()
			}),
		},
		Mutation::UpdateLayout {
			id: ids[1],
			x: 16.0,
			y: -2.5,
			width: 358.25,
			height: 17.0,
		},
		Mutation::InsertChild {
			parent: ids[0],
			child: ids[1],
			index: 0,
		},
		Mutation::RemoveChild {
			parent: ids[0],
			child: ids[3],
		},
		Mutation::Delete { id: ids[3] },
	];
	(Some(ids[0].index()), mutations)
}

fn json_transaction(root: Option<usize>, mutations: &[Mutation]) -> Value {
	json!({ "version": 1, "root": root, "mutations": mutations })
}

#[test]
fn the_binary_transaction_carries_exactly_what_the_json_one_does() {
	let (root, mutations) = sample();
	let bytes = encode(root, &mutations, usize::MAX).unwrap();

	assert_eq!(decode(&bytes), json_transaction(root, &mutations));
	let empty = encode(None, &[], usize::MAX).unwrap();
	assert_eq!(empty.len(), 16, "the smallest transaction is its header");
	assert_eq!(decode(&empty), json_transaction(None, &[]));
}

#[test]
fn virtual_list_rows_with_id_aria_and_scroll_offset_avoid_rest_json() {
	let mut yoga = Yoga::new();
	let mut mutations = Vec::with_capacity(1_001);
	mutations.push(Mutation::Create {
		id: yoga.create_node(),
		kind: NativeKind::ScrollView,
		props: Box::new(NativeProps {
			rare: leptoskit_native::RareProps {
				id: Some("feed".into()),
				scroll_offset: Some(ScrollOffset::new(0.0, 2_400.0)),
				..leptoskit_native::RareProps::default()
			}
			.into(),
			..NativeProps::default()
		}),
	});

	for i in 0..1_000_u32 {
		mutations.push(Mutation::Create {
			id: yoga.create_node(),
			kind: NativeKind::View,
			props: Box::new(NativeProps {
				rare: leptoskit_native::RareProps {
					id: Some(format!("row-{i}")),
					aria: Some(Box::new(leptoskit_native::aria::Aria {
						role: Some(leptoskit_native::aria::Role::ListItem),
						pos_in_set: Some(i + 1),
						set_size: Some(1_000),
						..leptoskit_native::aria::Aria::default()
					})),
					..leptoskit_native::RareProps::default()
				}
				.into(),
				..NativeProps::default()
			}),
		});
	}

	let bin = encode(Some(0), &mutations, usize::MAX).unwrap();
	let json = serde_json::to_vec(&json_transaction(Some(0), &mutations)).unwrap();
	assert!(!bin.windows(6).any(|w| w == b"\"aria\""));
	assert!(!bin.windows(15).any(|w| w == b"\"scroll_offset\""));
	assert!(
		bin.len() * 2 < json.len(),
		"expected binary ({} B) to be >2x smaller than JSON ({} B)",
		bin.len(),
		json.len()
	);
	assert_eq!(decode(&bin), json_transaction(Some(0), &mutations));
}

#[test]
fn binary_encoding_eliminates_rest_json_and_shrinks_wire_bytes() {
	let mut yoga = Yoga::new();
	let mutations: Vec<Mutation> = (0..1_000)
		.map(|i| Mutation::Create {
			id: yoga.create_node(),
			kind: NativeKind::Text,
			props: Box::new(NativeProps {
				text: Some(format!("Row {i}")),
				direction: Some(leptoskit_yoga::Direction::Ltr),
				italic: Some(i % 2 == 0),
				font_size: Some(15.0),
				color: Some(Color(0x1118_27ff)),
				rare: leptoskit_native::RareProps {
					line_height: Some(leptoskit_native::LineHeight::Relative(1.4)),
					font_family: Some(leptoskit_native::FontFamily::System),
					border_widths: Some(leptoskit_native::BorderWidths {
						top: 0.0,
						right: 0.0,
						bottom: 1.0,
						left: 0.0,
					}),
					spans: Some(vec![
						leptoskit_native::TextSpan::new("Row ").weight(FontWeight::Semibold),
						leptoskit_native::TextSpan::new(i.to_string()),
					]),
					..leptoskit_native::RareProps::default()
				}
				.into(),
				..NativeProps::default()
			}),
		})
		.collect();

	let bin = encode(Some(0), &mutations, usize::MAX).unwrap();
	let json = serde_json::to_vec(&json_transaction(Some(0), &mutations)).unwrap();
	// No mutation should have set the JSON fallback REST bit (bit 31).
	assert!(!bin.windows(11).any(|w| w == b"\"direction\""));
	assert!(
		bin.len() * 3 < json.len(),
		"expected binary ({} B) to be >3x smaller than JSON ({} B)",
		bin.len(),
		json.len()
	);
	assert_eq!(decode(&bin), json_transaction(Some(0), &mutations));
}

/// A Mac window reads its tooltips and what to track from the JSON form.
#[test]
fn pointer_hints_reach_a_window_that_has_a_pointer() {
	let id = Yoga::new().create_node();
	let props = NativeProps {
		rare: leptoskit_native::RareProps {
			tooltip: Some("Rename".into()),
			tracks_hover: Some(leptoskit_native::HoverTracking::Style),
			tracks_context_menu: Some(true),
			..Default::default()
		}
		.into(),
		..NativeProps::default()
	};
	let mutations = [Mutation::UpdateProps {
		id,
		props: Box::new(props),
	}];
	let sent = decode(&encode(None, &mutations, usize::MAX).unwrap());
	assert_eq!(sent, json_transaction(None, &mutations));
	assert_eq!(
		sent["mutations"][0]["UpdateProps"]["props"],
		json!({
			"tooltip": "Rename",
			"tracks_hover": "style",
			"tracks_context_menu": true,
		})
	);
}

#[test]
fn partial_animations_carry_only_their_parts() {
	let mut yoga = Yoga::new();
	let id = yoga.create_node();
	// A counted sequence on a linear curve, a keyframe without its own
	// easing, an opacity-only look, and neither a transition nor a layout
	// curve.
	let animation = Animation {
		keyframes: Some(
			Keyframes::new(
				400.0,
				[
					Keyframe::at(0.5).opacity(0.2),
					Keyframe::at(1.0)
						.transform(Transform::rotate(90.0))
						.easing(Easing::EASE_OUT),
				],
			)
			.repeat(3.0)
			.easing(Easing::Linear),
		),
		exiting: Some(Presence::fade().duration(120.0).easing(Easing::Linear)),
		..Animation::default()
	};
	let mutations = vec![Mutation::Create {
		id,
		kind: NativeKind::View,
		props: Box::new(NativeProps {
			rare: leptoskit_native::RareProps {
				animation: Some(Box::new(animation)),
				..leptoskit_native::RareProps::default()
			}
			.into(),
			..NativeProps::default()
		}),
	}];
	let bytes = encode(Some(id.index()), &mutations, usize::MAX).unwrap();

	assert_eq!(
		decode(&bytes),
		json_transaction(Some(id.index()), &mutations)
	);
}

#[test]
fn every_weight_and_a_line_height_cross_in_the_binary_transaction() {
	let mut yoga = Yoga::new();
	let mutations = FontWeight::ALL
		.into_iter()
		.map(|weight| Mutation::Create {
			id: yoga.create_node(),
			kind: NativeKind::Text,
			props: Box::new(NativeProps {
				font_weight: Some(weight),
				rare: leptoskit_native::RareProps {
					line_height: Some(leptoskit_native::LineHeight::Relative(1.25)),
					..leptoskit_native::RareProps::default()
				}
				.into(),
				..NativeProps::text("Weighed")
			}),
		})
		.collect::<Vec<_>>();
	let bytes = encode(None, &mutations, usize::MAX).unwrap();

	assert_eq!(decode(&bytes), json_transaction(None, &mutations));
}

#[test]
fn the_binary_transaction_stops_at_its_byte_limit() {
	let (root, mutations) = sample();
	let bytes = encode(root, &mutations, usize::MAX).unwrap();

	assert_eq!(encode(root, &mutations, bytes.len()).unwrap(), bytes);
	assert!(encode(root, &mutations, bytes.len() - 1).is_err());
}

/// The Kotlin form of the fixture: Android's instrumented tests run on a
/// device, where the repository's files are out of reach.
fn kotlin_fixture(bytes: &[u8], json: &str) -> String {
	use base64::Engine as _;

	format!(
		"@file:Suppress(\"ktlint:standard:max-line-length\")\n\npackage \
		 dev.leptoskit.mobile\n\n// Written by the bridge's `binary` tests; rerun them with\n// \
		 LEPTOSKIT_UPDATE_FIXTURES=1 after changing the format.\n\n/** The sample render \
		 transaction in the binary form, base64 encoded. */\ninternal const val \
		 RENDER_TRANSACTION_BINARY = \"{}\"\n\n/** The same transaction in the JSON form. \
		 */\ninternal const val RENDER_TRANSACTION_JSON = \"\"\"{}\"\"\"\n",
		base64::engine::general_purpose::STANDARD.encode(bytes),
		json
	)
}

/// The shared fixture the Swift and Kotlin decoders read: the sample in both
/// forms. `LEPTOSKIT_UPDATE_FIXTURES=1` rewrites it after a format change.
#[test]
fn the_platform_decoders_fixture_matches_the_encoder() {
	let (root, mutations) = sample();
	let bytes = encode(root, &mutations, usize::MAX).unwrap();
	let json = serde_json::to_vec_pretty(&json_transaction(root, &mutations)).unwrap();
	let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
	let binary_path = directory.join("render-transaction.bin");
	let json_path = directory.join("render-transaction.json");
	let kotlin_path =
		PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("android-tests/RenderBatchFixture.kt");

	let kotlin = kotlin_fixture(
		&bytes,
		&serde_json::to_string(&json_transaction(root, &mutations)).unwrap(),
	);

	if std::env::var_os("LEPTOSKIT_UPDATE_FIXTURES").is_some() {
		std::fs::create_dir_all(&directory).unwrap();
		std::fs::write(&binary_path, &bytes).unwrap();
		std::fs::write(&json_path, &json).unwrap();
		std::fs::write(&kotlin_path, &kotlin).unwrap();
	}

	assert_eq!(
		std::fs::read_to_string(&kotlin_path).unwrap(),
		kotlin,
		"rerun with LEPTOSKIT_UPDATE_FIXTURES=1 after changing the format"
	);

	assert_eq!(
		std::fs::read(&binary_path).unwrap(),
		bytes,
		"rerun with LEPTOSKIT_UPDATE_FIXTURES=1 after changing the format"
	);
	assert_eq!(
		serde_json::from_slice::<Value>(&std::fs::read(&json_path).unwrap()).unwrap(),
		json_transaction(root, &mutations)
	);
}

/// The record counts keyframes in one byte.
#[test]
fn more_keyframes_than_the_record_counts_are_thinned_out() {
	let id = Yoga::new().create_node();
	let frames = 1_001_u16;
	let animation = Animation {
		keyframes: Some(Keyframes::new(
			400.0,
			(0..frames).map(|frame| Keyframe::at(f32::from(frame) / 1_000.0).opacity(0.5)),
		)),
		..Animation::default()
	};
	let mutations = [Mutation::UpdateProps {
		id,
		props: Box::new(NativeProps {
			rare: leptoskit_native::RareProps {
				animation: Some(Box::new(animation)),
				..Default::default()
			}
			.into(),
			..NativeProps::default()
		}),
	}];
	let sent = decode(&encode(None, &mutations, usize::MAX).unwrap());
	let frames = sent["mutations"][0]["UpdateProps"]["props"]["animation"]["keyframes"]["frames"]
		.as_array()
		.unwrap()
		.clone();
	let offsets: Vec<f64> = frames
		.iter()
		.map(|frame| frame["offset"].as_f64().unwrap())
		.collect();
	assert_eq!(offsets.len(), 255);
	assert_eq!((offsets[0], offsets[254]), (0.0, 1.0));
	assert!(offsets.is_sorted_by(|before, after| before < after));
}

/// The record counts spans in two bytes.
#[test]
fn more_spans_than_the_record_counts_ride_in_json() {
	let id = Yoga::new().create_node();
	let mutations = [Mutation::UpdateProps {
		id,
		props: Box::new(NativeProps {
			rare: leptoskit_native::RareProps {
				spans: Some(vec![leptoskit_native::TextSpan::new("a"); 70_000]),
				..Default::default()
			}
			.into(),
			..NativeProps::default()
		}),
	}];
	assert_eq!(
		decode(&encode(None, &mutations, usize::MAX).unwrap()),
		json_transaction(None, &mutations)
	);
}

fn legacy_rest_props(props: &NativeProps) -> NativeProps {
	let mut rest = props.clone();
	rest.text = None;
	rest.source = None;
	rest.placeholder = None;
	rest.value = None;
	rest.accessibility_label = None;
	rest.color = None;
	rest.background = None;
	rest.border_color = None;
	rest.enabled = None;
	rest.hidden = None;
	rest.clip = None;
	rest.corner_radius = None;
	rest.border_width = None;
	rest.opacity = None;
	rest.font_size = None;
	rest.font_weight = None;
	rest.text_align = None;
	rest.transform = None;
	rest.animation = None;
	rest.direction = None;
	rest.italic = None;
	rest.line_height = None;
	rest.font_family = None;
	rest.checked = None;
	rest.running = None;
	rest.border_widths = None;
	rest.id = None;
	rest.scroll_offset = None;
	rest.focused = None;
	rest.focus_request = None;
	rest.overlay = None;
	rest.slider = None;
	rest.progress = None;
	rest.read_only = None;
	rest.autocorrect = None;
	rest.autocomplete = None;
	rest.keyboard = None;
	rest.capitalize = None;
	rest.submit_label = None;
	rest.content_insets = None;

	if !super::POINTER_HOST {
		rest.tooltip = None;
		rest.tracks_hover = None;
		rest.tracks_context_menu = None;
	}

	if super::spans_use_binary(rest.spans.as_deref()) {
		rest.spans = None;
	}

	if super::max_length_uses_binary(rest.max_length) {
		rest.max_length = None;
	}

	if super::aria_uses_binary(rest.aria.as_deref()) {
		rest.aria = None;
	}

	rest
}

fn populated_props_with_rare_fields() -> NativeProps {
	let rive = leptoskit_rive::Playback::new(
		leptoskit_rive::Asset::new(b"RIVE\x07\x00\x00\x00scene").unwrap(),
	);
	NativeProps {
		text: Some("Typed text".into()),
		color: Some(Color(0x1122_33ff)),
		background: Some(Color(0xffee_ddff)),
		enabled: Some(true),
		hidden: Some(false),
		clip: Some(true),
		corner_radius: Some(6.0),
		font_size: Some(15.0),
		font_weight: Some(FontWeight::Bold),
		text_align: Some(TextAlign::Center),
		direction: Some(leptoskit_yoga::Direction::Ltr),
		italic: Some(true),
		rare: leptoskit_native::RareProps {
			// Typed fields that must be omitted from the JSON rest payload.
			source: Some("https://example.invalid/avatar.png".into()),
			accessibility_label: Some("Profile".into()),
			id: Some("profile-card".into()),
			border_width: Some(2.0),
			border_color: Some(Color(0x4455_66ff)),
			opacity: Some(0.9),
			line_height: Some(leptoskit_native::LineHeight::Fixed(20.0)),
			font_family: Some(leptoskit_native::FontFamily::Declared(1)),
			placeholder: Some("Enter name".into()),
			value: Some("Ada".into()),
			transform: Some(Transform::rotate(12.0)),
			animation: Some(Box::new(Animation {
				layout: Some(Curve::spring(Spring::SNAPPY)),
				..Animation::default()
			})),
			checked: Some(true),
			running: Some(false),
			border_widths: Some(leptoskit_native::BorderWidths {
				top: 1.0,
				right: 2.0,
				bottom: 3.0,
				left: 4.0,
			}),
			scroll_offset: Some(ScrollOffset::new(4.0, 8.0)),
			focused: Some(true),
			focus_request: Some(7),
			overlay: Some(leptoskit_native::Overlay {
				open: true,
				anchor: Some("profile-card".into()),
				placement: leptoskit_native::Placement::Below,
				initial_focus: None,
			}),
			slider: Some(leptoskit_native::SliderState::new(0.0, 10.0, 5.0, Some(1.0)).unwrap()),
			progress: Some(leptoskit_native::Progress::Indeterminate),
			read_only: Some(false),
			autocorrect: Some(true),
			autocomplete: Some("name".into()),
			keyboard: Some(leptoskit_native::Keyboard::Text),
			capitalize: Some(leptoskit_native::Capitalize::Words),
			submit_label: Some(leptoskit_native::SubmitLabel::Done),
			content_insets: Some(leptoskit_yoga::Rect {
				top: 1.0,
				right: 2.0,
				bottom: 3.0,
				left: 4.0,
			}),
			// Conditionally typed fields configured to ride in the JSON rest payload.
			aria: Some(Box::new(leptoskit_native::aria::Aria {
				role: Some(leptoskit_native::aria::Role::Button),
				controls: vec!["panel-1".into()],
				..Default::default()
			})),
			spans: Some(vec![
				leptoskit_native::TextSpan::new("Docs").href("https://leptoskit.dev"),
			]),
			max_length: usize::try_from(u64::from(u32::MAX) + 1).ok(),
			// Non-typed rare fields that always ride in the JSON rest payload.
			rive: Some(Box::new(rive)),
			scene3d: Some(11),
			canvas: Some(12),
			video: Some(13),
			camera: Some(14),
			map: Some(15),
			live_photo: Some(16),
			canvist_editor: Some(17),
			backdrop: Some(leptoskit_native::Backdrop::glass()),
			radio_group: Some(leptoskit_native::RadioGroup::new("plan").unwrap()),
			select_options: Some(vec![
				leptoskit_native::SelectOption::new("pro", "Pro").group("Paid"),
			]),
			drawing: Some(leptoskit_native::Drawing::new(
				leptoskit_native::ViewBox::UNIT,
			)),
			reveal: Some(leptoskit_native::RevealRequest {
				serial: 9,
				align: leptoskit_native::ScrollAlign::Center,
			}),
			appearance: Some(leptoskit_native::Appearance::Dark),
			corner_radii: Some(leptoskit_native::CornerRadii {
				top_left: 4.0,
				top_right: 6.0,
				bottom_right: 8.0,
				bottom_left: 10.0,
			}),
			box_shadow: Some(leptoskit_native::BoxShadow::new(
				1.0,
				2.0,
				6.0,
				0.5,
				Color(0x0000_0040),
			)),
			z_index: Some(42),
			theme_vars: Some(std::collections::BTreeMap::from([(
				"--brand".into(),
				"#123456".into(),
			)])),
			tooltip: Some("Open profile".into()),
			tracks_hover: Some(leptoskit_native::HoverTracking::Handler),
			tracks_context_menu: Some(true),
			extra: std::collections::BTreeMap::from([(
				"cursor".into(),
				leptoskit_native::PropValue::Str("pointer".into()),
			)]),
			motion: None,
		}
		.into(),
	}
}

#[test]
fn encode_rest_matches_legacy_clone_and_null_json_exactly() {
	let props = populated_props_with_rare_fields();
	let expected_rest = legacy_rest_props(&props);
	let actual_json = super::encode_rest(&props).unwrap().unwrap();
	let legacy_json = serde_json::to_string(&expected_rest).unwrap();
	assert_eq!(actual_json, legacy_json);

	let round_tripped: NativeProps = serde_json::from_str(&actual_json).unwrap();
	assert_eq!(round_tripped, expected_rest);
	assert!(round_tripped.text.is_none());
	assert!(round_tripped.source.is_none());
	assert!(round_tripped.animation.is_none());

	// When conditional fields fit in the binary record, they are omitted from
	// `rest` while other rare fields still serialize identically.
	let mut binary_conditionals = props;
	binary_conditionals.aria = Some(Box::new(leptoskit_native::aria::Aria {
		role: Some(leptoskit_native::aria::Role::ListItem),
		..Default::default()
	}));
	binary_conditionals.spans = Some(vec![leptoskit_native::TextSpan::new("plain")]);
	binary_conditionals.max_length = Some(128);
	let expected_conditional = legacy_rest_props(&binary_conditionals);
	let actual_conditional = super::encode_rest(&binary_conditionals).unwrap().unwrap();
	assert_eq!(
		actual_conditional,
		serde_json::to_string(&expected_conditional).unwrap()
	);
	let round_tripped: NativeProps = serde_json::from_str(&actual_conditional).unwrap();
	assert_eq!(round_tripped, expected_conditional);
	assert!(round_tripped.aria.is_none());
	assert!(round_tripped.spans.is_none());
	assert!(round_tripped.max_length.is_none());
}
