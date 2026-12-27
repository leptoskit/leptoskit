//! The colours, corner radii, and typeface the screens draw with.
//!
//! A screen never names a colour. Its classes name a [`Role`], such as
//! `bg-primary` or `text-muted-foreground`, and each role becomes a class
//! that reads a CSS custom property with this appearance's colour as the
//! fallback, plus a `dark:` twin for the dark appearance:
//!
//! ```text
//! bg-primary
//!   → bg-[var(--lk-auth-primary,#18181bff)]
//!     dark:bg-[var(--lk-auth-primary-dark,var(--lk-auth-primary,#fafafaff))]
//! ```
//!
//! So there are three ways to recolour the screens, and they compose: set the
//! colours here, define `--lk-auth-primary` in the app's stylesheet (or with
//! `Theme::set_color` in a native app), or give an [`Element`](crate::Element)
//! classes of its own.

use std::fmt::Write as _;

use leptoskit_native::Color;
use leptoskit_native::ThemeLength;

/// A colour the screens use, by what it's for. The names follow the
/// convention many Tailwind design systems share, so `bg-primary
/// text-primary-foreground` means what it does elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Role {
	/// Behind the card, where a screen fills the page.
	Background,
	/// Text on [`Role::Background`].
	Foreground,
	/// The card every screen sits on, and menus.
	Card,
	/// Text on the card.
	CardForeground,
	/// Quiet fills: the selected tab, a hovered row, an avatar without a
	/// picture.
	Muted,
	/// Secondary text: descriptions, dates, hints.
	MutedForeground,
	/// The main action's fill.
	Primary,
	/// Text on [`Role::Primary`].
	PrimaryForeground,
	/// Other buttons' fill.
	Secondary,
	/// Text on [`Role::Secondary`].
	SecondaryForeground,
	/// What can't be undone, and errors.
	Destructive,
	/// Text on [`Role::Destructive`].
	DestructiveForeground,
	/// Confirmations, such as "Verified".
	Success,
	/// Hairlines: the card's edge, dividers, badges.
	Border,
	/// Text fields' edges, at 3:1 against the card, as WCAG asks of a
	/// control's boundary.
	Input,
}

impl Role {
	/// Every role.
	pub const ALL: [Self; 15] = [
		Self::Background,
		Self::Foreground,
		Self::Card,
		Self::CardForeground,
		Self::Muted,
		Self::MutedForeground,
		Self::Primary,
		Self::PrimaryForeground,
		Self::Secondary,
		Self::SecondaryForeground,
		Self::Destructive,
		Self::DestructiveForeground,
		Self::Success,
		Self::Border,
		Self::Input,
	];

	/// The role's name in classes, such as `primary-foreground` in
	/// `text-primary-foreground`. Its custom properties are
	/// `--lk-auth-<name>` and `--lk-auth-<name>-dark`.
	#[must_use]
	pub const fn name(self) -> &'static str {
		match self {
			Self::Background => "background",
			Self::Foreground => "foreground",
			Self::Card => "card",
			Self::CardForeground => "card-foreground",
			Self::Muted => "muted",
			Self::MutedForeground => "muted-foreground",
			Self::Primary => "primary",
			Self::PrimaryForeground => "primary-foreground",
			Self::Secondary => "secondary",
			Self::SecondaryForeground => "secondary-foreground",
			Self::Destructive => "destructive",
			Self::DestructiveForeground => "destructive-foreground",
			Self::Success => "success",
			Self::Border => "border",
			Self::Input => "input",
		}
	}

	/// The role named `name`, as classes spell it.
	#[must_use]
	pub fn from_name(name: &str) -> Option<Self> {
		Self::ALL.into_iter().find(|role| role.name() == name)
	}

	/// The default light and dark colours: neutral greys with a near-black
	/// (in dark, near-white) main action. Every text role reaches 4.5:1
	/// against the card it sits on, in both appearances.
	const fn defaults(self) -> (Color, Color) {
		match self {
			Self::Background => (hex(0x00fa_fafa), hex(0x0009_090b)),
			Self::Foreground | Self::CardForeground => (hex(0x0009_090b), hex(0x00fa_fafa)),
			Self::Card | Self::DestructiveForeground => (hex(0x00ff_ffff), hex(0x0018_181b)),
			Self::Muted | Self::Secondary => (hex(0x00f4_f4f5), hex(0x0027_272a)),
			Self::MutedForeground => (hex(0x0071_717a), hex(0x00a1_a1aa)),
			Self::Primary | Self::SecondaryForeground => (hex(0x0018_181b), hex(0x00fa_fafa)),
			Self::PrimaryForeground => (hex(0x00fa_fafa), hex(0x0018_181b)),
			Self::Destructive => (hex(0x00dc_2626), hex(0x00f8_7171)),
			Self::Success => (hex(0x0015_803d), hex(0x004a_de80)),
			Self::Border => (hex(0x00e4_e4e7), hex(0x0027_272a)),
			Self::Input => (hex(0x008e_8e96), hex(0x006b_6b74)),
		}
	}
}

const fn hex(value: u32) -> Color {
	Color::rgba((value >> 16) as u8, (value >> 8) as u8, value as u8, 0xff)
}

/// A colour for [`Variables::color`]: a [`Color`], or a hex string such as
/// `"#6c47ff"`.
pub trait IntoColor {
	/// The colour.
	///
	/// # Panics
	///
	/// When a string isn't a hex colour.
	fn into_color(self) -> Color;
}

impl IntoColor for Color {
	fn into_color(self) -> Color {
		self
	}
}

impl IntoColor for &str {
	fn into_color(self) -> Color {
		Color::hex(self)
			.unwrap_or_else(|| panic!("`{self}` isn't a colour: write it in hex, such as #6c47ff"))
	}
}

/// The values the screens are drawn with: a light and a dark colour for each
/// [`Role`], two corner radii, and a typeface.
#[derive(Debug, Clone, PartialEq)]
pub struct Variables {
	colors: [(Color, Color); Role::ALL.len()],
	radius: String,
	card_radius: String,
	font: Option<String>,
}

impl Default for Variables {
	fn default() -> Self {
		Self {
			colors: Role::ALL.map(Role::defaults),
			radius: "0.5rem".to_owned(),
			card_radius: "0.75rem".to_owned(),
			font: None,
		}
	}
}

impl Variables {
	/// Colours `role` with `light`, and `dark` in the dark appearance. Pass
	/// one colour twice to use it in both.
	///
	/// ```
	/// use leptoskit_auth_ui::Role;
	/// use leptoskit_auth_ui::Variables;
	///
	/// let violet = Variables::default()
	/// 	.color(Role::Primary, "#6c47ff", "#8b6dff")
	/// 	.color(Role::PrimaryForeground, "#ffffff", "#ffffff");
	/// ```
	///
	/// # Panics
	///
	/// When a string isn't a hex colour.
	#[must_use]
	pub fn color(mut self, role: Role, light: impl IntoColor, dark: impl IntoColor) -> Self {
		self.colors[role as usize] = (light.into_color(), dark.into_color());
		self
	}

	/// The corner radius of buttons, fields, and menu items, such as
	/// `0.375rem` or `12px`. `0px` gives square corners. The default is
	/// `0.5rem`.
	///
	/// # Panics
	///
	/// When `radius` isn't a length in `px`, `rem`, `%`, `vw`, or `vh`.
	#[must_use]
	pub fn radius(mut self, radius: &str) -> Self {
		self.radius = length(radius);
		self
	}

	/// The corner radius of the card and menus. The default is `0.75rem`.
	///
	/// # Panics
	///
	/// As [`radius`](Self::radius).
	#[must_use]
	pub fn card_radius(mut self, radius: &str) -> Self {
		self.card_radius = length(radius);
		self
	}

	/// Sets every screen in the typeface the app declares as
	/// `[theme.fonts.<name>]` in `leptoskit.toml`. Without it, the screens
	/// use the app's own.
	///
	/// # Panics
	///
	/// When `name` isn't lowercase letters, digits, and hyphens.
	#[must_use]
	pub fn font(mut self, name: &str) -> Self {
		assert!(
			is_name(name),
			"`{name}` isn't a font name: use the name of a [theme.fonts.<name>] table"
		);
		self.font = Some(name.to_owned());
		self
	}

	/// The light and dark colours of `role`.
	#[must_use]
	pub const fn colors(&self, role: Role) -> (Color, Color) {
		self.colors[role as usize]
	}

	/// The classes that set the typeface, if one was chosen.
	pub(crate) fn font_class(&self) -> Option<String> {
		self.font
			.as_ref()
			.map(|name| format!("font-[var(--{name})]"))
	}

	/// `classes` with every role utility, such as `bg-primary` or
	/// `hover:text-muted-foreground/80`, and the radius utilities
	/// `rounded-control` and `rounded-card`, replaced by the classes that draw
	/// them. Everything else passes through unchanged.
	pub(crate) fn expand(&self, classes: &str) -> String {
		let mut out = String::with_capacity(classes.len() * 2);

		for class in classes.split_whitespace() {
			if !out.is_empty() {
				out.push(' ');
			}

			let (variants, utility) = split_variants(class);
			let important = utility.strip_prefix('!');

			let (bang, utility) = match important {
				Some(utility) => ("!", utility),
				None => ("", utility),
			};

			match utility {
				"rounded-control" => {
					let _ = write!(
						out,
						"{variants}{bang}rounded-[var(--lk-auth-radius,{})]",
						self.radius
					);
				}
				"rounded-card" => {
					let _ = write!(
						out,
						"{variants}{bang}rounded-[var(--lk-auth-card-radius,{})]",
						self.card_radius
					);
				}

				_ => match role_utility(utility) {
					Some((name, role, alpha)) => {
						let prefix = format!("{variants}{bang}");
						self.push_role(&mut out, &prefix, name, role, alpha);
					}
					None => out.push_str(class),
				},
			}
		}

		out
	}

	/// Writes the light class and its `dark:` twin, or only the dark one
	/// when the class asked for it under `dark:` itself.
	fn push_role(
		&self,
		out: &mut String,
		prefix: &str,
		utility: &str,
		role: Role,
		alpha: Option<&str>,
	) {
		let (light, dark) = self.colors(role);
		let name = role.name();
		let alpha = alpha.map(|alpha| format!("/{alpha}")).unwrap_or_default();
		let dark_class = format!(
			"{utility}-[var(--lk-auth-{name}-dark,var(--lk-auth-{name},{}))]{alpha}",
			hex_color(dark)
		);

		if prefix.split(':').any(|variant| variant == "dark") {
			let _ = write!(out, "{prefix}{dark_class}");

			return;
		}

		let _ = write!(
			out,
			"{prefix}{utility}-[var(--lk-auth-{name},{})]{alpha} dark:{prefix}{dark_class}",
			hex_color(light)
		);
	}
}

/// Splits `md:hover:bg-primary/90` into `md:hover:` and `bg-primary/90`,
/// ignoring colons inside an arbitrary value's brackets.
pub(crate) fn split_variants(class: &str) -> (&str, &str) {
	let mut depth = 0_i32;
	let mut split = 0;

	for (index, character) in class.char_indices() {
		match character {
			'[' | '(' => depth += 1,
			']' | ')' => depth -= 1,
			':' if depth == 0 => split = index + 1,
			_ => {}
		}
	}

	class.split_at(split)
}

/// `bg-primary/90` as (`bg`, [`Role::Primary`], `90`), when the utility
/// colours something with a role.
fn role_utility(utility: &str) -> Option<(&str, Role, Option<&str>)> {
	let (name, rest) = utility.split_once('-')?;

	if !matches!(name, "bg" | "text" | "border") {
		return None;
	}

	let (role, alpha) = match rest.split_once('/') {
		Some((role, alpha)) => (role, Some(alpha)),
		None => (rest, None),
	};

	Some((name, Role::from_name(role)?, alpha))
}

fn hex_color(color: Color) -> String {
	format!(
		"#{:02x}{:02x}{:02x}{:02x}",
		color.red(),
		color.green(),
		color.blue(),
		color.alpha()
	)
}

fn length(value: &str) -> String {
	match ThemeLength::parse(value) {
		Ok(_) => value.trim().to_owned(),
		Err(error) => panic!("{error}"),
	}
}

fn is_name(name: &str) -> bool {
	name.starts_with(|first: char| first.is_ascii_lowercase())
		&& name.chars().all(|character| {
			character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
		})
}
