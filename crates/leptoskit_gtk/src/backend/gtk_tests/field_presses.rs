//! GTK focuses a field, places its caret and selects by dragging only in the
//! text inside it, so the space around the text belongs to the text.

use super::*;

/// How large each field is.
const WIDTH: i32 = 200;
const HEIGHT: i32 = 44;

const EVEN: Rect<f32> = Rect {
	top: 12.0,
	right: 16.0,
	bottom: 12.0,
	left: 16.0,
};

struct Look {
	insets: Option<Rect<f32>>,
	/// Whether the app draws the field, not the theme.
	drawn: bool,
}

const LOOKS: [Look; 6] = [
	Look {
		insets: Some(EVEN),
		drawn: true,
	},
	Look {
		insets: Some(EVEN),
		drawn: false,
	},
	Look {
		insets: Some(Rect { top: 20.0, ..EVEN }),
		drawn: true,
	},
	Look {
		insets: Some(Rect {
			bottom: 20.0,
			..EVEN
		}),
		drawn: true,
	},
	Look {
		insets: None,
		drawn: true,
	},
	Look {
		insets: None,
		drawn: false,
	},
];

impl Look {
	/// The border that the theme draws around a field of its own.
	fn edge(&self) -> i32 {
		i32::from(!self.drawn)
	}
}

/// A field in a window, as GTK placed it.
struct Shown {
	window: gtk::Window,
	frame: gtk::Widget,
	entry: gtk::Widget,
	text: gtk::Text,
	/// Which field this is, for a check that fails.
	name: String,
}

pub(super) fn a_press_anywhere_in_a_field_reaches_its_text() {
	for kind in [
		NativeKind::TextInput,
		NativeKind::PasswordInput,
		NativeKind::NumberInput,
	] {
		for look in &LOOKS {
			let field = show(kind, look);
			field.answers_every_press(look.edge());
			field.keeps_its_text_in_the_middle(look);
			field.starts_at_its_edge(look.edge());
			field.window.destroy();
		}
	}
}

fn show(kind: NativeKind, look: &Look) -> Shown {
	let mut yoga = Yoga::new();
	let [root, field] = std::array::from_fn(|_| yoga.create_node());
	let mut backend = GtkBackend::new();
	let mut props = NativeProps {
		text: Some("12345".into()),
		background: look.drawn.then_some(Color(0xffff_ffff)),
		..NativeProps::default()
	};
	props.content_insets = look.insets;
	batch(
		&mut backend,
		[
			create(root, NativeKind::View, NativeProps::default()),
			create(field, kind, props),
			Mutation::InsertChild {
				parent: root,
				child: field,
				index: 0,
			},
			layout(root, 0.0, 100.0),
			layout(field, 20.0, HEIGHT as f32),
		],
	);
	let window = backend
		.open_window(root, "Presses", WIDTH, 100)
		.expect("the root has a frame");
	let text = control::<gtk::Text>(&backend, field);

	while text.width() == 0 {
		gtk::glib::MainContext::default().iteration(true);
	}

	Shown {
		window,
		frame: backend.view(field).expect("the field has a frame"),
		entry: backend.control(field).expect("the field has an entry"),
		text,
		name: format!("{kind:?} {:?} drawn: {}", look.insets, look.drawn),
	}
}

impl Shown {
	fn answers_every_press(&self, edge: i32) {
		for x in [edge, 8, WIDTH / 2, WIDTH - 8, WIDTH - 1 - edge] {
			for y in edge..HEIGHT - edge {
				self.answers_a_press(x, y);
			}
		}
	}

	fn answers_a_press(&self, x: i32, y: i32) {
		let (x, y) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
		let picked = self.frame.pick(x, y, gtk::PickFlags::DEFAULT);
		assert_eq!(
			picked.as_ref(),
			Some(self.text.upcast_ref()),
			"a press at {x}, {y} of {}",
			self.name
		);

		// Dragging above or below the text selects all of it before or after
		// the caret, so every line of the field is level with the text.
		let level = place(&self.frame, &self.text, x as f32, y as f32).y();
		assert!(
			(0.0..self.text.height() as f32).contains(&level),
			"dragging from {x}, {y} of {} is at {level} of the text",
			self.name
		);
	}

	/// In the middle of the space that the insets leave.
	fn keeps_its_text_in_the_middle(&self, look: &Look) {
		let shift = look
			.insets
			.map_or(0.0, |insets| (insets.top - insets.bottom) / 2.0);
		let half = self.text.height() as f32 / 2.0;
		let middle = place(&self.text, &self.frame, 0.0, half).y();
		assert_eq!(middle, HEIGHT as f32 / 2.0 + shift, "{}", self.name);
	}

	/// Assistive technology is told where the entry starts.
	fn starts_at_its_edge(&self, edge: i32) {
		let start = place(&self.entry, &self.frame, 0.0, 0.0);
		let edge = edge as f32;
		assert_eq!((start.x(), start.y()), (edge, edge), "{}", self.name);
	}
}

/// Where a point in one widget is in another.
fn place(
	from: &impl IsA<gtk::Widget>,
	to: &impl IsA<gtk::Widget>,
	x: f32,
	y: f32,
) -> gtk::graphene::Point {
	from.compute_point(to, &gtk::graphene::Point::new(x, y))
		.expect("both widgets are in one window")
}
