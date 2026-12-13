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
use leptoskit_native::components::Radio;
use leptoskit_native::components::RadioGroup;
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

/// One cumulative access tier offered on [`Consent`] so people can approve an
/// AI client or third-party app at a safer level (or downgrade before
/// approving).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsentAccessLevel {
	/// OAuth scope string representing this tier (e.g. `"budget:propose"`).
	pub scope: String,
	/// Human-readable title shown next to the radio option (e.g. `"Suggest changes"`).
	pub title: String,
	/// Short plain-English explanation of what this tier allows.
	pub description: String,
	/// Every scope granted when this tier is chosen (including lower tiers).
	pub cumulative_scopes: Vec<String>,
	/// When `true`, this tier is preselected by default even if the client
	/// asked for a higher tier.
	pub default_cap: bool,
}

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
/// Call [`Consent::access_levels`] to present a downgradeable access-level
/// radio picker (preselected at `default_cap` when configured) instead of a
/// flat scope list.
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
	access_levels: Vec<ConsentAccessLevel>,
}

impl Consent {
	/// The screen for `request`, the `?request=` the page was opened with.
	#[must_use]
	pub fn new(request: Option<&str>) -> Self {
		Self {
			request: request.map(str::to_owned),
			access_levels: Vec::new(),
		}
	}

	/// Presents cumulative access tiers as a downgradeable radio picker on the
	/// consent card, preselecting `default_cap` when the client requests a
	/// higher tier.
	#[must_use]
	pub fn access_levels(mut self, levels: Vec<ConsentAccessLevel>) -> Self {
		self.access_levels = levels;
		self
	}

	fn render(&self) -> Element {
		let appearance = use_appearance();
		let state = screens::consent();
		state.open(self.request.as_deref(), &self.access_levels);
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
	/// Declared hierarchical access levels for scope narrowing, if any.
	levels: RwSignal<Vec<ConsentAccessLevel>>,
	/// Scope string of the user's currently chosen access tier, if narrowed.
	selected_level: RwSignal<Option<String>>,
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
			levels: RwSignal::new(Vec::new()),
			selected_level: RwSignal::new(None),
		}
	}

	/// Shows the request `request` names, starting over when it's another.
	fn open(&self, request: Option<&str>, levels: &[ConsentAccessLevel]) {
		if self.levels.get_untracked() != levels {
			self.levels.set(levels.to_vec());
			self.selected_level.set(None);
		}

		if self.request.get_untracked().as_deref() != request {
			self.decide.reset();
			self.leaving.set(None);
			self.selected_level.set(None);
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
		let level_picker = self.level_picker(request);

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
					.children(if let Some(picker) = level_picker {
						Some(picker)
					} else {
						permissions(&request.scopes)
					})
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

	/// Renders the downgradeable access-level picker when `levels` match one
	/// or more scopes requested by the OAuth client.
	fn level_picker(&self, request: &ConsentRequest) -> Option<Element> {
		let levels = self.levels.get();
		let eligible = eligible_levels(&levels, request);

		if eligible.is_empty() {
			return None;
		}

		let appearance = use_appearance();
		let current = self.active_level_scope(&eligible)?;
		let selected_signal = self.selected_level;
		let group = RadioGroup::new("consent-access-level").ok()?;

		let rows = eligible.into_iter().map(|level| {
			let checked = level.scope == current;
			let scope_value = level.scope.clone();
			let label = if level.default_cap {
				format!("{} (Recommended)", level.title)
			} else {
				level.title.clone()
			};

			View()
				.class(
					"flex-row items-start gap-3 rounded-lg border border-slate-200 p-3 dark:border-slate-700",
				)
				.child(
					Radio(group.clone(), checked)
						.aria_label(level.title.clone())
						.on_toggle(move |is_checked| {
							if is_checked {
								selected_signal.set(Some(scope_value.clone()));
							}
						}),
				)
				.child(
					View()
						.class("flex-1 gap-0.5")
						.child(Text(label).class("text-sm font-medium"))
						.children((!level.description.is_empty()).then(|| {
							Text(level.description.clone()).class(appearance.class(Part::Hint))
						})),
				)
		});

		Some(
			View()
				.class(appearance.class(Part::Permissions))
				.child(Text("Choose access level").class(appearance.class(Part::Label)))
				.children(rows),
		)
	}

	/// Returns the currently active tier scope, defaulting to `default_cap`
	/// (when present among eligible tiers) or the highest eligible tier.
	fn active_level_scope(&self, eligible: &[&ConsentAccessLevel]) -> Option<String> {
		if let Some(chosen) = self.selected_level.get()
			&& eligible.iter().any(|level| level.scope == chosen)
		{
			return Some(chosen);
		}
		eligible
			.iter()
			.find(|level| level.default_cap)
			.or_else(|| eligible.last())
			.map(|level| level.scope.clone())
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
		let snapshot = untrack(move || details.data());
		let host = snapshot
			.as_ref()
			.map(|details| details.redirect_host.clone())
			.unwrap_or_default();
		let leaving = self.leaving;

		let decision = if approve {
			match self.narrowed_scopes(snapshot.as_ref()) {
				Some(scopes) => ConsentDecision::approve_scopes(request, scopes),
				None => ConsentDecision::approve(request),
			}
		} else {
			ConsentDecision::deny(request)
		};

		self.decide.mutate_with(
			decision,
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

	fn narrowed_scopes(&self, request: Option<&ConsentRequest>) -> Option<Vec<String>> {
		let request = request?;
		let levels = self.levels.get_untracked();
		let eligible = eligible_levels(&levels, request);

		if eligible.is_empty() {
			return None;
		}

		let active_scope = self.active_level_scope(&eligible)?;
		let active = eligible.iter().find(|level| level.scope == active_scope)?;
		Some(compute_narrowed_scopes(request, &levels, active))
	}
}

/// Returns all configured tiers up to and including the highest tier matching
/// the OAuth client's requested scopes.
fn eligible_levels<'a>(
	levels: &'a [ConsentAccessLevel],
	request: &ConsentRequest,
) -> Vec<&'a ConsentAccessLevel> {
	let highest_idx = levels
		.iter()
		.enumerate()
		.filter(|(_, level)| request.scopes.iter().any(|scope| scope.name == level.scope))
		.map(|(idx, _)| idx)
		.max();
	let Some(highest_idx) = highest_idx else {
		return Vec::new();
	};
	levels[..=highest_idx].iter().collect()
}

/// Computes the exact subset of requested scopes to send in `ConsentDecision`:
/// retains every non-level scope (such as `openid` / `offline_access`) plus the
/// chosen tier's cumulative scopes that were part of the OAuth request.
fn compute_narrowed_scopes(
	request: &ConsentRequest,
	all_levels: &[ConsentAccessLevel],
	chosen: &ConsentAccessLevel,
) -> Vec<String> {
	let is_level_scope = |name: &str| all_levels.iter().any(|level| level.scope == name);
	let mut out: Vec<String> = request
		.scopes
		.iter()
		.filter(|scope| !is_level_scope(&scope.name))
		.map(|scope| scope.name.clone())
		.collect();

	for scope in &chosen.cumulative_scopes {
		if request.scopes.iter().any(|req| req.name == *scope) && !out.contains(scope) {
			out.push(scope.clone());
		}
	}

	if !out.contains(&chosen.scope) && request.scopes.iter().any(|req| req.name == chosen.scope) {
		out.push(chosen.scope.clone());
	}

	if out.is_empty() {
		out.push(chosen.scope.clone());
	}

	out
}
