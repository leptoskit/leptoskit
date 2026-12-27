//! The device screen: a CLI or a TV shows a short code, and the person
//! types it here, where they're signed in, to let that device use their
//! account.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::PublicSession;
use leptoskit_auth::client::use_auth;
use leptoskit_idp::DeviceDecision;
use leptoskit_idp::DeviceRequest;
use leptoskit_idp::client::decide_device;
use leptoskit_idp::client::device_request;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::ErrorArgs;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;

use super::permissions;
use crate::ConfirmItsYou;
use crate::Element as Part;
use crate::SignIn;
use crate::parts::field;
use crate::parts::on_enter;
use crate::parts::problem;
use crate::parts::unloaded;
use crate::screens;
use crate::sign_in::footer;
use crate::sign_in::header;
use crate::use_appearance;
use crate::use_messages;

/// The device screen, for "Sign in with your app": a CLI or a TV shows a
/// short code, and the person types it here to let it use their account.
/// It names the app on the device, the host it's served from when it names
/// itself by a URL, and what it may do, and asks them to check that the
/// device shows the same code.
///
/// Mount it at the provider's `device_page`, with the `?user_code=` of the
/// link a device shows, if there is one, so the code needn't be typed.
/// Someone who isn't signed in sees [`SignIn`] first.
///
/// ```ignore
/// use leptoskit::auth_ui::DeviceCode;
///
/// fn device(route: &DeviceRoute) -> Element {
/// 	DeviceCode::new(route.user_code.as_deref()).into_view()
/// }
/// ```
#[derive(Clone, Debug, Default)]
pub struct DeviceCode {
	user_code: Option<String>,
}

impl DeviceCode {
	/// The screen, looking up `user_code` when the page's link carried one.
	#[must_use]
	pub fn new(user_code: Option<&str>) -> Self {
		Self {
			user_code: user_code.map(normalize).filter(|code| !code.is_empty()),
		}
	}

	fn render(&self) -> Element {
		let appearance = use_appearance();
		let state = screens::device();
		state.open_link(self.user_code.as_deref());
		let root = View().class(appearance.class(Part::Root));

		match state.session.data() {
			Some(Some(_)) => root
				.child(state.card())
				.children(footer())
				.child(state.confirm.view()),
			Some(None) => root.child(SignIn::new().into_view()),
			None => {
				let session = state.session;
				root.child(DeviceState::titled(unloaded(
					state.session.error(),
					move || {
						drop(session.refetch());
					},
				)))
			}
		}
	}
}

impl From<DeviceCode> for Element {
	fn from(device: DeviceCode) -> Self {
		device.render()
	}
}

impl IntoView for DeviceCode {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// What's wrong with the typed code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
	Missing,
	Wrong,
}

/// The device screen's state, made once and kept.
#[derive(Clone, Copy)]
pub(crate) struct DeviceState {
	session: QueryHandle<Option<PublicSession>, ErrorResponse>,
	/// What's typed in the code field.
	typed: RwSignal<String>,
	/// The code from the page's link, so the same link isn't looked up
	/// again once the person typed another.
	linked: RwSignal<Option<String>>,
	/// The code being looked up.
	user_code: RwSignal<Option<String>>,
	problem: RwSignal<Option<Problem>>,
	request: QueryHandle<DeviceRequest, ErrorResponse>,
	decide: MutationHandle<DeviceDecision, (), ErrorResponse>,
	/// Asks for a recent sign-in when the device wants one.
	pub(crate) confirm: ConfirmItsYou,
}

impl DeviceState {
	/// Creates the state in the current reactive owner, which needs a
	/// `QueryClient`.
	pub(crate) fn new() -> Self {
		let session = use_auth();
		let user_code = RwSignal::new(None::<String>);

		Self {
			session,
			typed: RwSignal::new(String::new()),
			linked: RwSignal::new(None),
			user_code,
			problem: RwSignal::new(None),
			request: use_query_with(
				device_request(),
				move || user_code.get().unwrap_or_default(),
				QueryObserverOptions::default().with_enabled(move || {
					matches!(session.data(), Some(Some(_))) && user_code.get().is_some()
				}),
			),
			decide: use_mutation(decide_device()),
			confirm: ConfirmItsYou::new(),
		}
	}

	/// Looks up the code the page's link carried, once per link.
	fn open_link(&self, user_code: Option<&str>) {
		if self.linked.get_untracked().as_deref() != user_code {
			self.linked.set(user_code.map(str::to_owned));

			if let Some(code) = user_code {
				self.typed.set(code.to_owned());
				self.look_up(code.to_owned());
			}
		}
	}

	/// Looks up `code`, starting over.
	fn look_up(&self, code: String) {
		self.decide.reset();
		self.problem.set(None);
		self.user_code.set(Some(code));
	}

	/// Looks up what was typed.
	fn send(&self) {
		let code = normalize(&self.typed.get_untracked());

		if code.is_empty() {
			self.problem.set(Some(Problem::Missing));
		} else {
			self.look_up(code);
		}
	}

	/// The card for where the screen is.
	fn card(&self) -> Element {
		let messages = use_messages();

		let Some(_) = self.user_code.get() else {
			return self.enter_code(self.problem.get());
		};

		if self.decide.is_success() {
			let approved = self
				.decide
				.variables()
				.is_some_and(|decision| decision.approve);
			let appearance = use_appearance();
			return Self::titled(
				Status(if approved {
					messages.device_allowed()
				} else {
					messages.device_refused()
				})
				.class(appearance.class(Part::Notice)),
			);
		}

		match (self.request.data(), self.request.error()) {
			(Some(request), _) => self.ask(&request),

			(None, Some(error)) if error.error == "not_found" => {
				self.enter_code(Some(Problem::Wrong))
			}

			(None, Some(error)) => {
				let request = self.request;
				Self::titled(unloaded(Some(error), move || drop(request.refetch())))
			}
			(None, None) => {
				let appearance = use_appearance();
				Self::titled(
					Status(messages.device_looking_up()).class(appearance.class(Part::Loading)),
				)
			}
		}
	}

	/// A card under the screen's own title.
	fn titled(body: Element) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();

		View()
			.class(appearance.class(Part::Card))
			.child(header(
				messages.device_title(),
				Text(messages.device_subtitle()),
			))
			.child(body)
	}

	/// The code field, with what was wrong with the last one, if anything.
	fn enter_code(&self, wrong: Option<Problem>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let typed = self.typed;
		let label = messages.device_code_label();

		Self::titled(
			View()
				.class(appearance.class(Part::Form))
				.child(field(
					label.clone(),
					TextInput()
						.id("device-code")
						.aria_label(label)
						.aria_required(true)
						.placeholder("WDJB-MJHT")
						.autocomplete("one-time-code")
						.value(typed.get_untracked())
						.on_change(move |text| typed.set(text.to_owned()))
						.submit_label(SubmitLabel::Go)
						.on_key(on_enter(move || this.send()))
						.class(appearance.class(Part::Input)),
				))
				.children(wrong.map(|problem| {
					Alert(match problem {
						Problem::Missing => messages.device_code_missing(),
						Problem::Wrong => messages.device_code_wrong(),
					})
					.class(appearance.class(Part::Alert))
				}))
				.child(
					Button(messages.continue_button())
						.on_press(move || this.send())
						.class(appearance.class(Part::PrimaryButton)),
				),
		)
	}

	/// The app the code belongs to, what it asks for, and the two answers.
	fn ask(&self, request: &DeviceRequest) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let deciding = self.decide.is_pending();
		let subtitle = request.app.site.as_deref().map_or_else(
			|| messages.device_check(&request.user_code),
			|site| messages.app_from(site),
		);

		View()
			.class(appearance.class(Part::Card))
			.child(header(
				messages.device_ask_title(&request.app.name),
				Text(subtitle),
			))
			.child(
				View()
					.class(appearance.class(Part::Form))
					.children(request.app.site.is_some().then(|| {
						Status(messages.device_check(&request.user_code))
							.class(appearance.class(Part::Notice))
					}))
					.children(permissions(&request.scopes))
					.children(problem(
						self.decide
							.error()
							.filter(|error| !ConfirmItsYou::answers(error)),
					))
					.child(
						Button(if deciding {
							messages.allowing()
						} else {
							messages.allow()
						})
						.enabled(!deciding)
						.aria_busy(deciding)
						.on_press(self.answer(request, true))
						.class(appearance.class(Part::PrimaryButton)),
					)
					.child(
						Button(messages.cancel())
							.enabled(!deciding)
							.on_press(self.answer(request, false))
							.class(appearance.class(Part::SecondaryButton)),
					),
			)
	}

	/// Sends the answer. A device that asked for a recent sign-in waits
	/// for the person to confirm it's them, or sign in again, before it's
	/// allowed.
	fn answer(&self, request: &DeviceRequest, approve: bool) -> impl Fn() + Send + Sync + 'static {
		let this = *self;
		let messages = use_messages();
		let answer = Answer {
			decision: DeviceDecision {
				user_code: request.user_code.clone(),
				approve,
			},
			confirm: messages.device_confirm(&request.app.name),
			sign_in_again: messages.device_sign_in_again(&request.app.name),
		};

		move || this.send_answer(answer.clone())
	}

	fn send_answer(&self, answer: Answer) {
		let this = *self;
		let again = answer.clone();

		self.decide.mutate_with(
			answer.decision,
			MutateCallbacks::new().on_error(
				move |args: ErrorArgs<ErrorResponse, DeviceDecision, ()>| {
					let why = match args.error.error.as_str() {
						"step_up_required" => Some(again.confirm.clone()),
						"reauthenticate" => Some(again.sign_in_again.clone()),
						_ => None,
					};

					let retry = again.clone();
					this.confirm
						.refused(&args.error, why, move || this.send_answer(retry.clone()));
				},
			),
		);
	}
}

/// An answer to a device, and what to say if it waits for proof.
#[derive(Clone)]
struct Answer {
	decision: DeviceDecision,
	/// Why it waits for a step-up.
	confirm: String,
	/// Why it waits for a new sign-in.
	sign_in_again: String,
}

/// A typed code as the server reads it: letters, digits, and the dash, in
/// capitals, without spaces or anything pasted along with it.
fn normalize(code: &str) -> String {
	code.chars()
		.filter(|c| c.is_ascii_alphanumeric() || *c == '-')
		.map(|c| c.to_ascii_uppercase())
		.collect()
}

#[cfg(test)]
mod tests {
	use super::normalize;

	#[test]
	fn codes_are_tidied_before_they_are_looked_up() {
		assert_eq!(normalize(" wdjb-mjht?<x> "), "WDJB-MJHTX");
		assert_eq!(normalize("  "), "");
	}
}
