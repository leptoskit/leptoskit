//! Spark, Expose, messages, Exact Live, sparkline, and Conduit.

use leptoskit::prelude::*;

use crate::frame::Card;
use crate::frame::Choice;
use crate::frame::Choices;
use crate::frame::Frame;
use crate::frame::Note;

const CARDS: [&str; 3] = ["Coast", "Archive", "Night market"];

/// A swipe deck. Throw advances the card.
#[component]
pub fn Spark() -> Element {
	let top = remember(|| 0_usize);
	let index = top.get() % CARDS.len();
	let title = CARDS[index];
	Frame::builder()
		.title("Spark")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Throw a card. It leaves, and the next one is already there.")
						.build(),
				)
				.with(
					Card()
						.child(Text(title).class("text-base font-semibold text-slate-900"))
						.child(
							Choice::builder()
								.label("Throw")
								.on_press(move || top.update(|value| *value += 1))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}

/// A small phone: lock screen, then home.
#[component]
pub fn Expose() -> Element {
	let unlocked = remember(|| false);
	let open = unlocked.get();
	Frame::builder()
		.title("Expose")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Lock screen, then home: Messages and Reader.")
						.build(),
				)
				.with(if open {
					Card()
						.child(Text("Messages").class("text-sm font-semibold text-slate-900"))
						.child(Text("Reader").class("text-sm text-slate-600"))
				} else {
					Card()
						.child(Text("9:41").class("text-2xl font-bold text-slate-900"))
						.child(
							Choice::builder()
								.label("Unlock")
								.on_press(move || unlocked.set(true))
								.build()
								.into_view(),
						)
				}),
		)
		.build()
}

/// A short chat thread and one scripted reply.
#[component]
pub fn Messages() -> Element {
	let sent = remember(|| false);
	let replied = sent.get();
	Frame::builder()
		.title("Messages")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("A chat. The reply is scripted, so it runs offline.")
						.build(),
				)
				.with(
					Card()
						.child(Text("Train crew").class("text-base font-semibold text-indigo-900"))
						.child(
							Text("Are you on the 5:40?").class(
								"self-start rounded-xl bg-indigo-50 p-3 text-sm text-slate-900",
							),
						)
						.children(replied.then(|| {
							Text("Yes — last car.")
								.class("self-end rounded-xl bg-indigo-700 p-3 text-sm text-white")
						}))
						.child(
							Choice::builder()
								.label("Reply")
								.on_press(move || sent.set(true))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}

const LIVE: [&str; 3] = ["Photo grid", "Crew chat", "Runbook"];

/// Photos, a crew chat, and a runbook, one at a time.
#[component]
pub fn ExactLive() -> Element {
	let tab = remember(|| 0_usize);
	let index = tab.get();
	Frame::builder()
		.title("Exact Live")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Reorder photos, talk to the crew, read the runbook.")
						.build(),
				)
				.with(Choices(&["Photos", "Crew", "Runbook"], tab))
				.with(
					Card()
						.child(Text(LIVE[index]).class("text-sm font-semibold text-slate-900"))
						.child(match index {
							0 => View().class("gap-2").children(
								[0, 1]
									.map(|row| {
										View().class("flex-row gap-2").children(
											["bg-indigo-200", "bg-orange-100", "bg-indigo-900"]
												.map(|sky| {
													View()
														.class(format!(
															"flex-1 h-20 overflow-hidden rounded-lg justify-end {sky}"
														))
														.child(View().class(if row == 0 {
															"size-7 ml-2 rounded-full bg-orange-400"
														} else {
															"size-5 self-end mr-3 rounded-full bg-orange-400"
														}))
														.child(View().class(if row == 0 {
															"h-6 bg-indigo-700"
														} else {
															"h-9 bg-indigo-500"
														}))
												})
												.into_iter()
												.collect::<Fragment>(),
										)
									})
									.into_iter()
									.collect::<Fragment>(),
							),
							1 => View()
								.class("gap-2")
								.child(Text("Ready at the pier?").class(
									"self-start rounded-xl bg-indigo-50 p-3 text-sm text-indigo-900",
								))
								.child(Text("Camera ready.").class(
									"self-end rounded-xl bg-indigo-700 p-3 text-sm text-white",
								)),
							_ => View()
								.class("gap-2")
								.child(Text("01   Meet at the pier"))
								.child(Text("02   Frame the sunset"))
								.child(Text("03   Review the shots")),
						}),
				),
		)
		.build()
}

/// A short market list. The benchmark draws the long one.
#[component]
pub fn Sparkline() -> Element {
	Frame::builder()
		.title("Sparkline")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("A market list. Each row is a name, a price, and a chart.")
						.build(),
				)
				.with(Coin("Ada", "0.42"))
				.with(Coin("Sol", "148"))
				.with(Coin("Dot", "4.10")),
		)
		.build()
}

#[component]
fn Coin(name: &'static str, price: &'static str) -> Element {
	Card().child(
		View()
			.class("flex-row items-center gap-3")
			.child(Text(name).class("flex-1 text-sm font-semibold text-slate-900"))
			.child(Text(price).class("text-sm text-slate-700"))
			.child(
				View()
					.class("flex-row items-end gap-px h-6")
					.child(View().class("w-1 h-2 bg-indigo-500"))
					.child(View().class("w-1 h-4 bg-indigo-500"))
					.child(View().class("w-1 h-3 bg-indigo-500"))
					.child(View().class("w-1 h-5 bg-indigo-500")),
			),
	)
}

/// A small magazine: a feed, then one article.
#[component]
pub fn Conduit() -> Element {
	let article = remember(|| false);
	let open = article.get();
	Frame::builder()
		.title("Conduit")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("The RealWorld feed, against sample posts.")
						.build(),
				)
				.with(if open {
					Card()
						.child(
							Text("How the board stays fast")
								.class("text-base font-semibold text-slate-900"),
						)
						.child(Text("Draw the rows you can see.").class("text-sm text-slate-600"))
				} else {
					Card()
						.child(Text("Global feed").class("text-sm font-semibold text-slate-900"))
						.child(
							Text("How the board stays fast")
								.class("font-serif text-2xl font-bold text-slate-900"),
						)
						.child(
							Text("Rendering · Lists")
								.class("text-xs font-semibold text-indigo-700"),
						)
						.child(
							Choice::builder()
								.label("Open article")
								.on_press(move || article.set(true))
								.build()
								.into_view(),
						)
				}),
		)
		.build()
}
