//! The parts of a session: its tab, the conversation pinned to the newest
//! message, the footer, and the context sidebar.

use leptoskit::prelude::*;
use leptoskit_native::TextSpan;

use super::Hints;
use crate::Change;
use crate::DiffLine;
use crate::Message;
use crate::Opencode;
use crate::Part;
use crate::highlight;
use crate::markdown;
use crate::theme;

/// The sidebar shows from 121 cells wide, as opencode's does.
const WITH_SIDEBAR: &str = "min-[968px]";

/// Diffs split side by side once the conversation is wider than 120 cells:
/// 167 cells with the sidebar.
const SPLIT_DIFF: &str = "min-[1336px]";

/// The session's tab and the new-tab button.
#[component]
pub fn Tabs(state: &Opencode) -> Element {
	View()
		.class("flex-row")
		.child(
			View()
				.class("bg-[#1e1e1e] pl-6 pr-2")
				.child(Text(state.session.title.clone()).class("font-bold")),
		)
		.child(
			View()
				.class("px-2")
				.child(Text("+").class("text-[#808080]")),
		)
}

/// The messages, pinned to the bottom once they outgrow the space, the way
/// a chat follows its newest message.
#[component]
pub fn Conversation(state: &Opencode) -> Element {
	let mut items = Vec::new();

	for message in &state.session.messages {
		match message {
			Message::User(text) => {
				items.push(
					View()
						.class("bg-[#141414] border-l-2 border-[#5c9cf5] py-4 pl-6")
						.child(Text(text.clone())),
				);
			}
			Message::Assistant {
				parts,
				agent,
				timing,
			} => {
				items.extend(parts.iter().flat_map(part));
				items.push(Prose(
					Text("").spans([
						TextSpan::new(agent.name()).color(agent.color()),
						TextSpan::new(format!(" · {} · {timing}", state.model.name))
							.color(theme::MUTED),
					]),
				));
			}
		}
	}

	View()
		.id("conversation")
		.class("flex-1 overflow-hidden justify-end")
		.child(
			View()
				.class("min-h-full shrink-0 pt-4 pb-4 gap-4")
				.children(Fragment::new().with(items)),
		)
}

/// One step of an agent's turn, as one or more blocks.
fn part(part: &Part) -> Vec<Element> {
	match part {
		Part::Text(source) => markdown::blocks(source)
			.into_iter()
			.map(|lines| Prose(View().children(Fragment::new().with(lines))))
			.collect(),
		Part::Explored(summary) => {
			vec![Prose(Text(format!("→ {summary}")).class("text-[#808080]"))]
		}
		Part::Edit { file, lines } => {
			vec![Tool(
				Text("").spans([
					TextSpan::new("← Edit").color(theme::MUTED),
					TextSpan::new(" "),
					TextSpan::new(file.clone()).color(theme::MUTED),
				]),
				Diff(lines),
			)]
		}
		Part::Shell { command, output } => {
			vec![Tool(
				Text(format!("$ {command}")),
				Text(output.clone()).class("text-[#808080]"),
			)]
		}
	}
}

/// Agent prose, indented past the message bars.
#[component]
fn Prose(content: Element) -> Element {
	View().class("pl-6").children(Fragment::new().with(content))
}

/// A tool call's panel. Its left border is the page color, which reads as a
/// thin notch in the terminal.
#[component]
fn Tool(title: Element, body: Element) -> Element {
	View()
		.class("bg-[#141414] border-l-2 border-[#0a0a0a] py-4 pl-6 gap-4")
		.children(Fragment::new().with(title).with(body))
}

/// A diff: a gutter of line numbers and signs, then highlighted code, with
/// changed lines on red or green. Wide conversations show it split, the old
/// file on the left and the new one on the right, pairing each removed line
/// with the added line that replaced it.
#[component]
fn Diff(lines: &[DiffLine]) -> Element {
	let digits = lines
		.iter()
		.map(|line| line.number.to_string().len())
		.max()
		.unwrap_or(1);

	let unified = lines
		.iter()
		.map(|line| View().class("flex-row").children(diff_line(line, digits)));
	let split = split_rows(lines).into_iter().map(|(old, new)| {
		View()
			.class("flex-row")
			.child(
				View().class("flex-1 flex-row").children(
					old.into_iter()
						.flat_map(|line| diff_line(line, digits))
						.collect::<Fragment>(),
				),
			)
			.child(
				View().class("flex-1 flex-row").children(
					new.into_iter()
						.flat_map(|line| diff_line(line, digits))
						.collect::<Fragment>(),
				),
			)
	});

	View()
		.class("ml-2")
		.child(
			View()
				.class(format!("{SPLIT_DIFF}:hidden"))
				.children(unified.collect::<Fragment>()),
		)
		.child(
			View()
				.class(format!("hidden {SPLIT_DIFF}:flex"))
				.children(split.collect::<Fragment>()),
		)
}

/// The gutter and the code of one diff line.
fn diff_line(line: &DiffLine, digits: usize) -> [Element; 2] {
	let (gutter, code, sign, sign_color) = match line.change {
		Change::Kept => ("", "", ' ', theme::TEXT),
		Change::Added => ("bg-[#1b2b34]", "bg-[#20303b]", '+', theme::DIFF_ADDED_SIGN),
		Change::Removed => (
			"bg-[#2d1f26]",
			"bg-[#37222c]",
			'-',
			theme::DIFF_REMOVED_SIGN,
		),
	};

	[
		View().class(format!("{gutter} shrink-0")).child(
			Text("").spans([
				TextSpan::new(no_break(&format!(" {:>digits$}", line.number)))
					.color(theme::DIFF_LINE_NUMBER),
				TextSpan::new(no_break(&format!(" {sign} "))).color(sign_color),
			]),
		),
		View()
			.class(format!("{code} flex-1"))
			.child(Text("").spans(highlight::rust(&line.code))),
	]
}

/// Side-by-side rows: kept lines on both sides, and each run of removed
/// lines beside the run of added lines that follows it.
fn split_rows(lines: &[DiffLine]) -> Vec<(Option<&DiffLine>, Option<&DiffLine>)> {
	let mut rows = Vec::new();
	let mut index = 0;

	while index < lines.len() {
		if lines[index].change == Change::Kept {
			rows.push((Some(&lines[index]), Some(&lines[index])));
			index += 1;
			continue;
		}

		let removed: Vec<&DiffLine> = lines[index..]
			.iter()
			.take_while(|line| line.change == Change::Removed)
			.collect();
		index += removed.len();
		let added: Vec<&DiffLine> = lines[index..]
			.iter()
			.take_while(|line| line.change == Change::Added)
			.collect();
		index += added.len();

		for row in 0..removed.len().max(added.len()) {
			rows.push((removed.get(row).copied(), added.get(row).copied()));
		}
	}

	rows
}

/// The path on the left; context use and the palette hint on the right.
#[component]
pub fn Footer(state: &Opencode) -> Element {
	View()
		.id("session-footer")
		.class("mt-2 flex-row justify-between")
		.child(Text(state.directory.clone()).class("text-[#808080]"))
		.child(
			View()
				.class("flex-row gap-4")
				.child(Text(context_summary(state)).class("text-[#808080]"))
				.child(Hints::builder().pairs(&[("ctrl+p", "commands")]).build()),
		)
}

/// `19.3K (10%)`: the tokens in context and the share of the window.
fn context_summary(state: &Opencode) -> String {
	let tokens = f64::from(state.session.tokens);
	format!(
		"{:.1}K ({:.0}%)",
		tokens / 1000.0,
		tokens / f64::from(state.model.context) * 100.0
	)
}

/// The session title, context use, and the getting-started card.
#[component]
pub fn Sidebar(state: &Opencode) -> Element {
	let tokens = state.session.tokens;
	let used = f64::from(tokens) / f64::from(state.model.context) * 100.0;

	View()
		.id("context")
		.class(format!(
			"hidden {WITH_SIDEBAR}:flex w-[336px] shrink-0 bg-[#141414] pt-4 px-4 pb-4",
		))
		.child(Text(state.session.title.clone()).class("font-bold"))
		.child(
			View()
				.class("mt-4")
				.child(Text("Context").class("font-bold"))
				.child(Text(format!("{} tokens", thousands(tokens))).class("text-[#808080]"))
				.child(Text(format!("{used:.0}% used")).class("text-[#808080]")),
		)
		.child(View().class("grow"))
		.child(GettingStarted())
		.child(Text(state.directory.clone()).class("mt-4 text-[#808080]"))
}

/// The card that points a new user at more models.
#[component]
fn GettingStarted() -> Element {
	View()
		.class("bg-[#1e1e1e] p-4 gap-4")
		.child(
			View()
				.class("flex-row justify-between")
				.child(
					Text("").spans([TextSpan::new("⬖ "), TextSpan::new("Getting started").bold()]),
				)
				.child(Text("✕").class("text-[#808080]")),
		)
		.child(
			View()
				.class("pl-4 gap-4")
				.child(
					Text("OpenCode includes free models so you can start immediately.")
						.class("text-[#808080]"),
				)
				.child(
					Text(
						"Connect from 75+ providers to use other models, including Claude, GPT, \
											 Gemini etc",
					)
					.class("text-[#808080]"),
				)
				.child(
					View()
						.class("flex-row justify-between")
						.child(Text("Connect provider"))
						.child(Text("/connect").class("text-[#808080]")),
				),
		)
}

/// `19254` as `19,254`.
fn thousands(value: u32) -> String {
	let digits = value.to_string();
	let mut grouped = String::new();

	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index).is_multiple_of(3) {
			grouped.push(',');
		}

		grouped.push(digit);
	}

	grouped
}

/// Spaces as no-break spaces, so a gutter keeps its leading blanks.
fn no_break(text: &str) -> String {
	text.replace(' ', &crate::NBSP.to_string())
}

#[cfg(test)]
mod tests {
	use super::thousands;

	#[test]
	fn groups_thousands() {
		assert_eq!(thousands(7), "7");
		assert_eq!(thousands(19_254), "19,254");
		assert_eq!(thousands(1_200_000), "1,200,000");
	}
}
