//! Widgets drawn by the system from a small layout an app describes in Rust.
//!
//! A widget is not a small window. The app isn't running when the system
//! draws it, so the app publishes a [`Widget`] whenever something it shows
//! changes, and the generated extension (`WidgetKit` on Apple platforms, an
//! App Widget on Android) draws that layout with native views until the next
//! one arrives.
//!
//! ```
//! use leptoskit_plugin_home_widgets::Kind;
//! use leptoskit_plugin_home_widgets::layout::Button;
//! use leptoskit_plugin_home_widgets::layout::Column;
//! use leptoskit_plugin_home_widgets::layout::Icon;
//! use leptoskit_plugin_home_widgets::layout::Layouts;
//! use leptoskit_plugin_home_widgets::layout::Size;
//! use leptoskit_plugin_home_widgets::layout::Spacer;
//! use leptoskit_plugin_home_widgets::layout::Text;
//! use leptoskit_plugin_home_widgets::layout::TextStyle;
//! use leptoskit_plugin_home_widgets::layout::Widget;
//!
//! let small = Column()
//! 	.gap(4)
//! 	.child(Text("Recording").style(TextStyle::Headline))
//! 	.child(Text("4 sources").style(TextStyle::Caption))
//! 	.child(Spacer())
//! 	.child(Button("save.5", "Save 5 min").icon(Icon::Save));
//! let widget = Widget::new(
//! 	Kind::new("status").unwrap(),
//! 	Layouts::new().size(Size::Small, small),
//! )
//! .link("myapp://status");
//! assert!(widget.encode().is_ok());
//! ```

use std::fmt;

use leptoskit_bridge::Bytes;
use leptoskit_bridge::Error;
use leptoskit_bridge::codec::Decoder;
use leptoskit_bridge::codec::Encoder;

use crate::Kind;
use crate::validate_id;
use crate::validate_text;
use crate::validate_url;

/// Version of the encoded [`Widget`], checked by every host.
const VERSION: u32 = 1;
/// Most nodes in one size's layout.
pub const MAX_NODES: usize = 64;
/// Deepest nesting in one size's layout.
pub const MAX_DEPTH: usize = 8;
/// Most dated changes after the first picture.
pub const MAX_CHANGES: usize = 8;
/// Largest gap between a stack's children, in points or `dp`.
pub const MAX_GAP: u32 = 32;
/// Longest text or button label, in UTF-8 bytes.
pub const MAX_TEXT_BYTES: usize = 256;
/// Largest encoded widget. It is above the bridge's usual message size and
/// well below what Android can hand a launcher in one transaction.
pub const MAX_WIDGET_BYTES: usize = 64 * 1024;

/// A colour pair: one for a light surface, one for a dark one. Hosts pick the
/// one that matches the system's appearance when they draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Paint {
	light: u32,
	dark: u32,
}

impl Paint {
	/// `0xRRGGBB` for light and for dark.
	#[must_use]
	pub const fn new(light: u32, dark: u32) -> Self {
		Self {
			light: 0xFF00_0000 | (light & 0x00FF_FFFF),
			dark: 0xFF00_0000 | (dark & 0x00FF_FFFF),
		}
	}

	/// The same `0xRRGGBB` in both.
	#[must_use]
	pub const fn solid(color: u32) -> Self {
		Self::new(color, color)
	}

	/// `0xAARRGGBB` for a light surface.
	#[must_use]
	pub const fn light(self) -> u32 {
		self.light
	}

	/// `0xAARRGGBB` for a dark surface.
	#[must_use]
	pub const fn dark(self) -> u32 {
		self.dark
	}
}

/// The sizes a widget can be placed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u32)]
pub enum Size {
	/// A square: `systemSmall`, or about 2 by 2 cells on Android.
	Small = 0,
	/// Twice as wide: `systemMedium`, or about 4 by 2 cells.
	Medium = 1,
	/// Twice as wide and tall: `systemLarge`, or about 4 by 4 cells.
	Large = 2,
	/// `systemExtraLarge` on an iPad or a Mac.
	ExtraLarge = 3,
	/// One line above the iOS Lock Screen clock.
	LockInline = 4,
	/// A circle on the iOS Lock Screen.
	LockCircular = 5,
	/// A short block on the iOS Lock Screen.
	LockRectangular = 6,
}

impl Size {
	/// Every size, smallest first, with the Lock Screen's last.
	pub const ALL: [Self; 7] = [
		Self::Small,
		Self::Medium,
		Self::Large,
		Self::ExtraLarge,
		Self::LockInline,
		Self::LockCircular,
		Self::LockRectangular,
	];

	fn from_u32(value: u32) -> Result<Self, Error> {
		Self::ALL
			.into_iter()
			.find(|size| *size as u32 == value)
			.ok_or(Error::InvalidArgument)
	}
}

/// How text reads. Hosts map each to the platform's own type scale, so text
/// follows the person's text size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum TextStyle {
	/// Ordinary text.
	#[default]
	Body = 0,
	/// The widget's main line.
	Headline = 1,
	/// A large number or word.
	Display = 2,
	/// Supporting text, dimmer when it has no paint of its own.
	Caption = 3,
	/// Emphasised supporting text, such as a section label.
	Label = 4,
}

impl TextStyle {
	const ALL: [Self; 5] = [
		Self::Body,
		Self::Headline,
		Self::Display,
		Self::Caption,
		Self::Label,
	];
}

/// Where children sit across a row or a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum Align {
	/// At the leading edge of a column, or the top of a row.
	#[default]
	Start = 0,
	/// In the middle.
	Center = 1,
	/// At the trailing edge of a column, or the bottom of a row.
	End = 2,
}

/// The icons every host can draw: an SF Symbol on Apple platforms and a
/// vector the plugin ships on Android.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum Icon {
	/// A filled dot, for something live.
	Dot = 0,
	/// Start.
	Play = 1,
	/// Pause.
	Pause = 2,
	/// Stop.
	Stop = 3,
	/// Keep something.
	Save = 4,
	/// Time.
	Clock = 5,
	/// Sound being recorded.
	Microphone = 6,
	/// Sound.
	Waveform = 7,
	/// Something needs attention.
	Warning = 8,
	/// Done.
	Check = 9,
	/// Send away.
	Upload = 10,
	/// A place.
	Location = 11,
	/// Open or continue.
	Forward = 12,
	/// Closed to others.
	Lock = 13,
	/// Look again.
	Refresh = 14,
}

impl Icon {
	/// Every icon.
	pub const ALL: [Self; 15] = [
		Self::Dot,
		Self::Play,
		Self::Pause,
		Self::Stop,
		Self::Save,
		Self::Clock,
		Self::Microphone,
		Self::Waveform,
		Self::Warning,
		Self::Check,
		Self::Upload,
		Self::Location,
		Self::Forward,
		Self::Lock,
		Self::Refresh,
	];
}

fn decode_choice<T: Copy>(value: u32, choices: &[T]) -> Result<T, Error> {
	choices
		.get(usize::try_from(value).map_err(|_| Error::InvalidArgument)?)
		.copied()
		.ok_or(Error::InvalidArgument)
}

/// One piece of a layout. Build it with [`Column`], [`Row`], [`Text`],
/// [`Symbol`], [`Progress`], [`Button`], and [`Spacer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
	kind: NodeKind,
	fill: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NodeKind {
	Stack {
		row: bool,
		gap: u32,
		align: Align,
		children: Vec<Node>,
	},
	Text {
		value: String,
		style: TextStyle,
		paint: Option<Paint>,
		lines: u32,
		private: bool,
	},
	Symbol {
		icon: Icon,
		style: TextStyle,
		paint: Option<Paint>,
	},
	Progress {
		permille: u32,
		paint: Option<Paint>,
	},
	Button {
		id: String,
		label: String,
		spoken: String,
		icon: Option<Icon>,
		opens: bool,
		link: String,
		ink: Option<Paint>,
		surface: Option<Paint>,
		edge: Option<Paint>,
	},
	Spacer,
}

impl NodeKind {
	const BUTTON: u32 = 5;
	const COLUMN: u32 = 0;
	const PROGRESS: u32 = 4;
	const ROW: u32 = 1;
	const SPACER: u32 = 6;
	const SYMBOL: u32 = 3;
	const TEXT: u32 = 2;
}

/// An outline, one piece to a line and indented by what holds it, so a test can
/// check what a widget says: `text "Paused"`, `button resume "Resume"`.
impl fmt::Display for Node {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		self.outline(f, 0)
	}
}

impl Node {
	fn outline(&self, f: &mut fmt::Formatter<'_>, depth: usize) -> fmt::Result {
		write!(f, "{:1$}", "", depth * 2)?;

		match &self.kind {
			NodeKind::Stack { row, children, .. } => {
				writeln!(f, "{}", if *row { "row" } else { "column" })?;
				children
					.iter()
					.try_for_each(|child| child.outline(f, depth + 1))
			}
			NodeKind::Text { value, .. } => writeln!(f, "text {value:?}"),
			NodeKind::Symbol { icon, .. } => writeln!(f, "symbol {icon:?}"),
			NodeKind::Progress { permille, .. } => writeln!(f, "progress {permille}/1000"),
			NodeKind::Button { id, label, .. } => writeln!(f, "button {id} {label:?}"),
			NodeKind::Spacer => writeln!(f, "spacer"),
		}
	}
}

/// Children from top to bottom.
#[allow(non_snake_case)]
pub fn Column() -> Stack {
	Stack::new(false)
}

/// Children side by side, from the leading edge.
#[allow(non_snake_case)]
pub fn Row() -> Stack {
	Stack::new(true)
}

/// Takes the space its neighbours leave.
#[allow(non_snake_case)]
pub fn Spacer() -> Node {
	Node {
		kind: NodeKind::Spacer,
		fill: true,
	}
}

/// One run of text.
#[allow(non_snake_case)]
pub fn Text(value: impl Into<String>) -> TextNode {
	TextNode {
		value: value.into(),
		style: TextStyle::Body,
		paint: None,
		lines: 1,
		private: false,
		fill: false,
	}
}

/// An icon at the size of the text beside it.
#[allow(non_snake_case)]
pub fn Symbol(icon: Icon) -> SymbolNode {
	SymbolNode {
		icon,
		style: TextStyle::Body,
		paint: None,
	}
}

/// A bar filled to `fraction`, which is clamped to between 0 and 1.
#[allow(non_snake_case)]
pub fn Progress(fraction: f32) -> ProgressNode {
	let fraction = if fraction.is_nan() { 0.0 } else { fraction };
	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "clamped to 0..=1000 first"
	)]
	let permille = (fraction.clamp(0.0, 1.0) * 1000.0).round() as u32;
	ProgressNode {
		permille,
		paint: None,
	}
}

/// A button. Pressing it hands `id` to the app through
/// [`next_press`](crate::NEXT_PRESS) without opening it, unless
/// [`opens_app`](ButtonNode::opens_app) or [`link`](ButtonNode::link) says to
/// open it instead.
#[allow(non_snake_case)]
pub fn Button(id: impl Into<String>, label: impl Into<String>) -> ButtonNode {
	ButtonNode {
		id: id.into(),
		label: label.into(),
		spoken: String::new(),
		icon: None,
		opens: false,
		link: String::new(),
		ink: None,
		surface: None,
		edge: None,
		fill: false,
	}
}

/// A row or a column.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Stack {
	row: bool,
	gap: u32,
	align: Align,
	fill: bool,
	children: Vec<Node>,
}

impl Stack {
	const fn new(row: bool) -> Self {
		Self {
			row,
			gap: 0,

			align: if row { Align::Center } else { Align::Start },
			fill: false,
			children: Vec::new(),
		}
	}

	/// Space between children, in points or `dp`, up to [`MAX_GAP`].
	pub fn gap(mut self, gap: u32) -> Self {
		self.gap = gap.min(MAX_GAP);
		self
	}

	/// Where children sit across the stack.
	pub const fn align(mut self, align: Align) -> Self {
		self.align = align;
		self
	}

	/// Share the parent's remaining space equally with other filling children.
	pub const fn fill(mut self) -> Self {
		self.fill = true;
		self
	}

	/// Add one child.
	pub fn child(mut self, child: impl Into<Node>) -> Self {
		self.children.push(child.into());
		self
	}

	/// Add every child.
	pub fn children<N: Into<Node>>(mut self, children: impl IntoIterator<Item = N>) -> Self {
		self.children.extend(children.into_iter().map(Into::into));
		self
	}
}

impl From<Stack> for Node {
	fn from(stack: Stack) -> Self {
		Self {
			fill: stack.fill,
			kind: NodeKind::Stack {
				row: stack.row,
				gap: stack.gap,
				align: stack.align,
				children: stack.children,
			},
		}
	}
}

/// Text; see [`Text`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct TextNode {
	value: String,
	style: TextStyle,
	paint: Option<Paint>,
	lines: u32,
	private: bool,
	fill: bool,
}

impl TextNode {
	/// How it reads.
	pub const fn style(mut self, style: TextStyle) -> Self {
		self.style = style;
		self
	}

	/// Its colour. Without one it takes the system's text colour.
	pub const fn paint(mut self, paint: Paint) -> Self {
		self.paint = Some(paint);
		self
	}

	/// The most lines it wraps to, from 1 to 6.
	pub fn lines(mut self, lines: u32) -> Self {
		self.lines = lines.clamp(1, 6);
		self
	}

	/// Hide it while an iPhone or iPad is locked. Android has no equivalent.
	pub const fn private(mut self) -> Self {
		self.private = true;
		self
	}

	/// Share the parent's remaining space equally with other filling children.
	pub const fn fill(mut self) -> Self {
		self.fill = true;
		self
	}
}

impl From<TextNode> for Node {
	fn from(text: TextNode) -> Self {
		Self {
			fill: text.fill,
			kind: NodeKind::Text {
				value: text.value,
				style: text.style,
				paint: text.paint,
				lines: text.lines,
				private: text.private,
			},
		}
	}
}

/// An icon; see [`Symbol`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SymbolNode {
	icon: Icon,
	style: TextStyle,
	paint: Option<Paint>,
}

impl SymbolNode {
	/// The text style whose size it takes.
	pub const fn style(mut self, style: TextStyle) -> Self {
		self.style = style;
		self
	}

	/// Its colour.
	pub const fn paint(mut self, paint: Paint) -> Self {
		self.paint = Some(paint);
		self
	}
}

impl From<SymbolNode> for Node {
	fn from(symbol: SymbolNode) -> Self {
		Self {
			fill: false,
			kind: NodeKind::Symbol {
				icon: symbol.icon,
				style: symbol.style,
				paint: symbol.paint,
			},
		}
	}
}

/// A bar; see [`Progress`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ProgressNode {
	permille: u32,
	paint: Option<Paint>,
}

impl ProgressNode {
	/// The filled part's colour.
	pub const fn paint(mut self, paint: Paint) -> Self {
		self.paint = Some(paint);
		self
	}
}

impl From<ProgressNode> for Node {
	fn from(progress: ProgressNode) -> Self {
		Self {
			fill: false,
			kind: NodeKind::Progress {
				permille: progress.permille,
				paint: progress.paint,
			},
		}
	}
}

/// A button; see [`Button`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct ButtonNode {
	id: String,
	label: String,
	spoken: String,
	icon: Option<Icon>,
	opens: bool,
	link: String,
	ink: Option<Paint>,
	surface: Option<Paint>,
	edge: Option<Paint>,
	fill: bool,
}

impl ButtonNode {
	/// What a screen reader says, when the label alone is too short to follow,
	/// such as "Save the last 5 minutes" for a button that shows "5 min".
	pub fn spoken(mut self, spoken: impl Into<String>) -> Self {
		self.spoken = spoken.into();
		self
	}

	/// An icon before the label.
	pub const fn icon(mut self, icon: Icon) -> Self {
		self.icon = Some(icon);
		self
	}

	/// Open the app instead of handing over the id, as a press beside the
	/// buttons does. It works when the app isn't running, which nothing else
	/// but a link does.
	pub const fn opens_app(mut self) -> Self {
		self.opens = true;
		self
	}

	/// Open the app at this deep link instead of handing over the id. Treat
	/// the link as untrusted when it arrives: any app or web page can open
	/// one, so it should choose a screen, never do something.
	///
	/// `systemSmall` widgets on Apple platforms have a single link, the
	/// widget's own, and draw a button with one as part of the widget.
	pub fn link(mut self, link: impl Into<String>) -> Self {
		self.link = link.into();
		self.opens_app()
	}

	/// The colours of the label and of the surface behind it.
	pub const fn paint(mut self, ink: Paint, surface: Paint) -> Self {
		self.ink = Some(ink);
		self.surface = Some(surface);
		self
	}

	/// A thin line around the button. Give a surface that is close to the
	/// widget's background one, or it is hard to see where the button is.
	pub const fn edge(mut self, edge: Paint) -> Self {
		self.edge = Some(edge);
		self
	}

	/// Share a row's remaining width equally with other filling children, or
	/// take a column's whole width. A button never grows taller.
	pub const fn fill(mut self) -> Self {
		self.fill = true;
		self
	}
}

impl From<ButtonNode> for Node {
	fn from(button: ButtonNode) -> Self {
		Self {
			fill: button.fill,
			kind: NodeKind::Button {
				id: button.id,
				label: button.label,
				spoken: button.spoken,
				icon: button.icon,
				opens: button.opens,
				link: button.link,
				ink: button.ink,
				surface: button.surface,
				edge: button.edge,
			},
		}
	}
}

/// One picture of a widget: a layout for each size it draws.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[must_use]
pub struct Layouts(Vec<(Size, Node)>);

impl Layouts {
	/// No sizes yet.
	pub const fn new() -> Self {
		Self(Vec::new())
	}

	/// The layout for `size`, replacing an earlier one. A home-screen size
	/// without a layout shows the next smaller one that has.
	pub fn size(mut self, size: Size, layout: impl Into<Node>) -> Self {
		self.0.retain(|(present, _)| *present != size);
		self.0.push((size, layout.into()));
		self.0.sort_by_key(|(size, _)| *size);
		self
	}

	/// The layout a host draws at `size`.
	#[must_use]
	pub fn get(&self, size: Size) -> Option<&Node> {
		let exact = self.0.iter().find(|(present, _)| *present == size);
		let smaller = || {
			(size <= Size::ExtraLarge)
				.then(|| self.0.iter().rev().find(|(present, _)| *present < size))
				.flatten()
		};
		exact.or_else(smaller).map(|(_, node)| node)
	}
}

/// Everything one widget shows, until the app publishes again.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Widget {
	kind: Kind,
	link: String,
	background: Option<Paint>,
	now: Layouts,
	changes: Vec<(u64, Layouts)>,
}

impl Widget {
	/// The widget `kind`, as `[[native.widgets]]` names it, showing `now`.
	pub const fn new(kind: Kind, now: Layouts) -> Self {
		Self {
			kind,
			link: String::new(),
			background: None,
			now,
			changes: Vec::new(),
		}
	}

	/// The deep link a press outside any button opens. Without one, a press
	/// opens the app.
	pub fn link(mut self, link: impl Into<String>) -> Self {
		self.link = link.into();
		self
	}

	/// The colour behind the widget. Without one it takes the system's.
	pub const fn background(mut self, paint: Paint) -> Self {
		self.background = Some(paint);
		self
	}

	/// Show `layouts` from `at_epoch_secs` on, without the app running: when a
	/// pause ends, say, or once the numbers are too old to trust. The system
	/// may be some minutes late.
	pub fn change(mut self, at_epoch_secs: u64, layouts: Layouts) -> Self {
		self.changes.push((at_epoch_secs, layouts));
		self.changes.sort_by_key(|(at, _)| *at);
		self
	}

	/// The widget's kind.
	#[must_use]
	pub const fn kind(&self) -> &Kind {
		&self.kind
	}

	/// What it shows first.
	pub const fn now(&self) -> &Layouts {
		&self.now
	}

	/// The dated changes, in order.
	pub fn changes(&self) -> &[(u64, Layouts)] {
		&self.changes
	}

	/// Validates and encodes the widget.
	///
	/// # Errors
	///
	/// [`Error::InvalidArgument`] when a picture has no size, two changes share
	/// a time, or a text, id, or link is malformed; [`Error::TooLarge`] past
	/// [`MAX_NODES`], [`MAX_DEPTH`], [`MAX_CHANGES`], or [`MAX_WIDGET_BYTES`].
	pub fn encode(&self) -> Result<Bytes, Error> {
		if self.changes.len() > MAX_CHANGES {
			return Err(Error::TooLarge);
		}

		if self.changes.windows(2).any(|pair| pair[0].0 == pair[1].0) {
			return Err(Error::InvalidArgument);
		}

		validate_url(&self.link)?;
		let mut out = Encoder::with_capacity(1024);
		out.u32(VERSION);
		out.bytes(self.kind.as_str().as_bytes())?;
		out.bytes(self.link.as_bytes())?;
		encode_paint(&mut out, self.background);
		out.u32(u32::try_from(self.changes.len() + 1).map_err(|_| Error::TooLarge)?);
		encode_layouts(&mut out, 0, &self.now)?;

		for (at, layouts) in &self.changes {
			encode_layouts(&mut out, *at, layouts)?;
		}

		let bytes = out.finish();

		if bytes.len() > MAX_WIDGET_BYTES {
			return Err(Error::TooLarge);
		}

		Ok(bytes)
	}

	/// Decodes a widget, holding it to the same rules as [`Widget::encode`].
	///
	/// # Errors
	///
	/// [`Error::InvalidArgument`] or [`Error::TooLarge`] as for encoding, and
	/// for truncated or trailing bytes.
	pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
		if bytes.len() > MAX_WIDGET_BYTES {
			return Err(Error::TooLarge);
		}

		let mut input = Decoder::new(bytes);

		if input.u32()? != VERSION {
			return Err(Error::InvalidArgument);
		}

		let kind = Kind::new(input.string()?)?;
		let link = input.string()?.to_owned();
		let background = decode_paint(&mut input)?;
		let pictures = input.u32()? as usize;

		if pictures == 0 {
			return Err(Error::InvalidArgument);
		}

		if pictures > MAX_CHANGES + 1 {
			return Err(Error::TooLarge);
		}

		let (first, now) = decode_layouts(&mut input)?;

		if first != 0 {
			return Err(Error::InvalidArgument);
		}

		let mut widget = Self::new(kind, now);
		widget.link = link;
		widget.background = background;
		let mut previous = 0;

		for _ in 1..pictures {
			let (at, layouts) = decode_layouts(&mut input)?;

			if at <= previous {
				return Err(Error::InvalidArgument);
			}

			previous = at;
			widget.changes.push((at, layouts));
		}

		input.finish()?;
		// Encoding checks every field, so a decoded widget is a valid one.
		widget.encode()?;
		Ok(widget)
	}
}

/// A button someone pressed in a widget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Press {
	kind: Kind,
	id: String,
	age_seconds: u32,
}

impl Press {
	/// A press of button `id` in the widget `kind`, `age_seconds` ago.
	///
	/// # Errors
	///
	/// [`Error::InvalidArgument`] when `id` is not a valid button id.
	pub fn new(kind: Kind, id: impl Into<String>, age_seconds: u32) -> Result<Self, Error> {
		let id = id.into();
		validate_id(&id)?;
		Ok(Self {
			kind,
			id,
			age_seconds,
		})
	}

	/// The widget it was pressed in.
	#[must_use]
	pub const fn kind(&self) -> &Kind {
		&self.kind
	}

	/// The [`Button`]'s id.
	#[must_use]
	pub fn id(&self) -> &str {
		&self.id
	}

	/// How long ago it was pressed. A press waits while the app isn't running,
	/// so an app should ignore one that is too old to still be meant.
	#[must_use]
	pub const fn age_seconds(&self) -> u32 {
		self.age_seconds
	}

	/// Encodes the press as a host replies with it.
	///
	/// # Errors
	///
	/// [`Error::TooLarge`] is not reachable for a constructed press.
	pub fn encode(&self) -> Result<Bytes, Error> {
		let mut out = Encoder::with_capacity(16 + self.kind.as_str().len() + self.id.len());
		out.bytes(self.kind.as_str().as_bytes())?;
		out.bytes(self.id.as_bytes())?;
		out.u32(self.age_seconds);
		Ok(out.finish())
	}

	/// Decodes a host's reply.
	///
	/// # Errors
	///
	/// [`Error::InvalidArgument`] when it is malformed.
	pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
		let mut input = Decoder::new(bytes);
		let kind = Kind::new(input.string()?)?;
		let id = input.string()?.to_owned();
		let age_seconds = input.u32()?;
		input.finish()?;
		Self::new(kind, id, age_seconds)
	}
}

fn encode_paint(out: &mut Encoder, paint: Option<Paint>) {
	out.u32(u32::from(paint.is_some()));

	if let Some(paint) = paint {
		out.u32(paint.light);
		out.u32(paint.dark);
	}
}

fn decode_paint(input: &mut Decoder<'_>) -> Result<Option<Paint>, Error> {
	if !decode_flag(input)? {
		return Ok(None);
	}

	let (light, dark) = (input.u32()?, input.u32()?);

	if light >> 24 != 0xFF || dark >> 24 != 0xFF {
		return Err(Error::InvalidArgument);
	}

	Ok(Some(Paint { light, dark }))
}

fn decode_flag(input: &mut Decoder<'_>) -> Result<bool, Error> {
	match input.u32()? {
		0 => Ok(false),
		1 => Ok(true),
		_ => Err(Error::InvalidArgument),
	}
}

fn encode_layouts(out: &mut Encoder, at: u64, layouts: &Layouts) -> Result<(), Error> {
	if layouts.0.is_empty() {
		return Err(Error::InvalidArgument);
	}

	out.u32((at & 0xFFFF_FFFF) as u32);
	out.u32((at >> 32) as u32);
	out.u32(u32::try_from(layouts.0.len()).map_err(|_| Error::TooLarge)?);

	for (size, node) in &layouts.0 {
		out.u32(*size as u32);
		let mut nodes = 0;
		encode_node(out, node, 1, &mut nodes)?;
	}

	Ok(())
}

fn decode_layouts(input: &mut Decoder<'_>) -> Result<(u64, Layouts), Error> {
	let at = u64::from(input.u32()?) | (u64::from(input.u32()?) << 32);
	let count = input.u32()? as usize;

	if count == 0 || count > Size::ALL.len() {
		return Err(Error::InvalidArgument);
	}

	let mut layouts = Vec::with_capacity(count);
	let mut previous = None;

	for _ in 0..count {
		let size = Size::from_u32(input.u32()?)?;

		if previous.is_some_and(|previous| size <= previous) {
			return Err(Error::InvalidArgument);
		}

		previous = Some(size);
		let mut nodes = 0;
		layouts.push((size, decode_node(input, 1, &mut nodes)?));
	}

	Ok((at, Layouts(layouts)))
}

fn count(nodes: &mut usize, depth: usize) -> Result<(), Error> {
	*nodes += 1;

	if *nodes > MAX_NODES || depth > MAX_DEPTH {
		Err(Error::TooLarge)
	} else {
		Ok(())
	}
}

fn encode_node(
	out: &mut Encoder,
	node: &Node,
	depth: usize,
	nodes: &mut usize,
) -> Result<(), Error> {
	count(nodes, depth)?;

	let tag = match &node.kind {
		NodeKind::Stack { row: false, .. } => NodeKind::COLUMN,
		NodeKind::Stack { row: true, .. } => NodeKind::ROW,
		NodeKind::Text { .. } => NodeKind::TEXT,
		NodeKind::Symbol { .. } => NodeKind::SYMBOL,
		NodeKind::Progress { .. } => NodeKind::PROGRESS,
		NodeKind::Button { .. } => NodeKind::BUTTON,
		NodeKind::Spacer => NodeKind::SPACER,
	};

	out.u32(tag);
	out.u32(u32::from(node.fill));

	match &node.kind {
		NodeKind::Stack {
			gap,
			align,
			children,
			..
		} => {
			out.u32(*gap);
			out.u32(*align as u32);
			out.u32(u32::try_from(children.len()).map_err(|_| Error::TooLarge)?);

			for child in children {
				encode_node(out, child, depth + 1, nodes)?;
			}
		}
		NodeKind::Text {
			value,
			style,
			paint,
			lines,
			private,
		} => {
			validate_text(value, MAX_TEXT_BYTES, false, false)?;
			out.bytes(value.as_bytes())?;
			out.u32(*style as u32);
			encode_paint(out, *paint);
			out.u32(*lines);
			out.u32(u32::from(*private));
		}
		NodeKind::Symbol { icon, style, paint } => {
			out.u32(*icon as u32);
			out.u32(*style as u32);
			encode_paint(out, *paint);
		}
		NodeKind::Progress { permille, paint } => {
			out.u32(*permille);
			encode_paint(out, *paint);
		}
		NodeKind::Button {
			id,
			label,
			spoken,
			icon,
			opens,
			link,
			ink,
			surface,
			edge,
		} => {
			validate_id(id)?;
			validate_text(label, MAX_TEXT_BYTES, false, true)?;
			validate_text(spoken, MAX_TEXT_BYTES, false, false)?;
			validate_url(link)?;
			out.bytes(id.as_bytes())?;
			out.bytes(label.as_bytes())?;
			out.bytes(spoken.as_bytes())?;
			// Zero is no icon.
			out.u32(icon.map_or(0, |icon| icon as u32 + 1));
			out.u32(u32::from(*opens));
			out.bytes(link.as_bytes())?;
			encode_paint(out, *ink);
			encode_paint(out, *surface);
			encode_paint(out, *edge);
		}
		NodeKind::Spacer => {}
	}

	Ok(())
}

fn decode_node(input: &mut Decoder<'_>, depth: usize, nodes: &mut usize) -> Result<Node, Error> {
	count(nodes, depth)?;
	let tag = input.u32()?;
	let fill = decode_flag(input)?;

	let kind = match tag {
		NodeKind::COLUMN | NodeKind::ROW => {
			let gap = input.u32()?;

			if gap > MAX_GAP {
				return Err(Error::InvalidArgument);
			}

			let align = decode_choice(input.u32()?, &[Align::Start, Align::Center, Align::End])?;
			let length = input.u32()? as usize;

			if length > MAX_NODES {
				return Err(Error::TooLarge);
			}

			let mut children = Vec::with_capacity(length);

			for _ in 0..length {
				children.push(decode_node(input, depth + 1, nodes)?);
			}

			NodeKind::Stack {
				row: tag == NodeKind::ROW,
				gap,
				align,
				children,
			}
		}
		NodeKind::TEXT => {
			let value = input.string()?.to_owned();
			let style = decode_choice(input.u32()?, &TextStyle::ALL)?;
			let paint = decode_paint(input)?;
			let lines = input.u32()?;

			if !(1..=6).contains(&lines) {
				return Err(Error::InvalidArgument);
			}

			NodeKind::Text {
				value,
				style,
				paint,
				lines,
				private: decode_flag(input)?,
			}
		}
		NodeKind::SYMBOL => NodeKind::Symbol {
			icon: decode_choice(input.u32()?, &Icon::ALL)?,
			style: decode_choice(input.u32()?, &TextStyle::ALL)?,
			paint: decode_paint(input)?,
		},
		NodeKind::PROGRESS => {
			let permille = input.u32()?;

			if permille > 1000 {
				return Err(Error::InvalidArgument);
			}

			NodeKind::Progress {
				permille,
				paint: decode_paint(input)?,
			}
		}
		NodeKind::BUTTON => {
			let id = input.string()?.to_owned();
			let label = input.string()?.to_owned();
			let spoken = input.string()?.to_owned();
			let icon = match input.u32()? {
				0 => None,
				value => Some(decode_choice(value - 1, &Icon::ALL)?),
			};

			let opens = decode_flag(input)?;
			let link = input.string()?.to_owned();

			// Only a button that opens the app has somewhere to open it at.
			if !opens && !link.is_empty() {
				return Err(Error::InvalidArgument);
			}

			NodeKind::Button {
				id,
				label,
				spoken,
				icon,
				opens,
				link,
				ink: decode_paint(input)?,
				surface: decode_paint(input)?,
				edge: decode_paint(input)?,
			}
		}

		NodeKind::SPACER if fill => NodeKind::Spacer,
		_ => return Err(Error::InvalidArgument),
	};

	Ok(Node { kind, fill })
}

#[cfg(test)]
mod tests {
	use super::*;

	const INK: Paint = Paint::new(0x0019_1233, 0x00F4_F1FF);
	const SURFACE: Paint = Paint::new(0x00EC_E8FF, 0x0028_215C);

	fn kind() -> Kind {
		Kind::new("status").unwrap()
	}

	fn everything() -> Widget {
		let row = Row()
			.gap(6)
			.align(Align::End)
			.fill()
			.child(Symbol(Icon::Dot).style(TextStyle::Caption).paint(INK))
			.child(Text("Recording ✓").style(TextStyle::Headline).fill())
			.child(Spacer())
			.children([
				Button("save.5", "5 min")
					.spoken("Save the last 5 minutes")
					.icon(Icon::Save)
					.paint(INK, SURFACE)
					.edge(INK)
					.fill(),
				Button("open", "Open").link("myapp://now"),
			]);
		let medium = Column()
			.gap(9)
			.child(row)
			.child(Text("A longer line").lines(3).private().paint(INK))
			.child(Progress(0.42).paint(INK));
		Widget::new(
			kind(),
			Layouts::new()
				.size(Size::Medium, medium)
				.size(Size::Small, Text("Recording")),
		)
		.link("myapp://now")
		.background(SURFACE)
		.change(
			1_800_000_000,
			Layouts::new().size(Size::Small, Text("Not updated lately")),
		)
	}

	#[test]
	fn every_node_round_trips_and_no_prefix_decodes() {
		let widget = everything();
		let bytes = widget.encode().unwrap();
		assert_eq!(Widget::decode(&bytes).unwrap(), widget);

		for length in 0..bytes.len() {
			assert!(Widget::decode(&bytes[..length]).is_err(), "{length}");
		}

		// Opening the app without a link is not the same as a press.
		let open = Button("open", "Open").opens_app();
		let widget = Widget::new(kind(), Layouts::new().size(Size::Small, open.clone()));
		let decoded = Widget::decode(&widget.encode().unwrap()).unwrap();
		assert_eq!(decoded, widget);
		assert_ne!(open, Button("open", "Open"));

		let mut trailing = bytes.to_vec();
		trailing.push(0);
		assert!(Widget::decode(&trailing).is_err());
	}

	#[test]
	fn a_layout_prints_as_an_outline() {
		let widget = everything();
		let medium = widget.now().get(Size::Medium).unwrap();
		let outline = [
			"column",
			"  row",
			"    symbol Dot",
			"    text \"Recording ✓\"",
			"    spacer",
			"    button save.5 \"5 min\"",
			"    button open \"Open\"",
			"  text \"A longer line\"",
			"  progress 420/1000",
			"",
		];
		assert_eq!(medium.to_string(), outline.join("\n"));
	}

	/// The native decoders are tested against these same bytes, so a change
	/// here means the Swift and Kotlin fixtures change with it.
	#[test]
	fn the_wire_format_matches_the_native_fixture() {
		let bytes = everything().encode().unwrap();
		let hex = bytes.iter().fold(String::new(), |mut hex, byte| {
			use std::fmt::Write as _;
			write!(hex, "{byte:02x}").unwrap();
			hex
		});
		assert_eq!(hex, include_str!("../tests/widget.hex").trim());

		for tests in [
			include_str!("../apple-tests/HomeWidgetsTests.swift"),
			include_str!("../tests/android/HomeWidgetsPluginTest.kt"),
		] {
			let joined: String = tests
				.chars()
				.filter(|letter| !letter.is_whitespace() && !matches!(letter, '"' | '+'))
				.collect();
			assert!(joined.contains(&hex), "a native test has other bytes");
		}
	}

	#[test]
	fn a_size_without_a_layout_takes_the_next_smaller_one() {
		let widget = everything();
		let layouts = widget.now();
		assert_eq!(layouts.get(Size::Large), layouts.get(Size::Medium));
		assert_eq!(layouts.get(Size::ExtraLarge), layouts.get(Size::Medium));
		assert_ne!(layouts.get(Size::Small), layouts.get(Size::Medium));
		// A Lock Screen size has its own shape, so nothing stands in for it.
		assert_eq!(layouts.get(Size::LockInline), None);
		let large = Layouts::new().size(Size::Large, Spacer());
		assert_eq!(large.get(Size::Small), None);
	}

	#[test]
	fn malformed_widgets_do_not_encode() {
		let encode = |layouts| Widget::new(kind(), layouts).encode();
		let small = |node: Node| Layouts::new().size(Size::Small, node);
		assert_eq!(encode(Layouts::new()), Err(Error::InvalidArgument));

		for node in [
			Node::from(Text("a\u{0}b")),
			Text("two\nlines").into(),
			Text("x".repeat(MAX_TEXT_BYTES + 1)).into(),
			Button("not an id", "Go").into(),
			Button("go", " ").into(),
			Button("go", "Go").link("javascript:alert(1)").into(),
			Button("go", "Go").link("no-scheme").into(),
		] {
			assert_eq!(encode(small(node)), Err(Error::InvalidArgument));
		}

		let wide = Column().children((0..MAX_NODES).map(|_| Spacer()));
		assert_eq!(encode(small(wide.into())), Err(Error::TooLarge));
		let deep =
			(0..MAX_DEPTH).fold(Node::from(Text("x")), |node, _| Column().child(node).into());
		assert_eq!(encode(small(deep)), Err(Error::TooLarge));

		let one = || small(Text("x").into());
		let repeated = Widget::new(kind(), one()).change(5, one()).change(5, one());
		assert_eq!(repeated.encode(), Err(Error::InvalidArgument));
		let many = (0..=MAX_CHANGES as u64).fold(Widget::new(kind(), one()), |widget, at| {
			widget.change(at + 1, one())
		});
		assert_eq!(many.encode(), Err(Error::TooLarge));
	}

	#[test]
	fn values_outside_their_range_settle_on_the_nearest() {
		assert_eq!(Column().gap(9).gap, 9);
		assert_eq!(Column().gap(100).gap, MAX_GAP);
		assert_eq!(Text("x").lines(0).lines, 1);
		assert_eq!(Text("x").lines(40).lines, 6);
		assert_eq!(Progress(f32::NAN).permille, 0);
		assert_eq!(Progress(-1.0).permille, 0);
		assert_eq!(Progress(7.0).permille, 1000);
	}

	#[test]
	fn presses_round_trip_and_reject_bad_ids() {
		let press = Press::new(kind(), "save.5", 3).unwrap();
		let bytes = press.encode().unwrap();
		let decoded = Press::decode(&bytes).unwrap();
		assert_eq!(decoded, press);
		assert_eq!(
			(decoded.kind().as_str(), decoded.id(), decoded.age_seconds()),
			("status", "save.5", 3)
		);
		assert!(Press::decode(&bytes[..bytes.len() - 1]).is_err());
		assert!(Press::new(kind(), "", 0).is_err());
	}
}
