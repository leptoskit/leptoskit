//! The branded email: a card with a masthead over a footer, and the parts
//! that go on it.

use crate::Body;
use crate::Brand;
use crate::Button;
use crate::Color;
use crate::Column;
use crate::Container;
use crate::Element;
use crate::Head;
use crate::Heading;
use crate::Hr;
use crate::Html;
use crate::IntoNode;
use crate::Link;
use crate::Node;
use crate::Palette;
use crate::Preview;
use crate::Problem;
use crate::Row;
use crate::Section;
use crate::Span;
use crate::Text;
use crate::WebUrl;
use crate::clean;
use crate::wrap;

/// An email ready to send: its subject, and its body twice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
	/// The subject, on one line.
	pub subject: String,
	/// The HTML body.
	pub html: String,
	/// The plain-text body, which says the same.
	pub text: String,
}

impl Message {
	/// What Gmail would cut from the email: see [`check`](crate::check()).
	#[must_use]
	pub fn problems(&self) -> Vec<Problem> {
		crate::check(&self.html)
	}
}

/// An email in a brand's look, for anything no
/// [template](crate::templates) covers. Made with [`Brand::email`].
///
/// ```
/// use leptoskit_email::Brand;
/// use leptoskit_email::Color;
/// use leptoskit_email::Detail;
/// use leptoskit_email::WebUrl;
///
/// let brand = Brand::new("Notes", Color::hex(0x3b5bdb));
/// let link = WebUrl::parse("https://notes.example/exports/42")?;
/// let message = brand
/// 	.email("Your export is ready")
/// 	.to("ada@example.com")
/// 	.preview("All 312 notes, in one file.")
/// 	.child(brand.heading("Your export is ready"))
/// 	.child(brand.text("All your notes are in one file. The link works for a week."))
/// 	.child(brand.details(&[Detail::new("Notes", "312"), Detail::new("Size", "4.1 MB")]))
/// 	.child(brand.button("Download", &link))
/// 	.render();
///
/// assert_eq!(message.subject, "Your export is ready");
/// assert!(message.text.contains("Download: https://notes.example/exports/42"));
/// # Ok::<(), leptoskit_email::NotAWebUrl>(())
/// ```
#[derive(Clone, Debug)]
pub struct BrandedEmail<'a> {
	brand: &'a Brand,
	subject: String,
	preview: String,
	recipient: Option<String>,
	content: Vec<Node>,
}

impl BrandedEmail<'_> {
	/// Sets the line an inbox shows after the subject.
	#[must_use]
	pub fn preview(mut self, preview: impl AsRef<str>) -> Self {
		self.preview = clean::headline(preview.as_ref(), &self.brand.name);
		self
	}

	/// Sets the address it goes to, which the footer names.
	#[must_use]
	pub fn to(mut self, recipient: impl AsRef<str>) -> Self {
		let recipient = clean::one_line(recipient.as_ref());
		self.recipient = (!recipient.is_empty()).then_some(recipient);
		self
	}

	/// Adds to the card.
	#[must_use]
	pub fn child(mut self, child: impl IntoNode) -> Self {
		child.push_into(&mut self.content);
		self
	}

	/// The email's tree, before it's rendered.
	#[must_use]
	pub fn document(self) -> Element {
		let brand = self.brand;
		let (lang, dir) = (brand.lang.as_str(), brand.direction());
		let page = brand.tint("bg", |palette| palette.page);
		let ink = brand.tint("text", |palette| palette.ink);
		let card = brand
			.edged(
				Section(),
				brand.shape.card_border,
				brand.shape.card_radius,
				|palette| palette.edge,
			)
			.class(brand.tint("bg", |palette| palette.card))
			.child(
				Section()
					.class("px-6 py-7 sm:px-10 sm:py-10")
					.child(brand.masthead())
					.children(self.content),
			);

		Html()
			.lang(lang)
			.dir(dir)
			.child(Head().title(&self.subject))
			.child_opt((!self.preview.is_empty()).then(|| Preview(&self.preview)))
			.child(
				// The body's language and direction reach the cell that
				// mirrors it, which is all some mail apps keep.
				Body()
					.lang(lang)
					.dir(dir)
					.class(format!(
						"{page} {ink} font-sans py-6 px-3 sm:py-10 sm:px-4 antialiased"
					))
					.child(
						Container()
							.class("max-w-[560px]")
							.child(card)
							.child(brand.foot(self.recipient.as_deref())),
					),
			)
	}

	/// Renders the email.
	#[must_use]
	pub fn render(self) -> Message {
		let subject = self.subject.clone();
		let rendered = crate::render(&self.document());
		Message {
			subject,
			html: rendered.html,
			text: rendered.text,
		}
	}
}

/// One thing to know, with its name: `When` and `14 January 2027`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Detail<'a> {
	/// What it is.
	pub label: &'a str,
	/// Its value.
	pub value: &'a str,
}

impl<'a> Detail<'a> {
	/// A detail from its name and its value.
	#[must_use]
	pub const fn new(label: &'a str, value: &'a str) -> Self {
		Self { label, value }
	}
}

/// The parts of an email, in the brand's look. Each escapes what it's
/// given and puts it on one line. A web address in it stays words: the only
/// links made here are the ones given as a [`WebUrl`]. An email address is
/// left as it is, for people to copy, so a mail app may make a link of it,
/// as it may of a phone number.
impl Brand {
	/// Starts an email with this subject.
	#[must_use]
	pub fn email(&self, subject: impl AsRef<str>) -> BrandedEmail<'_> {
		BrandedEmail {
			brand: self,
			subject: clean::subject(subject.as_ref(), &self.name),
			preview: String::new(),
			recipient: None,
			content: Vec::new(),
		}
	}

	/// The email's title.
	#[must_use]
	pub fn heading(&self, text: impl AsRef<str>) -> Element {
		let text = clean::unlinked(&clean::one_line(text.as_ref()));
		wrap::breaking(Heading(wrap::held(&text)).class(format!(
			"m-0 mb-3 text-[24px] leading-[31px] font-semibold tracking-tight {}",
			self.ink()
		)))
	}

	/// A paragraph.
	#[must_use]
	pub fn text(&self, text: impl AsRef<str>) -> Element {
		self.sentence(text.as_ref(), &[])
	}

	/// A paragraph in which each of `names`, a person, a team or an
	/// address, stands out wherever it appears. Someone typed them, so
	/// they're the part of a sentence a reader should be able to tell from
	/// the app's own words.
	#[must_use]
	pub fn sentence(&self, text: &str, names: &[&str]) -> Element {
		wrap::breaking(
			Text("")
				.class(format!(
					"m-0 mb-5 text-[16px] leading-[25px] {}",
					self.ink()
				))
				.children(self.with_names(text, names)),
		)
	}

	/// Small print.
	#[must_use]
	pub fn note(&self, text: impl AsRef<str>) -> Element {
		wrap::breaking(
			Text(wrap::held(&clean::unlinked(&clean::one_line(
				text.as_ref(),
			))))
			.class(format!("m-0 text-[13px] leading-[20px] {}", self.muted())),
		)
	}

	/// The one button. In plain text it's its label and its link.
	#[must_use]
	pub fn button(&self, label: impl AsRef<str>, link: &WebUrl) -> Element {
		let label = clean::unlinked(&clean::one_line(label.as_ref()));
		let button = Button(label, link.as_str()).class(format!(
			"{} {} px-6 py-[14px] text-[16px] leading-[20px] font-semibold text-center",
			self.tint("bg", |palette| palette.accent),
			self.tint("text", Palette::on_accent),
		));
		let border = self.shape.button_border;
		let fades = self.light.button_fades() || self.dark.button_fades();
		Section().class("mb-6").child(self.edged(
			button,
			border.max(u16::from(fades)),
			self.shape.button_radius,
			|palette| palette.button_edge(border > 0),
		))
	}

	/// A button's link written out, for a mail app that doesn't open it.
	/// The plain text leaves it out, as the button already says it there.
	#[must_use]
	pub fn link_again(&self, link: &WebUrl) -> Element {
		let look = format!("{} underline underline-offset-[3px]", self.ink());
		self.well()
			.skip_in_text()
			.child(self.note(&self.words.open_link).class("mb-1"))
			.child(wrap::web_link(
				link.as_str(),
				"font-mono text-[13px] leading-[20px]",
				&look,
			))
	}

	/// A one-time code, large enough to read across a desk. Six or eight
	/// digits are drawn as two halves, and still copy as one number.
	#[must_use]
	pub fn code(&self, code: impl AsRef<str>) -> Element {
		let code = clean::unlinked(&clean::one_line(code.as_ref()));
		let halves = (matches!(code.len(), 6 | 8)
			&& code.bytes().all(|byte| byte.is_ascii_digit()))
		.then(|| code.split_at(code.len() / 2));
		// Tracking also follows the last letter, so the start is padded by
		// as much to centre the code.
		let line = Text("")
			.class(format!(
				"m-0 font-mono text-[26px] leading-[34px] font-semibold tracking-[0.12em] \
				 tabular-nums text-center {} sm:text-[34px] sm:leading-[42px]",
				self.ink()
			))
			.style("padding-left", "0.12em")
			.plain_text_as(format!("\n{code}\n\n"));
		let line = match halves {
			Some((first, second)) => line
				.child(first)
				.child(Span(second).style("padding-left", "0.35em")),
			None => line.child(code),
		};
		self.well().class("py-6").child(wrap::breaking(line))
	}

	/// Things to know, each a name over its value: when, where, how much.
	/// In plain text each is a line, `When: 14 January 2027`.
	#[must_use]
	pub fn details(&self, details: &[Detail<'_>]) -> Element {
		let last = details.len().saturating_sub(1);
		let mut well = self.well();

		for (index, detail) in details.iter().enumerate() {
			let label = clean::one_line(detail.label);
			let value = clean::one_line(detail.value);
			let row = Section()
				.class("py-[6px]")
				.plain_text_as(format!(
					"{}: {}\n",
					clean::unlinked(&label),
					clean::unlinked(&value)
				))
				.child(self.note(&label))
				.child(wrap::breaking(
					Text("")
						.class(format!("m-0 text-[16px] leading-[24px] {}", self.ink()))
						.child(self.named(&value)),
				));
			well = well.child(row);

			if index < last {
				well = well.child(self.divider().class("my-[6px]").skip_in_text());
			}
		}

		well
	}

	/// A warning: `text` after a drawn exclamation mark.
	#[must_use]
	pub fn warning(&self, text: impl AsRef<str>) -> Element {
		let alert = self.tint("text", |palette| palette.alert);
		let edge = self.tint("border", |palette| palette.alert);
		let mark = Span("!")
			.class(format!(
				"text-[13px] leading-[18px] font-bold text-center border-2 rounded-full {alert} \
				 {edge}"
			))
			.style("display", "block")
			.style("width", "18px")
			.style("height", "18px")
			.attr("aria-hidden", "true")
			.skip_in_text();
		self.well().child(
			Row()
				.child(
					Column()
						.valign("top")
						.style("width", "22px")
						.style("padding-top", "1px")
						.child(mark),
				)
				.child(gap(12))
				.child(Column().valign("top").child(self.text(text).class("mb-0"))),
		)
	}

	/// A line across.
	#[must_use]
	pub fn divider(&self) -> Element {
		Hr().class(self.tint("border", |palette| palette.line))
			.class("m-0")
			.attr("aria-hidden", "true")
			.style("border-top", format!("1px solid {}", self.light.line))
	}

	/// A filled box, for what an email is about.
	#[must_use]
	pub fn well(&self) -> Element {
		Section().class(format!(
			"{} rounded-[{}px] mb-6 px-4 py-4 sm:px-5",
			self.tint("bg", |palette| palette.well),
			self.shape.well_radius(),
		))
	}

	fn ink(&self) -> String {
		self.tint("text", |palette| palette.ink)
	}

	fn muted(&self) -> String {
		self.tint("text", |palette| palette.muted)
	}

	/// Someone's name in the ink, a step heavier than the words around it,
	/// whole on its line where it fits.
	fn named(&self, name: &str) -> Element {
		wrap::whole(&clean::unlinked(name)).class(self.ink())
	}

	/// `element` with a border in the colour of `edge`, and the brand's
	/// corners and solid shadow.
	fn edged(
		&self,
		element: Element,
		border: u16,
		radius: u16,
		edge: impl Fn(&Palette) -> Color,
	) -> Element {
		let element = rounded(element, radius);
		let element = if border > 0 {
			element
				.class("border-solid")
				.style("border-width", format!("{border}px"))
				.class(self.tint("border", edge))
		} else {
			element
		};
		let offset = self.shape.shadow;

		if offset == 0 {
			return element;
		}

		element.class(format!(
			"shadow-[{offset}px_{offset}px_0_{}] dark:shadow-[{offset}px_{offset}px_0_{}]",
			self.light.edge, self.dark.edge
		))
	}

	/// `text` with each of `names` in it as [`Brand::named`] writes one.
	fn with_names(&self, text: &str, names: &[&str]) -> Vec<Node> {
		let text = wrap::held(&clean::one_line(text));
		let mut names: Vec<(String, String)> = names
			.iter()
			.flat_map(|name| [clean::one_line(name), clean::name(name)])
			.filter(|name| !name.is_empty())
			// The sentence's last two words may be held together, and a
			// name in it with them.
			.flat_map(|name| [wrap::held(&name), name.clone()].map(|found| (found, name.clone())))
			.collect();
		names.sort_by_key(|(found, _)| std::cmp::Reverse(found.len()));
		let mut nodes = Vec::new();
		let mut plain = String::new();
		let mut rest = text.as_str();

		while let Some(next) = rest.chars().next() {
			let before = plain.chars().next_back();
			let name = names
				.iter()
				.filter(|_| !before.is_some_and(|character| character.is_ascii_alphanumeric()))
				.find(|(found, _)| {
					rest.strip_prefix(found.as_str()).is_some_and(|after| {
						!after.starts_with(|character: char| character.is_ascii_alphanumeric())
					})
				});

			if let Some((found, name)) = name {
				if !plain.is_empty() {
					nodes.push(clean::unlinked(&std::mem::take(&mut plain)).into_node());
				}

				nodes.push(
					self.named(&clean::name(name))
						.class("font-semibold")
						.into_node(),
				);
				rest = &rest[found.len()..];
			} else {
				plain.push(next);
				rest = &rest[next.len_utf8()..];
			}
		}

		if !plain.is_empty() {
			nodes.push(clean::unlinked(&plain).into_node());
		}

		nodes
	}

	/// The logo and the name, or a drawn mark and the name.
	fn masthead(&self) -> Element {
		let name = || {
			Column()
				.valign("middle")
				.child(Span(clean::name(&self.name)).class(format!(
					"text-[17px] leading-[24px] font-semibold {}",
					self.ink()
				)))
		};
		let mark = |mark: Node| Column().valign("middle").child(mark);
		let row = Row()
			.style("width", "auto")
			.align(self.start())
			.attr("width", "auto");
		let row = match &self.logo {
			Some(logo) if !logo.named => row.child(mark(logo.picture(self))),
			Some(logo) => row
				.child(mark(logo.picture(self)))
				.child(gap(12))
				.child(name()),
			None => row.child(self.monogram()).child(gap(12)).child(name()),
		};
		Section().class("mb-7").child(row)
	}

	/// The name's first letter on the accent, for a brand without a logo.
	fn monogram(&self) -> Element {
		let letter: String = self
			.name
			.chars()
			.find(|character| character.is_alphanumeric())
			.map(|character| character.to_uppercase().collect())
			.unwrap_or_default();
		rounded(Column(), self.shape.button_radius.min(10))
			.valign("middle")
			.align("center")
			.width("34")
			.attr("height", "34")
			.attr("aria-hidden", "true")
			.style("width", "34px")
			.style("height", "34px")
			.style("padding", "0")
			.class(format!(
				"{} {} text-[18px] leading-[34px] font-bold text-center",
				self.tint("bg", |palette| palette.accent),
				self.tint("text", Palette::on_accent),
			))
			.skip_in_text()
			.child(letter)
	}

	/// Under the card: who the email is for and from, where to get help,
	/// and the brand's own lines.
	fn foot(&self, recipient: Option<&str>) -> Element {
		let line = || {
			wrap::breaking(Text("").class(format!(
				"m-0 mb-1 text-[13px] leading-[20px] {}",
				self.muted()
			)))
		};
		let link_look = format!("{} underline underline-offset-[3px]", self.muted());
		let brand = match &self.url {
			// Its tap reaches past its words, as a thumb needs.
			Some(url) => Link(clean::name(&self.name), url.as_str())
				.class(&link_look)
				.style("padding", "4px 0"),
			None => Span(clean::name(&self.name)),
		};
		let sent_to = recipient.map(|recipient| {
			let recipient = wrap::whole(&clean::unlinked(recipient)).into_node();
			line().children(fill(
				&self.words.sent_to,
				&[("{recipient}", recipient), ("{brand}", brand.into_node())],
			))
		});
		let support = self.support.as_deref().map(|support| {
			let support = match WebUrl::parse(support) {
				Ok(url) => Link("", url.as_str())
					.class(&link_look)
					.child(wrap::web_address(url.host())),
				Err(_) => wrap::whole(&clean::one_line(support)),
			};
			line().children(fill(
				&self.words.support,
				&[("{support}", support.into_node())],
			))
		});
		let footer = self
			.footer
			.iter()
			.map(|words| line().child(clean::one_line(words)));

		Section()
			.class("pt-6 px-2 text-center")
			.child_opt(sent_to)
			.child_opt(support)
			.children(footer)
	}
}

/// A column that only keeps two others apart, in either direction.
fn gap(width: u16) -> Element {
	Column()
		.width(width.to_string())
		.style("width", format!("{width}px"))
		.style("font-size", "1px")
		.skip_in_text()
		.child("\u{a0}")
}

/// `element` with round corners, or as it is for a square brand.
fn rounded(element: Element, radius: u16) -> Element {
	if radius > 0 {
		element.class(format!("rounded-[{radius}px]"))
	} else {
		element
	}
}

/// `sentence` with each placeholder replaced by its node. What a node says
/// is never searched for another placeholder.
fn fill(sentence: &str, values: &[(&str, Node)]) -> Vec<Node> {
	let mut nodes = Vec::new();
	let mut rest = sentence;

	while let Some((at, placeholder, value)) = values
		.iter()
		.filter_map(|(placeholder, value)| Some((rest.find(placeholder)?, placeholder, value)))
		.min_by_key(|(at, ..)| *at)
	{
		if at > 0 {
			nodes.push(rest[..at].into_node());
		}

		nodes.push(value.clone());
		rest = &rest[at + placeholder.len()..];
	}

	if !rest.is_empty() {
		nodes.push(rest.into_node());
	}

	nodes
}
