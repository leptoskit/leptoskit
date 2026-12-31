//! What a crash report says, and nothing else it could say.
//!
//! A crash's message often holds what someone was doing: a payee, an amount,
//! an address. So a [`Report`] has no message, and no field that could carry
//! one. Every field's type is a [`Field`]: a number, a choice from a list,
//! an id, or text of one narrow shape, such as a source file's name. No text
//! in a report can hold a space, a quote, `<`, or `@`.
//!
//! The compiler keeps it so. A report is written field by field through
//! [`Field`], which nothing outside this module can implement, and `String`
//! doesn't: a field of free text doesn't compile.
//!
//! The service reads the same types back, and refuses a report with a field
//! that isn't one of them.

/// The most reports one request holds.
pub const MAX_REPORTS: usize = 16;

/// The most of a stack one report holds.
pub const MAX_FRAMES: usize = 32;

/// The longest name of a function, a file, or an error, in bytes.
const MAX_NAME_BYTES: usize = 160;

/// Endings a source file's name can have.
const SOURCE_ENDINGS: &[&str] = &[
	".rs", ".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".wasm", ".swift", ".kt", ".java", ".c",
	".cc", ".cpp", ".m", ".h",
];

mod sealed {
	pub trait Sealed {}
}

/// What a crash report can be made of. Nothing outside this module can
/// implement it, so a report can't gain a field that holds free text.
#[diagnostic::on_unimplemented(
	message = "a crash report can't hold a `{Self}`",
	note = "a report holds no free text, because text about a crash can hold what someone was \
	        doing: use a number, a list of choices, or one of the types in `crash`"
)]
pub trait Field: sealed::Sealed {
	/// Adds the field to `json`.
	fn write(&self, json: &mut String);
}

/// Declares a struct of [`Field`]s: written as a JSON object, and read back
/// only when every field is one it declares.
macro_rules! fields {
	($($(#[$about:meta])* pub struct $name:ident { $($(#[$doc:meta])* pub $field:ident: $type:ty,)+ })+) => {$(
		$(#[$about])*
		#[derive(Clone, Debug, PartialEq, Eq)]
		#[cfg_attr(feature = "ops", derive(serde::Deserialize), serde(deny_unknown_fields))]
		pub struct $name {
			$($(#[$doc])* pub $field: $type,)+
		}

		impl sealed::Sealed for $name {}

		impl Field for $name {
			fn write(&self, json: &mut String) {
				let mut before = '{';
				$(
					json.push(before);
					json.push_str(concat!("\"", stringify!($field), "\":"));
					Field::write(&self.$field, json);
					before = ',';
				)+
				let _ = before;
				json.push('}');
			}
		}
	)+};
}

/// Declares text of one shape. The shape allows nothing that JSON escapes.
macro_rules! texts {
	($($(#[$about:meta])* pub struct $name:ident($max:expr, $shape:expr);)+) => {$(
		$(#[$about])*
		#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
		#[cfg_attr(feature = "ops", derive(serde::Deserialize), serde(try_from = "String"))]
		pub struct $name(String);

		impl $name {
			/// `text`, or `None` when it isn't written like one.
			pub fn new(text: impl Into<String>) -> Option<Self> {
				let text = text.into();
				let shape: fn(&str) -> bool = $shape;
				(!text.is_empty() && text.len() <= $max && shape(&text)).then_some(Self(text))
			}

			pub fn as_str(&self) -> &str {
				&self.0
			}
		}

		impl sealed::Sealed for $name {}

		impl Field for $name {
			fn write(&self, json: &mut String) {
				write_text(json, &self.0);
			}
		}

		#[cfg(feature = "ops")]
		impl TryFrom<String> for $name {
			type Error = &'static str;

			fn try_from(text: String) -> Result<Self, Self::Error> {
				Self::new(text).ok_or(concat!("not written like a ", stringify!($name)))
			}
		}
	)+};
}

/// Declares a list of choices, written in lower case.
macro_rules! choices {
	($($(#[$about:meta])* pub enum $name:ident { $($(#[$doc:meta])* $choice:ident = $text:literal,)+ })+) => {$(
		$(#[$about])*
		#[derive(Clone, Copy, Debug, PartialEq, Eq)]
		#[cfg_attr(
			feature = "ops",
			derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)
		)]
		pub enum $name {
			$($(#[$doc])* #[cfg_attr(feature = "ops", serde(rename = $text))] $choice,)+
		}

		impl $name {
			pub const fn as_str(self) -> &'static str {
				match self {
					$(Self::$choice => $text,)+
				}
			}

			/// The choice written `text`.
			pub fn parse(text: &str) -> Option<Self> {
				match text {
					$($text => Some(Self::$choice),)+
					_ => None,
				}
			}
		}

		impl sealed::Sealed for $name {}

		impl Field for $name {
			fn write(&self, json: &mut String) {
				write_text(json, self.as_str());
			}
		}
	)+};
}

fields! {
	/// The body of a request: up to [`MAX_REPORTS`] reports.
	pub struct Reports {
		pub reports: Few<Report, MAX_REPORTS>,
	}

	/// One crash, as one visit saw it.
	pub struct Report {
		/// Made when it happened, so a report sent twice is stored once.
		pub id: Id,
		/// The visit: made at random when the app starts and never saved, so
		/// it says that two crashes are from one visit and not whose it was.
		pub session: Id,
		/// How many seconds ago it happened.
		pub ago: u32,
		pub kind: Kind,
		pub error: ErrorName,
		/// Where the panic or the error was raised.
		pub place: Option<Place>,
		/// The stack, innermost first.
		pub frames: Few<Frame, MAX_FRAMES>,
		/// The app's version.
		pub version: Version,
		/// The build, as its Wasm module says, which finds the names of its
		/// functions.
		pub build: Option<Id>,
		pub platform: Platform,
		/// The operating system's version.
		pub os: Option<Version>,
		/// The pattern of the route that was shown.
		pub route: Option<Route>,
		/// How often this crash happened in this visit.
		pub times: u32,
	}

	/// One function on the stack.
	pub struct Frame {
		/// Its name, when the build has names.
		pub symbol: Option<Symbol>,
		/// Its index in the Wasm module, which a build's names turn into a
		/// name.
		pub function: Option<u32>,
		/// Where it was. For a Wasm function that's the module's file, on
		/// line 0, and the column is the byte in it.
		pub place: Option<Place>,
	}

	/// A line of the app's source.
	pub struct Place {
		pub file: SourceFile,
		pub line: u32,
		pub column: u32,
	}
}

choices! {
	/// What went wrong.
	pub enum Kind {
		Panic = "panic",
		/// An error nothing caught.
		Error = "error",
		/// A promise that failed with nothing waiting for it.
		Rejection = "rejection",
	}

	/// Where the app was running.
	pub enum Platform {
		Web = "web",
		/// The app's own server. Only the app can send these.
		Server = "server",
		Macos = "macos",
		Ios = "ios",
		Android = "android",
		Windows = "windows",
		Linux = "linux",
		Terminal = "terminal",
		Extension = "extension",
	}
}

texts! {
	/// An error's type, such as `panic`, `TypeError`, or `db::Error`.
	pub struct ErrorName(64, |text| {
		text.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_')
			&& text.chars().all(|letter| letter.is_ascii_alphanumeric() || "_:".contains(letter))
	});

	/// A function's name, such as `app::budget::save::{closure}`: without the
	/// types it was built for, so every build of it is one name. Make one
	/// with [`Symbol::simplified`].
	pub struct Symbol(MAX_NAME_BYTES, |text| {
		text.chars().all(|letter| letter.is_ascii_alphanumeric() || "_:{}#$.".contains(letter))
	});

	/// A source file's path inside its project, such as `src/budget.rs`. Make
	/// one with [`SourceFile::within_project`], which leaves out where the
	/// project was on the computer that built it.
	pub struct SourceFile(MAX_NAME_BYTES, |text| {
		!text.starts_with('/')
			&& !text.contains("..")
			&& SOURCE_ENDINGS.iter().any(|ending| text.ends_with(ending))
			&& text.chars().all(|letter| letter.is_ascii_alphanumeric() || "_-+./".contains(letter))
	});

	/// A version, such as `1.4.0`, `2.0.0-beta.1`, or `17.5`.
	pub struct Version(40, |text| {
		text.starts_with(|first: char| first.is_ascii_digit())
			&& text.chars().all(|letter| letter.is_ascii_alphanumeric() || ".-+".contains(letter))
	});

	/// A route's pattern, such as `/notes/:note`: see
	/// [`wire::is_route_pattern`](crate::wire::is_route_pattern).
	pub struct Route(crate::wire::MAX_ROUTE_BYTES, crate::wire::is_route_pattern);
}

impl Reports {
	/// The request's body.
	#[must_use]
	pub fn to_json(&self) -> String {
		let mut json = String::new();
		self.write(&mut json);
		json
	}
}

impl Report {
	/// The report on its own, as the service keeps it.
	#[must_use]
	pub fn to_json(&self) -> String {
		let mut json = String::new();
		self.write(&mut json);
		json
	}
}

impl ErrorName {
	/// What a panic is called: it has no type of its own.
	#[must_use]
	pub fn panic() -> Self {
		Self("panic".to_owned())
	}

	/// What an error without a name is called.
	#[must_use]
	pub fn unknown() -> Self {
		Self("Error".to_owned())
	}
}

impl Version {
	/// `version`, or `0` when it isn't written like one.
	#[must_use]
	pub fn or_zero(version: &str) -> Self {
		Self::new(version).unwrap_or_else(|| Self("0".to_owned()))
	}
}

impl Symbol {
	/// A function's name as a stack gives it, without its hash, its type
	/// parameters, or the trait it's from: `<app::Page as View>::draw::h1f…`
	/// is `app::Page::draw`.
	pub fn simplified(name: &str) -> Option<Self> {
		let name = match name.rsplit_once("::h") {
			Some((name, hash))
				if hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
			{
				name
			}
			_ => name,
		};
		let mut text = String::new();
		let mut rest = name.trim();

		if let Some(inner) = rest.strip_prefix('<') {
			let end = closing(inner)?;
			let owner = &inner[..end];
			let owner = owner.split_once(" as ").map_or(owner, |(owner, _)| owner);
			let owner = owner.trim_start_matches(['&', '*', '(', '[']);
			let owner = ["mut ", "const ", "dyn "]
				.iter()
				.fold(owner, |owner, word| {
					owner.strip_prefix(word).unwrap_or(owner)
				});
			text.push_str(Self::simplified(owner.trim_end_matches([')', ']']))?.as_str());
			rest = &inner[end + 1..];
		}

		while let Some(start) = rest.find('<') {
			text.push_str(rest[..start].trim_end_matches("::"));
			let inner = &rest[start + 1..];
			rest = &inner[closing(inner)? + 1..];
		}

		text.push_str(rest);
		Self::new(text.replace("{{", "{").replace("}}", "}"))
	}
}

/// Where the `>` that closes a `<` just before `text` is.
fn closing(text: &str) -> Option<usize> {
	let mut depth = 1;
	let mut before = ' ';

	for (at, letter) in text.char_indices() {
		match letter {
			'<' => depth += 1,
			// `->` in a function's type closes nothing.
			'>' if before != '-' => depth -= 1,
			_ => {}
		}

		if depth == 0 {
			return Some(at);
		}

		before = letter;
	}

	None
}

impl SourceFile {
	/// The file at `path`, which can be absolute or an address, from its
	/// project's folder: `/home/someone/app/src/budget.rs` is
	/// `src/budget.rs`, and a crate keeps its own name, as in
	/// `serde-1.0.0/src/lib.rs`.
	pub fn within_project(path: &str) -> Option<Self> {
		let path = path.replace('\\', "/");
		let path = path.split(['?', '#']).next()?;
		let name = path.rsplit('/').next()?;
		let is_absolute = path.starts_with('/') || path.contains(':') || path.contains("..");

		if !is_absolute {
			return Self::new(path).or_else(|| Self::new(name));
		}

		let dependency = path
			.split_once("/registry/src/")
			.or_else(|| path.split_once("/rustc/"))
			.and_then(|(_, rest)| rest.split_once('/'))
			.and_then(|(_, rest)| Self::new(rest));

		if dependency.is_some() {
			return dependency;
		}

		path.rfind("/src/")
			.filter(|_| !path.contains("://"))
			.and_then(|at| Self::new(&path[at + 1..]))
			.or_else(|| Self::new(name))
	}
}

/// Sixteen bytes that name a report or a visit, written like a UUID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(
	feature = "ops",
	derive(serde::Deserialize),
	serde(try_from = "String")
)]
pub struct Id(pub [u8; 16]);

impl Id {
	/// The id written `text`, in lower-case hex with a UUID's hyphens.
	pub fn parse(text: &str) -> Option<Self> {
		let mut bytes = [0_u8; 16];
		let mut digits = text.bytes().filter(|byte| *byte != b'-');

		for byte in &mut bytes {
			let high = char::from(digits.next()?).to_digit(16)?;
			let low = char::from(digits.next()?).to_digit(16)?;
			*byte = u8::try_from(high * 16 + low).ok()?;
		}

		let id = Self(bytes);
		(id.to_string() == text).then_some(id)
	}
}

impl std::fmt::Display for Id {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		for (index, byte) in self.0.iter().enumerate() {
			if matches!(index, 4 | 6 | 8 | 10) {
				f.write_str("-")?;
			}

			write!(f, "{byte:02x}")?;
		}

		Ok(())
	}
}

#[cfg(feature = "ops")]
impl TryFrom<String> for Id {
	type Error = &'static str;

	fn try_from(text: String) -> Result<Self, Self::Error> {
		Self::parse(&text).ok_or("not written like an id")
	}
}

impl sealed::Sealed for Id {}

impl Field for Id {
	fn write(&self, json: &mut String) {
		write_text(json, &self.to_string());
	}
}

/// At most `MAX` of something.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(
	feature = "ops",
	derive(serde::Deserialize),
	serde(try_from = "Vec<T>", bound = "T: serde::Deserialize<'de>")
)]
pub struct Few<T, const MAX: usize>(Vec<T>);

impl<T, const MAX: usize> Few<T, MAX> {
	/// The first `MAX` of `items`.
	pub fn first(items: impl IntoIterator<Item = T>) -> Self {
		Self(items.into_iter().take(MAX).collect())
	}

	pub fn into_vec(self) -> Vec<T> {
		self.0
	}
}

impl<T, const MAX: usize> std::ops::Deref for Few<T, MAX> {
	type Target = [T];

	fn deref(&self) -> &[T] {
		&self.0
	}
}

#[cfg(feature = "ops")]
impl<T, const MAX: usize> TryFrom<Vec<T>> for Few<T, MAX> {
	type Error = &'static str;

	fn try_from(items: Vec<T>) -> Result<Self, Self::Error> {
		if items.len() > MAX {
			return Err("too many");
		}

		Ok(Self(items))
	}
}

impl<T: Field, const MAX: usize> sealed::Sealed for Few<T, MAX> {}

impl<T: Field, const MAX: usize> Field for Few<T, MAX> {
	fn write(&self, json: &mut String) {
		json.push('[');

		for (index, item) in self.0.iter().enumerate() {
			if index > 0 {
				json.push(',');
			}

			item.write(json);
		}

		json.push(']');
	}
}

impl<T: Field> sealed::Sealed for Option<T> {}

impl<T: Field> Field for Option<T> {
	fn write(&self, json: &mut String) {
		match self {
			Some(value) => value.write(json),
			None => json.push_str("null"),
		}
	}
}

impl sealed::Sealed for u32 {}

impl Field for u32 {
	fn write(&self, json: &mut String) {
		json.push_str(&self.to_string());
	}
}

/// Adds text of one of the shapes above, which hold nothing to escape.
fn write_text(json: &mut String, text: &str) {
	json.push('"');
	json.push_str(text);
	json.push('"');
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn no_text_in_a_report_can_be_prose_markup_or_an_address() {
		for text in [
			"Paid Jane",
			"<script>",
			"jane@example.com",
			"a\"b",
			"a\\b",
			"a\nb",
			"https://example.com/?q=jane",
			"",
		] {
			assert_eq!(ErrorName::new(text), None, "{text:?}");
			assert_eq!(Symbol::new(text), None, "{text:?}");
			assert_eq!(SourceFile::new(text), None, "{text:?}");
			assert_eq!(Version::new(text), None, "{text:?}");
			assert_eq!(Route::new(text), None, "{text:?}");
		}
	}

	#[test]
	fn a_symbol_leaves_out_hashes_types_and_traits() {
		for (name, simple) in [
			("app::budget::save", "app::budget::save"),
			("app::save::h0123456789abcdef", "app::save"),
			("app::save::{{closure}}", "app::save::{closure}"),
			("<app::Page as ui::View>::draw", "app::Page::draw"),
			("<&mut app::Page as ui::View>::draw", "app::Page::draw"),
			(
				"app::map::<alloc::string::String, u8>::run",
				"app::map::run",
			),
			("app::call<fn(u8) -> Vec<u8>>", "app::call"),
			("<app::List<T> as Drop>::drop", "app::List::drop"),
		] {
			assert_eq!(
				Symbol::simplified(name).as_ref().map(Symbol::as_str),
				Some(simple),
				"{name}"
			);
		}

		assert_eq!(Symbol::simplified("Paid Jane 20"), None);
		assert_eq!(Symbol::simplified("<app::Page"), None);
	}

	#[test]
	fn a_source_file_leaves_out_where_it_was_built() {
		for (path, file) in [
			("src/budget.rs", "src/budget.rs"),
			("crates/app/src/budget.rs", "crates/app/src/budget.rs"),
			("/home/jane/app/src/budget.rs", "src/budget.rs"),
			("/home/jane/src/app/budget.rs", "src/app/budget.rs"),
			("C:\\Users\\jane\\app\\src\\budget.rs", "src/budget.rs"),
			("/home/jane/budget.rs", "budget.rs"),
			("../jane/budget.rs", "budget.rs"),
			(
				"/home/jane/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/serde-1.0.0/src/lib.rs",
				"serde-1.0.0/src/lib.rs",
			),
			(
				"/rustc/0123456789abcdef/library/core/src/option.rs",
				"library/core/src/option.rs",
			),
			(
				"https://jane.example/pkg/app-1a2b.js?user=jane",
				"app-1a2b.js",
			),
			("https://jane.example/jane/src/app.js", "app.js"),
		] {
			assert_eq!(
				SourceFile::within_project(path)
					.as_ref()
					.map(SourceFile::as_str),
				Some(file),
				"{path}"
			);
		}

		assert_eq!(SourceFile::within_project("https://example.com/jane"), None);
	}

	#[test]
	fn an_id_reads_back_only_as_it_is_written() {
		let id = Id([0xAB; 16]);
		assert_eq!(id.to_string(), "abababab-abab-abab-abab-abababababab");
		assert_eq!(Id::parse(&id.to_string()), Some(id));

		for text in [
			"",
			"abab",
			"abababababababababababababababab",
			"ABABABAB-abab-abab-abab-abababababab",
		] {
			assert_eq!(Id::parse(text), None, "{text:?}");
		}
	}
}
