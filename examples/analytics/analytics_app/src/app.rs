//! The page: buttons that send events, and a summary that updates live.

use std::collections::BTreeMap;

use analytics_service::Capture;
use analytics_service::EventSummary;
use analytics_service::Summary;
use leptoskit::components::Button;
use leptoskit::reactive::Get;
use leptoskit::reactive::RwSignal;
use leptoskit::reactive::Set;
use leptoskit::reactive::provide_context;
use leptoskit::reactive::spawn_local;
use leptoskit::reactive::use_context;
use leptoskit_query::QueryClient;
use leptoskit_query::QueryHandle;
use leptoskit_rpc::FnError;
use leptoskit_rpc::client::call;
use leptoskit_rpc::use_live;
use leptoskit_web::HtmlNode;
use leptoskit_web::MetaContext;
use leptoskit_web::html;

/// How many days the summary covers.
pub const DAYS: u32 = 7;

/// Reactive state shared across Async SSR passes and live browser updates.
#[derive(Clone, Copy)]
pub struct DashboardState {
	/// The live summary fetched from the analytics service.
	pub summary: QueryHandle<EventSummary, FnError>,
	/// The last error returned when a button failed to record an event.
	pub problem: RwSignal<Option<String>>,
}

impl DashboardState {
	/// Returns the active [`DashboardState`] on the current owner, or installs
	/// the query cache and live summary subscription once.
	#[must_use]
	pub fn provide() -> Self {
		if let Some(existing) = use_context::<Self>() {
			return existing;
		}

		QueryClient::new().provide();
		let state = Self {
			// The service runs `summary`; this watches it over the service's
			// live connection, and the server renders its first value.
			summary: use_live(|| Summary { days: DAYS }),
			problem: RwSignal::new(None::<String>),
		};
		provide_context(state);
		state
	}
}

/// Renders the analytics dashboard for SSR, registering `<head>` metadata and
/// reusing the per-request [`DashboardState`] across Async SSR settlement.
#[must_use]
pub fn render() -> HtmlNode {
	if let Some(meta) = MetaContext::current() {
		meta.set_title("Analytics");
		meta.add_link(
			html::link()
				.attr("rel", "stylesheet")
				.attr("href", "/style.css"),
		);
	}

	let state = DashboardState::provide();
	dashboard_view(state)
}

/// Two buttons that send events, and what's been sent this week.
#[must_use]
pub fn dashboard_view(state: DashboardState) -> HtmlNode {
	let send = move |event: &'static str| {
		spawn_local(async move {
			let sent = call(Capture {
				event: event.to_owned(),
				distinct_id: visitor_id(),
				properties: BTreeMap::from([("page".to_owned(), "/".to_owned())]),
			})
			.await;
			state.problem.set(sent.err().map(|error| error.to_string()));
		});
	};

	let summary_section = if let Some(summary) = state.summary.data() {
		counts_view(&summary)
	} else if let Some(error) = state.summary.error() {
		html::section()
			.child(
				html::p()
					.class("problem")
					.attr("role", "alert")
					.text(error.to_string()),
			)
			.into()
	} else {
		html::section().child(html::p().text("Counting…")).into()
	};

	html::main()
		.child(html::p().class("kicker").text("Analytics service"))
		.child(html::h1().text("Events, counted somewhere else."))
		.child(html::p().text(
			"Try Buy or Share to send a test event. The app server rendered this page. \
			 A separate analytics service counts events in its own database and sends \
			 live updates.",
		))
		.child(
			html::div()
				.class("buttons")
				.child(HtmlNode::native(
					Button("Buy").on_press(move || send("clicked_buy")),
				))
				.child(HtmlNode::native(
					Button("Share").on_press(move || send("clicked_share")),
				)),
		)
		.child_opt(state.problem.get().map(|problem| {
			html::p()
				.class("problem")
				.attr("role", "alert")
				.text(problem)
		}))
		.child(summary_section)
		.into()
}

/// The summary's totals and its events, read reactively so live updates
/// show without reloading.
fn counts_view(summary: &EventSummary) -> HtmlNode {
	let rows = summary.events.iter().map(|event| {
		html::tr()
			.child(html::td().text(event.name.as_str()))
			.child(html::td().text(event.count.to_string()))
	});

	html::section()
		.child(html::h2().text(format!("Last {DAYS} days")))
		.child(
			html::div()
				.class("totals")
				.attr("aria-live", "polite")
				.attr("aria-atomic", "true")
				.child(
					html::p()
						.text("Events: ")
						.child(html::strong().text(summary.total.to_string())),
				)
				.child(
					html::p()
						.text("Visitors: ")
						.child(html::strong().text(summary.visitors.to_string())),
				),
		)
		.child(
			html::table()
				.child(
					html::thead().child(
						html::tr()
							.child(html::th().text("Event"))
							.child(html::th().text("Count")),
					),
				)
				.child(html::tbody().children(rows)),
		)
		.child_opt(summary.events.is_empty().then(|| {
			html::p()
				.class("empty")
				.text("No events yet. Try Buy or Share above.")
		}))
		.into()
}

/// This browser's visitor id: made once and kept in `localStorage`.
#[cfg(feature = "hydrate")]
fn visitor_id() -> String {
	const KEY: &str = "analytics_visitor";
	let storage = web_sys::window().and_then(|window| window.local_storage().ok().flatten());

	if let Some(id) = storage
		.as_ref()
		.and_then(|storage| storage.get_item(KEY).ok().flatten())
	{
		return id;
	}

	let id = format!(
		"visitor-{:016x}",
		(js_sys::Math::random() * 2f64.powi(53)) as u64
	);

	if let Some(storage) = storage {
		let _ = storage.set_item(KEY, &id);
	}

	id
}

/// Off the browser, buttons never run.
#[cfg(not(feature = "hydrate"))]
fn visitor_id() -> String {
	"server".to_owned()
}
