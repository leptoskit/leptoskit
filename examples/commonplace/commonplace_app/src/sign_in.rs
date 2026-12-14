//! Signing in with an emailed code. The same form signs up: a new address
//! gets an account.

use leptoskit::prelude::*;

use crate::store::Store;
use crate::ui;

/// The sign-in form, shown in place of every screen until someone signs in.
#[component]
pub fn Form(store: &Store) -> Element {
	let form = store.with(|state| state.sign_in.clone());
	let card = View()
		.class(
			"gap-4 rounded-xl border-t-4 border-amber-700 bg-white p-5 sm:p-7 \
			 dark:border-amber-500 dark:bg-stone-900",
		)
		.child(ui::Title::builder().text("Sign in to Commonplace").build())
		.children(
			form.error
				.as_ref()
				.map(|error| ui::Problem::builder().message(error).build().into_view()),
		);

	if form.sent {
		card.child(Text(format!(
			"We sent a code to {}. It works for 10 minutes.",
			form.email.trim()
		)))
		.child(
			ui::Field::builder()
				.label("Code")
				.value(&form.code)
				.placeholder("K7QM-R2XD")
				.on_change(|value| {
					Store::current()
						.sign_in()
						.update(|form| form.code = value.to_owned());
				})
				.build(),
		)
		.child(
			ui::Primary::builder()
				.label("Sign in")
				.enabled(!form.busy && !form.code.trim().is_empty())
				.on_press(|| {
					Store::current().verify_code();
				})
				.build(),
		)
		.child(
			ui::Secondary::builder()
				.label("Use another address")
				.on_press(|| {
					Store::current().sign_in().update(|form| {
						form.sent = false;
						form.code.clear();
					});
				})
				.build(),
		)
	} else {
		card.child(Text(
			"Enter your email address, and we'll send you a code. New here? The same code creates \
						 your account.",
		))
		.child(
			ui::Field::builder()
				.label("Email")
				.value(&form.email)
				.placeholder("you@example.com")
				.on_change(|value| {
					Store::current()
						.sign_in()
						.update(|form| form.email = value.to_owned());
				})
				.build(),
		)
		.child(
			ui::Primary::builder()
				.label("Email me a code")
				.enabled(!form.busy)
				.on_press(|| Store::current().send_code())
				.build(),
		)
	}
}
