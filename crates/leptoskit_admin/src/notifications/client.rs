//! The admin's connection to the main site's notifications service.
//!
//! Every read here is one of the service's app-only operations, called the
//! way the main site's own server calls them: at the service's private URL,
//! signed with its token ([`AppCaller`]). The admin has already checked the
//! person asking holds an admin role and the capability the page needs
//! before anything here runs, so the service sees one caller, the app, and
//! the admin decides who that may act for.

use leptoskit_notifications::SendEntry;
use leptoskit_notifications::SendFilter;
use leptoskit_notifications::SendSummary;
use leptoskit_notifications::catalogue::Overview;
use leptoskit_rpc::FnError;
use leptoskit_rpc::Page;
use leptoskit_rpc::PageArgs;
use leptoskit_rpc::client::AppCaller;

use crate::NotificationsService;

/// Why a call to the service didn't answer, said for the person reading
/// the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failure(pub String);

impl std::fmt::Display for Failure {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&self.0)
	}
}

/// The connection: the service's address and the signed caller.
#[derive(Clone)]
pub(crate) struct Connection {
	service: NotificationsService,
	caller: AppCaller,
}

impl Connection {
	pub(crate) fn new(service: NotificationsService) -> Self {
		let caller = AppCaller::new(
			leptoskit_notifications::SERVICE,
			service.url.clone(),
			service.token.clone(),
		);
		Self { service, caller }
	}

	fn explain(&self, error: &FnError) -> Failure {
		let message = error.message().to_owned();
		Failure(match error {
			FnError::Network(_) => {
				format!(
					"The notifications service at {} didn't answer: {message}. Check that it's \
					 running and that the admin can reach its private URL.",
					self.service.url
				)
			}
			_ if message.contains("only the app") => {
				format!(
					"The notifications service refused the admin's token: {message}. Give the \
					 admin the same LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN the main site's server \
					 has."
				)
			}
			_ => format!("The notifications service answered with an error: {message}"),
		})
	}

	/// The size of what the service knows: people, people with push on
	/// each platform, and topics.
	pub(crate) async fn overview(&self) -> Result<Overview, Failure> {
		self.caller
			.call(leptoskit_notifications::catalogue::NotificationsOverview {})
			.await
			.map_err(|error| self.explain(&error))
	}

	/// One page of the send history, newest first.
	pub(crate) async fn sends(&self, page: PageArgs) -> Result<Page<SendEntry>, Failure> {
		self.caller
			.call(leptoskit_notifications::ListSends {
				page,
				filter: SendFilter::all(),
			})
			.await
			.map_err(|error| self.explain(&error))
	}

	/// One send's report: its progress and what became of its rows.
	pub(crate) async fn report(&self, key: String) -> Result<SendSummary, Failure> {
		self.caller
			.call(leptoskit_notifications::SendReport {
				idempotency_key: key,
			})
			.await
			.map_err(|error| self.explain(&error))
	}
}
