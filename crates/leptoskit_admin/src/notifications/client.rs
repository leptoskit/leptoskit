//! The admin's connection to the main site's notifications service.
//!
//! Every read here is one of the service's app-only operations, called the
//! way the main site's own server calls them: at the service's private URL,
//! signed with its token ([`AppCaller`]). The admin has already checked the
//! person asking holds an admin role and the capability the page needs
//! before anything here runs, so the service sees one caller, the app, and
//! the admin decides who that may act for.

use leptoskit_notifications::CountedSend;
use leptoskit_notifications::SendEntry;
use leptoskit_notifications::SendFilter;
use leptoskit_notifications::SendSummary;
use leptoskit_notifications::SendTarget;
use leptoskit_notifications::campaign::CampaignEntry;
use leptoskit_notifications::campaign::CampaignEvent;
use leptoskit_notifications::campaign::CampaignFilter;
use leptoskit_notifications::campaign::SavedCampaign;
use leptoskit_notifications::catalogue::AttributeKeySummary;
use leptoskit_notifications::catalogue::AttributeValueSummary;
use leptoskit_notifications::catalogue::AudienceEstimate;
use leptoskit_notifications::catalogue::CategorySummary;
use leptoskit_notifications::catalogue::Count;
use leptoskit_notifications::catalogue::Overview;
use leptoskit_notifications::catalogue::TopicSummary;
use leptoskit_rpc::FnError;
use leptoskit_rpc::Page;
use leptoskit_rpc::PageArgs;
use leptoskit_rpc::client::AppCaller;

use crate::NotificationsService;

/// Why a call to the service didn't answer, said for the person reading
/// the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failure(pub String);

/// What a read of one thing came to: the thing, or the service saying
/// there's no such thing, or a failure.
pub(crate) enum Found<T> {
	Here(T),
	Missing(String),
}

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
	/// What each admin has done, as the Learn track last read it.
	kept: super::learn::Kept,
	/// When each admin last tested a draft on their own devices.
	tests: super::throttle::Tests,
}

impl Connection {
	pub(crate) fn new(service: NotificationsService) -> Self {
		let caller = AppCaller::new(
			leptoskit_notifications::SERVICE,
			service.url.clone(),
			service.token.clone(),
		);
		Self {
			service,
			caller,
			kept: super::learn::Kept::default(),
			tests: super::throttle::Tests::default(),
		}
	}

	/// What each admin has done, as the Learn track last read it.
	pub(crate) fn kept(&self) -> &super::learn::Kept {
		&self.kept
	}

	/// When each admin last tested a draft.
	pub(crate) fn tests(&self) -> &super::throttle::Tests {
		&self.tests
	}

	/// Calls `op` as the app, and answers what the service said, unexplained:
	/// for a caller that tells a refusal from a failure itself.
	pub(crate) async fn call<O: leptoskit_rpc::Operation>(
		&self,
		op: O,
	) -> Result<O::Output, FnError> {
		self.caller.call(op).await
	}

	/// What went wrong with a call, said for the person reading the page.
	pub(crate) fn explain(&self, error: &FnError) -> Failure {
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

	/// Answers `result`, or `Missing` when the service said there's no
	/// such thing. A not-found reaches a caller as a server error whose
	/// words say so: the service's all read `no … exists`.
	fn found<T>(&self, result: Result<T, FnError>) -> Result<Found<T>, Failure> {
		match result {
			Ok(value) => Ok(Found::Here(value)),
			Err(FnError::Server(message))
				if message.starts_with("no ") && message.ends_with(" exists") =>
			{
				Ok(Found::Missing(message))
			}
			Err(error) => Err(self.explain(&error)),
		}
	}

	/// One page of the send history, newest first, that `filter` keeps.
	pub(crate) async fn sends(
		&self,
		page: PageArgs,
		filter: SendFilter,
	) -> Result<Page<SendEntry>, Failure> {
		self.caller
			.call(leptoskit_notifications::ListSends { page, filter })
			.await
			.map_err(|error| self.explain(&error))
	}

	/// How many sends `filter` keeps, up to the service's cap.
	pub(crate) async fn count_sends(&self, filter: SendFilter) -> Result<Count, Failure> {
		self.caller
			.call(leptoskit_notifications::CountSends { filter })
			.await
			.map_err(|error| self.explain(&error))
	}

	/// The counts of the sends `keys` name, in one call.
	pub(crate) async fn counts(&self, keys: Vec<String>) -> Result<Vec<CountedSend>, Failure> {
		if keys.is_empty() {
			return Ok(Vec::new());
		}

		self.caller
			.call(leptoskit_notifications::SendCounts {
				idempotency_keys: keys,
			})
			.await
			.map_err(|error| self.explain(&error))
	}

	/// One send's report: its progress, what became of its rows, its
	/// pushes, and its reads by the hour.
	pub(crate) async fn report(&self, key: String) -> Result<Found<SendSummary>, Failure> {
		let result = self
			.caller
			.call(leptoskit_notifications::SendReport {
				idempotency_key: key,
			})
			.await;
		self.found(result)
	}

	/// One page of the campaigns, newest first.
	pub(crate) async fn campaigns(
		&self,
		page: PageArgs,
		filter: CampaignFilter,
	) -> Result<Page<CampaignEntry>, Failure> {
		self.caller
			.call(leptoskit_notifications::campaign::Campaigns { page, filter })
			.await
			.map_err(|error| self.explain(&error))
	}

	/// One campaign, whole.
	pub(crate) async fn campaign(&self, id: uuid::Uuid) -> Result<Found<SavedCampaign>, Failure> {
		let result = self
			.caller
			.call(leptoskit_notifications::campaign::Campaign { id })
			.await;
		self.found(result)
	}

	/// What was done to a campaign, oldest first: the first page.
	pub(crate) async fn campaign_events(
		&self,
		id: uuid::Uuid,
		page: PageArgs,
	) -> Result<Page<CampaignEvent>, Failure> {
		self.caller
			.call(leptoskit_notifications::campaign::CampaignEvents { id, page })
			.await
			.map_err(|error| self.explain(&error))
	}

	/// About how many people `target` reaches now.
	pub(crate) async fn estimate(&self, target: SendTarget) -> Result<AudienceEstimate, Failure> {
		self.caller
			.call(leptoskit_notifications::catalogue::EstimateAudience {
				target,
				category: None,
			})
			.await
			.map_err(|error| self.explain(&error))
	}

	/// A page of the topics that have subscribers.
	pub(crate) async fn topics(&self, page: PageArgs) -> Result<Page<TopicSummary>, Failure> {
		self.caller
			.call(leptoskit_notifications::catalogue::Topics { page, prefix: None })
			.await
			.map_err(|error| self.explain(&error))
	}

	/// A page of the attribute keys people hold.
	pub(crate) async fn attribute_keys(
		&self,
		page: PageArgs,
	) -> Result<Page<AttributeKeySummary>, Failure> {
		self.caller
			.call(leptoskit_notifications::catalogue::AttributeKeys { page })
			.await
			.map_err(|error| self.explain(&error))
	}

	/// A page of the values people hold for `key`.
	pub(crate) async fn attribute_values(
		&self,
		key: String,
		page: PageArgs,
	) -> Result<Page<AttributeValueSummary>, Failure> {
		self.caller
			.call(leptoskit_notifications::catalogue::AttributeValues {
				key,
				page,
				prefix: None,
			})
			.await
			.map_err(|error| self.explain(&error))
	}

	/// A page of the categories the service has seen.
	pub(crate) async fn categories(
		&self,
		page: PageArgs,
	) -> Result<Page<CategorySummary>, Failure> {
		self.caller
			.call(leptoskit_notifications::catalogue::Categories { page })
			.await
			.map_err(|error| self.explain(&error))
	}
}
