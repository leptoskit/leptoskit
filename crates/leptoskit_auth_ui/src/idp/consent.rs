//! The consent screen: another app asks to sign someone in with their
//! account here, and to do some things for them. They allow it or cancel,
//! and go back to the app either way.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::PublicSession;
use leptoskit_auth::client::go_to;
use leptoskit_auth::client::use_auth;
use leptoskit_idp::ConsentDecision;
use leptoskit_idp::ConsentRedirect;
use leptoskit_idp::ConsentRequest;
use leptoskit_idp::client::consent;
use leptoskit_idp::client::decide_consent;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::SuccessArgs;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::untrack;

use super::permissions;
use crate::Element as Part;
use crate::SignIn;
use crate::parts::problem;
use crate::parts::unloaded;
use crate::screens;
use crate::sign_in::footer;
use crate::sign_in::header;
use crate::use_appearance;
use crate::use_messages;

/// The consent screen, for "Sign in with your app": another app asks to
/// use the signed-in person's account, and to do what its scopes say. It
/// names the app, the host it's served from when it names itself by a URL,
/// what it may do, and where the person goes back to, and warns when the
/// app sends them back to their own device, where any app could be
/// listening. Allowing or cancelling goes back to the app.
///
/// Mount it at the provider's `consent_page`, with the `?request=` that
/// `/oauth/authorize` sends the browser there with. Someone who isn't
/// signed in sees [`SignIn`] first.
///
/// ```ignore
/// use leptoskit::auth_ui::Consent;
///
/// fn consent(route: &ConsentRoute) -> Element {
/// 	Consent::new(route.request.as_deref()).into_view()
/// }
/// ```
#[derive(Clone, Debug, Default)]
pub struct Consent {
	request: Option<String>,
}

impl Consent {
	/// The screen for `request`, the `?request=` the page was opened with.
	#[must_use]
	pub fn new(request: Option<&str>) -> Self {
		Self {
			request: request.map(str::to_owned),
		}
	}

	fn render(&self) -> Element {
		let appearance = use_appearance();
		let state = screens::consent();
		state.open(self.request.as_deref());
		let root = View().class(appearance.class(Part::Root));

		match state.session.data() {
			Some(Some(_)) => root.child(state.card()).children(footer()),
			Some(None) => root.child(SignIn::new().into_view()),
			None => root.child(state.waiting(state.session.error())),
		}
	}
}

impl From<Consent> for Element {
	fn from(consent: Consent) -> Self {
		consent.render()
	}
}

impl IntoView for Consent {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// The consent screen's state, made once and kept.
#[derive(Clone, Copy)]
pub(crate) struct ConsentState {
	session: QueryHandle<Option<PublicSession>, ErrorResponse>,
	/// The request the page was opened with.
	request: RwSignal<Option<String>>,
	details: QueryHandle<ConsentRequest, ErrorResponse>,
	decide: MutationHandle<ConsentDecision, ConsentRedirect, ErrorResponse>,
	/// Where the answer sends the browser, and that address's host, once
	/// there is one.
	leaving: RwSignal<Option<(String, String)>>,
}

impl ConsentState {
	/// Creates the state in the current reactive owner, which needs a
	/// `QueryClient`.
	pub(crate) fn new() -> Self {
		let session = use_auth();
		let request = RwSignal::new(None::<String>);

		Self {
			session,
			request,
			details: use_query_with(
				consent(),
				move || request.get().unwrap_or_default(),
				QueryObserverOptions::default().with_enabled(move || {
					matches!(session.data(), Some(Some(_))) && request.get().is_some()
				}),
			),
			decide: use_mutation(decide_consent()),
			leaving: RwSignal::new(None),
		}
	}

	/// Shows the request `request` names, starting over when it's another.
	fn open(&self, request: Option<&str>) {
		if self.request.get_untracked().as_deref() != request {
			self.decide.reset();
			self.leaving.set(None);
			self.request.set(request.map(str::to_owned));
		}
	}

	/// The card for where the screen is.
	fn card(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();

		if self.request.get().is_none() {
			return Self::notice(
				Alert(messages.consent_missing()).class(appearance.class(Part::Alert)),
			);
		}

		if let Some((address, host)) = self.leaving.get() {
			return Self::leaving(&address, &host);
		}

		match (self.details.data(), self.details.error()) {
			(Some(request), _) => self.ask(&request),
			(None, Some(error)) if error.error == "not_found" => {
				Self::notice(Alert(messages.consent_expired()).class(appearance.class(Part::Alert)))
			}
			(None, error) => {
				let details = self.details;
				Self::notice(unloaded(error, move || drop(details.refetch())))
			}
		}
	}

	/// A card without the request: while it's read, or when it can't be.
	fn notice(body: Element) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let app = appearance.get_layout().name().map(str::to_owned);

		View()
			.class(appearance.class(Part::Card))
			.child(header(
				messages.consent_page_title(app.as_deref()),
				Text(messages.consent_page_subtitle()),
			))
			.child(body)
	}

	/// While the session is checked.
	fn waiting(&self, error: Option<ErrorResponse>) -> Element {
		let session = self.session;
		Self::notice(unloaded(error, move || drop(session.refetch())))
	}

	/// The app, what it asks for, where the person goes back to, and the two
	/// answers.
	fn ask(&self, request: &ConsentRequest) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let deciding = self.decide.is_pending();
		let subtitle = request.app.site.as_deref().map_or_else(
			|| messages.consent_returns_to(&request.redirect_host),
			|site| messages.app_from(site),
		);

		View()
			.class(appearance.class(Part::Card))
			.child(header(
				messages.consent_title(&request.app.name),
				Text(subtitle),
			))
			.child(
				View()
					.class(appearance.class(Part::Form))
					.children(request.returns_to_device.then(|| {
						Alert(messages.consent_on_device(&request.app.name))
							.class(appearance.class(Part::Alert))
					}))
					.children(permissions(&request.scopes))
					.children(request.app.site.is_some().then(|| {
						Text(messages.consent_returns_to(&request.redirect_host))
							.class(appearance.class(Part::Hint))
					}))
					.children(problem(self.decide.error()))
					.child(
						Button(if deciding {
							messages.allowing()
						} else {
							messages.allow()
						})
						.enabled(!deciding)
						.aria_busy(deciding)
						.on_press(move || this.answer(true))
						.class(appearance.class(Part::PrimaryButton)),
					)
					.child(
						Button(messages.cancel())
							.enabled(!deciding)
							.on_press(move || this.answer(false))
							.class(appearance.class(Part::SecondaryButton)),
					),
			)
	}

	/// On the way back to the app, with a link in case the browser didn't
	/// go by itself.
	fn leaving(address: &str, host: &str) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();

		View()
			.class(appearance.class(Part::Card))
			.child(header(
				messages.going_back(host),
				Status(messages.go_back_hint()),
			))
			.child(
				Pressable(messages.go_back(host))
					.href(address.to_owned())
					.class(appearance.class(Part::PrimaryButton))
					.child(Text(messages.go_back(host))),
			)
	}

	/// Answers, then goes back to the app, with a code or with the refusal.
	fn answer(&self, approve: bool) {
		let Some(request) = self.request.get_untracked() else {
			return;
		};
		let details = self.details;
		let host = untrack(move || details.data())
			.map(|details| details.redirect_host)
			.unwrap_or_default();
		let leaving = self.leaving;

		self.decide.mutate_with(
			ConsentDecision {
				request,
				approve,
				scopes: None,
			},
			MutateCallbacks::new().on_success(
				move |answered: SuccessArgs<ConsentRedirect, ConsentDecision, ()>| {
					let address = answered.data.redirect_to;
					// Where the browser can't be sent, the link is the way.
					let _ = go_to(&address);
					leaving.set(Some((address, host.clone())));
				},
			),
		);
	}
}
