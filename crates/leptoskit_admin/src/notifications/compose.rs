//! The composer's side on the admin's server: the new and edit pages, and
//! the typed operations the composer's page calls from the browser (save,
//! preview, duplicate, archive).
//!
//! Each checks the session, an admin role and the capability it needs on
//! this server, then calls the notifications service as the app. Who acted
//! is always the signed-in admin, filled in here and never taken from the
//! browser. Same-site checks come from the session layer, which refuses an
//! unsafe request from another site before any of this runs.

use std::sync::Arc;

use axum::Extension;
use axum::Router;
use axum::body::Bytes;
use axum::extract::Path;
use axum::http::HeaderMap;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Redirect;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use chrono::DateTime;
use chrono::Utc;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use leptoskit_admin_pages::model::Page;
use leptoskit_admin_pages::model::notifications::Badge;
use leptoskit_admin_pages::model::notifications::Checked;
use leptoskit_admin_pages::model::notifications::Choice;
use leptoskit_admin_pages::model::notifications::ChoicesOf;
use leptoskit_admin_pages::model::notifications::Composer;
use leptoskit_admin_pages::model::notifications::Delivery;
use leptoskit_admin_pages::model::notifications::DeliveryFields;
use leptoskit_admin_pages::model::notifications::Devices;
use leptoskit_admin_pages::model::notifications::Draft;
use leptoskit_admin_pages::model::notifications::Held;
use leptoskit_admin_pages::model::notifications::Launched;
use leptoskit_admin_pages::model::notifications::Limits;
use leptoskit_admin_pages::model::notifications::MessageFields;
use leptoskit_admin_pages::model::notifications::Meter;
use leptoskit_admin_pages::model::notifications::Offered;
use leptoskit_admin_pages::model::notifications::Priority;
use leptoskit_admin_pages::model::notifications::Proofs;
use leptoskit_admin_pages::model::notifications::Provider;
use leptoskit_admin_pages::model::notifications::Reach;
use leptoskit_admin_pages::model::notifications::Saved;
use leptoskit_admin_pages::model::notifications::Sending;
use leptoskit_admin_pages::model::notifications::Sound;
use leptoskit_admin_pages::model::notifications::Source;
use leptoskit_admin_pages::model::notifications::State;
use leptoskit_admin_pages::model::notifications::Tab;
use leptoskit_admin_pages::model::notifications::TestOutcome;
use leptoskit_admin_pages::ops::Compose;
use leptoskit_admin_pages::ops::ComposePort;
use leptoskit_auth::SignedIn;
use leptoskit_notifications::SendSpec;
use leptoskit_notifications::SendTarget;
use leptoskit_notifications::campaign::CampaignDraft;
use leptoskit_notifications::campaign::CampaignState;
use leptoskit_notifications::campaign::SavedCampaign;
use leptoskit_notifications::options::AndroidOptions;
use leptoskit_notifications::options::BadgeSetting;
use leptoskit_notifications::options::MessageKind;
use leptoskit_notifications::options::NotificationSound;
use leptoskit_notifications::options::SendPriority;
use leptoskit_notifications::preview::PreviewTrim;
use leptoskit_notifications::preview::PushPreview;
use leptoskit_notifications::push::DeliveryReason;
use leptoskit_notifications::push::PushPlatform;
use leptoskit_rpc as rpc;
use leptoskit_rpc::FnError;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::Connection;
use super::addressing;
use super::addressing::Broadcasting;
use super::list;
use crate::Admin;
use crate::BASE;
use crate::NotificationCapability;
use crate::NotificationRoles;
use crate::access;
use crate::server;

/// What a new draft is called until someone names it.
pub(crate) const UNTITLED: &str = "Untitled notification";

pub(crate) fn router() -> Router {
	let at = |path: &str| format!("{BASE}{path}");

	Router::new()
		.route(&at("/notifications/new"), post(new))
		.route(&at("/notifications/campaigns/{id}/edit"), get(edit))
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposeNew>(),
			post(run::<leptoskit_admin_pages::ops::ComposeNew>),
		)
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposeSave>(),
			post(run::<leptoskit_admin_pages::ops::ComposeSave>),
		)
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposePreview>(),
			post(run::<leptoskit_admin_pages::ops::ComposePreview>),
		)
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposeEstimate>(),
			post(run::<leptoskit_admin_pages::ops::ComposeEstimate>),
		)
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposeChoices>(),
			post(run::<leptoskit_admin_pages::ops::ComposeChoices>),
		)
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposeDuplicate>(),
			post(run::<leptoskit_admin_pages::ops::ComposeDuplicate>),
		)
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposeArchive>(),
			post(run::<leptoskit_admin_pages::ops::ComposeArchive>),
		)
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposeDevices>(),
			post(run::<leptoskit_admin_pages::ops::ComposeDevices>),
		)
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposeTest>(),
			post(run::<leptoskit_admin_pages::ops::ComposeTest>),
		)
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposeCheck>(),
			post(run::<leptoskit_admin_pages::ops::ComposeCheck>),
		)
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposeLaunch>(),
			post(run::<leptoskit_admin_pages::ops::ComposeLaunch>),
		)
		.route(
			&operation::<leptoskit_admin_pages::ops::ComposeCancel>(),
			post(run::<leptoskit_admin_pages::ops::ComposeCancel>),
		)
}

/// Where the browser sends operation `O`: `{BASE}/rpc/<name>`, the path
/// the pages' client is configured with.
fn operation<O: rpc::Operation>() -> String {
	format!("{BASE}/rpc/{}", O::NAME)
}

/// A composer's address.
pub(crate) fn edit_href(id: uuid::Uuid) -> String {
	format!("{BASE}/notifications/campaigns/{id}/edit")
}

/// The service's limits, as the counters count against them.
fn limits() -> Limits {
	use leptoskit_notifications::options;

	Limits {
		name: leptoskit_notifications::campaign::MAX_CAMPAIGN_NAME_LEN,
		category: leptoskit_notifications::MAX_CATEGORY_LEN,
		title: leptoskit_notifications::MAX_TITLE_LEN,
		body: leptoskit_notifications::MAX_BODY_LEN,
		data: leptoskit_notifications::MAX_DATA_LEN,
		url: options::MAX_OPTION_URL_LEN,
		sound: options::MAX_SOUND_LEN,
		collapse_key: options::MAX_COLLAPSE_KEY_LEN,
		channel: options::MAX_CHANNEL_ID_LEN,
		push_ttl: options::MAX_PUSH_TTL_SECS,
	}
}

/// What the composer's fields hold for `draft`.
pub(crate) fn fields_of(draft: &CampaignDraft) -> MessageFields {
	let options = &draft.spec.options;
	let (sound, sound_name) = match &options.sound {
		None => (Sound::Platform, String::new()),
		Some(NotificationSound::Default) => (Sound::Default, String::new()),
		Some(NotificationSound::Silent) => (Sound::Silent, String::new()),
		Some(NotificationSound::Named(name)) => (Sound::Named, name.clone()),
	};
	let (badge, badge_number) = match options.badge {
		None => (Badge::Leave, String::new()),
		Some(BadgeSetting::Set(number)) => (Badge::Number, number.to_string()),
		Some(BadgeSetting::Unread) => (Badge::Unread, String::new()),
	};

	MessageFields {
		name: draft.name.clone(),
		category: draft.spec.category.clone(),
		title: draft.spec.title.clone(),
		body: draft.spec.body.clone(),
		image: options.image.clone().unwrap_or_default(),
		link: options.link.clone().unwrap_or_default(),
		sound,
		sound_name,
		badge,
		badge_number,
		priority: match options.priority {
			None => Priority::Platform,
			Some(SendPriority::High) => Priority::High,
			Some(SendPriority::Normal) => Priority::Normal,
		},
		silent: options.kind == MessageKind::Data,
		data: draft.spec.data.clone().unwrap_or_default(),
		collapse_key: options.collapse_key.clone().unwrap_or_default(),
		push_ttl: options
			.push_ttl
			.map(|seconds| seconds.to_string())
			.unwrap_or_default(),
		channel: options
			.android
			.as_ref()
			.and_then(|android| android.channel_id.clone())
			.unwrap_or_default(),
	}
}

/// `text` trimmed, or `None` when nothing is left.
fn filled(text: &str) -> Option<String> {
	let text = text.trim();
	(!text.is_empty()).then(|| text.to_owned())
}

/// `draft` with the composer's `fields` written over it. Everything the
/// composer doesn't write (the audience, the schedule, the note, the
/// variants, the Apple and web options) is kept as it is. A number that
/// isn't one is left unset; the page says so beside it.
pub(crate) fn written(mut draft: CampaignDraft, fields: &MessageFields) -> CampaignDraft {
	draft.name.clone_from(&fields.name);
	draft.spec.category.clone_from(&fields.category);
	draft.spec.title.clone_from(&fields.title);
	draft.spec.body.clone_from(&fields.body);
	draft.spec.data = filled(&fields.data);

	let options = &mut draft.spec.options;
	options.kind = if fields.silent {
		MessageKind::Data
	} else {
		MessageKind::Notification
	};
	options.image = filled(&fields.image);
	options.link = filled(&fields.link);
	options.sound = match fields.sound {
		Sound::Platform => None,
		Sound::Default => Some(NotificationSound::Default),
		Sound::Silent => Some(NotificationSound::Silent),
		Sound::Named => {
			Some(NotificationSound::Named(
				fields.sound_name.trim().to_owned(),
			))
		}
	};
	options.badge = match fields.badge {
		Badge::Leave => None,
		Badge::Number => {
			fields
				.badge_number
				.trim()
				.parse()
				.ok()
				.map(BadgeSetting::Set)
		}
		Badge::Unread => Some(BadgeSetting::Unread),
	};
	options.priority = match fields.priority {
		Priority::Platform => None,
		Priority::High => Some(SendPriority::High),
		Priority::Normal => Some(SendPriority::Normal),
	};
	options.collapse_key = filled(&fields.collapse_key);
	options.push_ttl = fields.push_ttl.trim().parse().ok();

	let mut android = options.android.take().unwrap_or_default();
	android.channel_id = filled(&fields.channel);
	options.android = (android != AndroidOptions::default()).then_some(android);

	draft
}

/// What a trim step dropped, in words.
fn trim_words(trim: PreviewTrim) -> &'static str {
	match trim {
		PreviewTrim::PlatformAndImage => "the per-platform options and the image",
		PreviewTrim::SoundBadgeLink => "the sound, badge and link",
		PreviewTrim::Data => "data",
	}
}

/// The proofs' meters from the service's previews.
pub(crate) fn proofs_of(previews: Vec<PushPreview>) -> Proofs {
	Proofs {
		meters: previews
			.into_iter()
			.map(|preview| {
				Meter {
					provider: match preview.platform {
						PushPlatform::Apns => Provider::Apns,
						PushPlatform::Fcm => Provider::Fcm,
						PushPlatform::WebPush => Provider::WebPush,
					},
					bytes: preview.bytes,
					limit: preview.limit,
					trimmed: preview
						.trimmed
						.into_iter()
						.map(|trim| trim_words(trim).to_owned())
						.collect(),
					fits: preview.fits,
					skipped: preview.skipped.map(|reason| {
						match reason {
							DeliveryReason::PlatformUnsupported => {
								"browsers aren't sent a silent message".to_owned()
							}
							other => {
								serde_json::to_value(other)
									.ok()
									.and_then(|code| code.as_str().map(str::to_owned))
									.unwrap_or_default()
							}
						}
					}),
				}
			})
			.collect(),
		unmeasured: None,
	}
}

/// What the service measures `spec` as, or why it can't yet.
async fn measure(connection: &Connection, spec: SendSpec) -> rpc::Result<Proofs> {
	let answer = connection
		.call(leptoskit_notifications::preview::PreviewPush {
			spec,
			sample: leptoskit_notifications::preview::PreviewSample::default(),
		})
		.await;

	match answer {
		Ok(previews) => Ok(proofs_of(previews)),
		// A draft that isn't a whole message yet, such as one with no
		// title: the page says why it isn't measured.
		Err(FnError::Invalid(why) | FnError::Server(why)) if !why.contains("only the app") => {
			Ok(Proofs {
				meters: Vec::new(),
				unmeasured: Some(why),
			})
		}
		Err(error) => Err(rpc::Error::server(connection.explain(&error).0)),
	}
}

/// The app's own host, from the main site's address.
fn app_host(admin: &Admin) -> Option<String> {
	let issuer = admin.inner().main_site.issuer();
	let rest = issuer.split_once("://").map_or(issuer, |(_, rest)| rest);
	let host = rest.split(['/', ':']).next().unwrap_or_default();

	(!host.is_empty()).then(|| host.to_owned())
}

/// A campaign's id from its address.
fn campaign_id(id: &str) -> rpc::Result<uuid::Uuid> {
	id.parse()
		.map_err(|_| rpc::Error::not_found(format!("`{id}` isn't a campaign's id.")))
}

/// The admin's side of the composer, for one signed-in admin who may
/// write: the service, and the name every change is made under.
#[derive(Clone)]
pub(crate) struct Composing {
	pub(super) connection: Connection,
	/// The signed-in admin's account, which their tests are counted by.
	pub(super) account: String,
	/// The signed-in admin, as the service records who acted.
	pub(super) who: String,
	/// What sending to a large audience will need of them.
	pub(super) broadcasting: Broadcasting,
	/// Who the notifications service knows them as, for a test on their
	/// own devices.
	pub(super) person: Option<uuid::Uuid>,
	/// Whether they signed in at the main site recently enough for a
	/// broadcast.
	pub(super) fresh: bool,
	/// Who may do what, and how large an audience is a broadcast.
	pub(super) roles: NotificationRoles,
	/// The time zone the admin chose, which a schedule is said in.
	pub(super) zone: String,
}

impl Composing {
	/// What the service said, as an error the browser can read.
	pub(super) fn failed(&self, error: &FnError) -> rpc::Error {
		rpc::Error::server(self.connection.explain(error).0)
	}

	/// Campaign `id` as the service holds it.
	pub(super) async fn read(&self, id: uuid::Uuid) -> rpc::Result<SavedCampaign> {
		self.connection
			.call(leptoskit_notifications::campaign::Campaign { id })
			.await
			.map_err(|error| {
				match error {
					FnError::Server(message) if message.ends_with(" exists") => {
						rpc::Error::not_found("This draft no longer exists.")
					}
					error => self.failed(&error),
				}
			})
	}

	/// A new draft, named [`UNTITLED`], made by this admin, addressed to
	/// `audience` when one is given. One the service's checks refuse is
	/// refused here, before anything is made.
	pub(crate) async fn start(&self, audience: Option<SendTarget>) -> rpc::Result<uuid::Uuid> {
		if let Some(target) = &audience
			&& let Err(problem) = leptoskit_notifications::check_target(target)
		{
			return Err(rpc::Error::invalid(format!(
				"The audience isn't one: {problem}"
			)));
		}

		let saved = self
			.connection
			.call(leptoskit_notifications::campaign::CreateCampaign {
				draft: CampaignDraft {
					name: UNTITLED.to_owned(),
					target: audience,
					..CampaignDraft::default()
				},
				by: self.who.clone(),
			})
			.await
			.map_err(|error| self.failed(&error))?;

		Ok(saved.id)
	}

	/// Saves `fields` over campaign `id`, made from `revision`.
	async fn save_fields(
		&self,
		id: uuid::Uuid,
		revision: u32,
		fields: &MessageFields,
		audience: Option<SendTarget>,
		delivery: Option<DeliveryFields>,
	) -> rpc::Result<Saved> {
		// The page sends an audience only once it is whole; one that isn't
		// is refused here, so the draft keeps the last that was.
		if let Some(target) = &audience
			&& let Err(problem) = leptoskit_notifications::check_target(target)
		{
			return Ok(Saved::Refused(format!("The audience isn't one: {problem}")));
		}

		let now = self.read(id).await?;

		if let Some(conflict) = conflict(&now, revision, Utc::now()) {
			return Ok(conflict);
		}

		let mut draft = written(now.draft, fields);

		if audience.is_some() {
			draft.target = audience;
		}

		// When it goes, once the page changed it, as the service's
		// schedule; one that has passed, or isn't one, is refused.
		if let Some(delivery) = &delivery
			&& let Err(problem) = super::delivery::schedule(delivery, &mut draft.spec, Utc::now())
		{
			return Ok(Saved::Refused(format!(
				"The delivery isn't one: {problem}."
			)));
		}

		// What the Workings are drawn from, once it is saved.
		let held = Held {
			spec: draft.spec.clone(),
			target: draft.target.clone(),
		};
		let answer = self
			.connection
			.call(leptoskit_notifications::campaign::UpdateCampaign {
				id,
				revision,
				draft,
				by: self.who.clone(),
			})
			.await;

		match answer {
			Ok(saved) => {
				Ok(Saved::Saved {
					revision: saved.revision,
					held: Some(Box::new(held)),
				})
			}
			Err(FnError::Network(message)) => Err(self.failed(&FnError::Network(message))),
			Err(error) => {
				// Someone saved between the read and the write: the service
				// refused it, and the campaign says who.
				let now = self.read(id).await?;

				Ok(conflict(&now, revision, Utc::now())
					.unwrap_or_else(|| Saved::Refused(error.message().to_owned())))
			}
		}
	}

	/// Measures campaign `id` with `fields` written over it.
	async fn preview_fields(&self, id: uuid::Uuid, fields: &MessageFields) -> rpc::Result<Proofs> {
		let now = self.read(id).await?;

		measure(&self.connection, written(now.draft, fields).spec).await
	}

	/// A copy of `source` as a new draft.
	async fn copy(&self, source: Source) -> rpc::Result<uuid::Uuid> {
		let answer = match source {
			Source::Campaign { id, .. } => {
				self.connection
					.call(leptoskit_notifications::campaign::DuplicateCampaign {
						id: campaign_id(&id)?,
						by: self.who.clone(),
					})
					.await
			}
			Source::Send { key } => {
				self.connection
					.call(leptoskit_notifications::campaign::DuplicateSend {
						idempotency_key: key,
						by: self.who.clone(),
					})
					.await
			}
		};

		answer
			.map(|saved| saved.id)
			.map_err(|error| rpc::Error::invalid(error.message().to_owned()))
	}

	/// Archives draft `id`, read at `revision`.
	async fn put_away(&self, id: uuid::Uuid, revision: u32) -> rpc::Result<()> {
		let now = self.read(id).await?;

		if now.state != CampaignState::Draft {
			return Err(rpc::Error::conflict(
				"Only a draft is archived here, and this campaign isn't one any more.",
			));
		}

		if let Some(Saved::Conflict { by, when, .. }) = conflict(&now, revision, Utc::now()) {
			return Err(rpc::Error::conflict(format!(
				"{by} saved this draft {when}, after the list was read. Nothing was archived: \
				 reload the list and look again."
			)));
		}

		self.connection
			.call(leptoskit_notifications::campaign::ArchiveCampaign {
				id,
				revision,
				by: self.who.clone(),
			})
			.await
			.map(|_| ())
			.map_err(|error| rpc::Error::conflict(error.message().to_owned()))
	}
}

/// Whether `campaign` moved on from `revision`, and who moved it.
pub(crate) fn conflict(
	campaign: &SavedCampaign,
	revision: u32,
	now: DateTime<Utc>,
) -> Option<Saved> {
	let ago = |at: DateTime<Utc>| super::ago(at, now);

	match campaign.state {
		CampaignState::Draft if campaign.revision == revision => None,
		CampaignState::Draft => {
			Some(Saved::Conflict {
				by: campaign.updated_by.clone(),
				when: ago(campaign.updated_at),
				did: None,
			})
		}
		CampaignState::Launched => {
			Some(Saved::Conflict {
				by: campaign
					.launched_by
					.clone()
					.unwrap_or_else(|| campaign.updated_by.clone()),
				when: ago(campaign.launched_at.unwrap_or(campaign.updated_at)),
				did: Some("launched".to_owned()),
			})
		}
		CampaignState::Cancelled => {
			Some(Saved::Conflict {
				by: campaign
					.cancelled_by
					.clone()
					.unwrap_or_else(|| campaign.updated_by.clone()),
				when: ago(campaign.cancelled_at.unwrap_or(campaign.updated_at)),
				did: Some("cancelled".to_owned()),
			})
		}
		CampaignState::Archived => {
			Some(Saved::Conflict {
				by: campaign.updated_by.clone(),
				when: ago(campaign.updated_at),
				did: Some("archived".to_owned()),
			})
		}
	}
}

impl Compose for Composing {
	fn create(&self, audience: Option<SendTarget>) -> BoxFuture<'static, rpc::Result<String>> {
		let this = self.clone();
		async move { Ok(edit_href(this.start(audience).await?)) }.boxed()
	}

	fn save(
		&self,
		id: String,
		revision: u32,
		message: MessageFields,
		audience: Option<SendTarget>,
		delivery: Option<DeliveryFields>,
	) -> BoxFuture<'static, rpc::Result<Saved>> {
		let this = self.clone();
		async move {
			this.save_fields(campaign_id(&id)?, revision, &message, audience, delivery)
				.await
		}
		.boxed()
	}

	fn preview(
		&self,
		id: String,
		message: MessageFields,
	) -> BoxFuture<'static, rpc::Result<Proofs>> {
		let this = self.clone();
		async move { this.preview_fields(campaign_id(&id)?, &message).await }.boxed()
	}

	fn estimate(
		&self,
		target: SendTarget,
		category: String,
	) -> BoxFuture<'static, rpc::Result<Reach>> {
		let this = self.clone();
		async move {
			addressing::estimate(&this.connection, target, &category, &this.broadcasting).await
		}
		.boxed()
	}

	fn choices(
		&self,
		of: ChoicesOf,
		prefix: String,
	) -> BoxFuture<'static, rpc::Result<Vec<Choice>>> {
		let this = self.clone();
		async move { addressing::choices(&this.connection, of, prefix).await }.boxed()
	}

	fn duplicate(&self, source: Source) -> BoxFuture<'static, rpc::Result<String>> {
		let this = self.clone();
		async move { Ok(edit_href(this.copy(source).await?)) }.boxed()
	}

	fn devices(&self) -> BoxFuture<'static, rpc::Result<Devices>> {
		let this = self.clone();
		async move { this.own_devices().await }.boxed()
	}

	fn test(
		&self,
		id: String,
		device: Option<String>,
	) -> BoxFuture<'static, rpc::Result<Vec<TestOutcome>>> {
		let this = self.clone();
		async move { this.test_on_own(campaign_id(&id)?, device).await }.boxed()
	}

	fn check(&self, id: String) -> BoxFuture<'static, rpc::Result<Checked>> {
		let this = self.clone();
		async move { this.count_whole(campaign_id(&id)?).await }.boxed()
	}

	fn launch(
		&self,
		id: String,
		revision: u32,
		counted: u32,
		confirmation: String,
	) -> BoxFuture<'static, rpc::Result<Launched>> {
		let this = self.clone();
		async move {
			this.send_it(campaign_id(&id)?, revision, counted, &confirmation)
				.await
		}
		.boxed()
	}

	fn cancel(&self, id: String) -> BoxFuture<'static, rpc::Result<String>> {
		let this = self.clone();
		async move { this.stop(campaign_id(&id)?).await }.boxed()
	}

	fn archive(&self, id: String, revision: u32) -> BoxFuture<'static, rpc::Result<String>> {
		let this = self.clone();
		async move {
			this.put_away(campaign_id(&id)?, revision).await?;
			Ok(list::tab_href(Tab::Drafts))
		}
		.boxed()
	}
}

/// The answer to a refused call, as every rpc client reads it: the status,
/// and `Kind|message`.
fn refused(error: &rpc::Error) -> Response {
	let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
	let mut response = (status, error.to_wire()).into_response();
	response
		.headers_mut()
		.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
	server::no_store(response)
}

/// What each of the composer's operations needs of the signed-in admin.
trait Needs {
	const CAPABILITY: NotificationCapability;
}

macro_rules! needs {
	($capability:ident: $($op:ident),+ $(,)?) => {
		$(
			impl Needs for leptoskit_admin_pages::ops::$op {
				const CAPABILITY: NotificationCapability = NotificationCapability::$capability;
			}
		)+
	};
}

needs!(Compose: ComposeNew, ComposeSave, ComposePreview, ComposeEstimate, ComposeChoices,
	ComposeDuplicate, ComposeArchive, ComposeDevices, ComposeTest, ComposeCheck);
needs!(Send: ComposeLaunch, ComposeCancel);

/// The code a launch refuses with when a broadcast needs a fresh sign-in;
/// [`run`] answers it as the page reads it.
pub(super) const FRESH_SIGN_IN: &str = "fresh_sign_in";

/// Who is calling, once they are a signed-in admin who may do `capability`
/// with notifications and the admin is connected to the service;
/// otherwise why not, before the service is asked anything.
async fn writer(
	admin: &Admin,
	me: Option<SignedIn>,
	capability: NotificationCapability,
	headers: &HeaderMap,
) -> Result<Composing, rpc::Error> {
	let inner = admin.inner();
	let Some(me) = me else {
		return Err(rpc::Error::unauthorized("Sign in to the admin first."));
	};
	let roles = inner
		.auth
		.roles(me.account)
		.await
		.map_err(|error| rpc::Error::server(error.to_string()))?;

	if !roles.iter().any(|role| inner.roles.contains(role)) {
		return Err(rpc::Error::forbidden(
			"This account isn't an admin. The main site decides who is.",
		));
	}

	if !admin.may(&roles, NotificationCapability::Compose) {
		return Err(rpc::Error::forbidden(
			"Your account can't write notifications in this admin. The main site gives the roles \
			 that can.",
		));
	}

	if !admin.may(&roles, capability) {
		return Err(rpc::Error::forbidden(
			"Your account can't send notifications in this admin: it may write drafts and test \
			 them on your own devices. The main site gives the roles that can send.",
		));
	}

	let connection = inner.notifications.clone().ok_or_else(|| {
		rpc::Error::not_found(
			"The admin isn't connected to a notifications service: set \
			 LEPTOSKIT_SERVICE_NOTIFICATIONS_URL and _TOKEN where it runs.",
		)
	})?;
	let (account, who) = recorded_as(admin, me.account)
		.await
		.map_err(|error| rpc::Error::server(error.to_string()))?;
	let broadcasting = Broadcasting::new(
		&inner.notification_roles,
		admin.may(&roles, NotificationCapability::Broadcast),
	);

	Ok(Composing {
		connection,
		account: me.account.to_string(),
		who,
		broadcasting,
		person: account
			.as_ref()
			.and_then(|account| (inner.notification_person)(account)),
		fresh: admin.signed_in_within(&me, crate::FRESH_SIGN_IN),
		roles: inner.notification_roles.clone(),
		zone: super::delivery::chosen_zone(headers)
			.unwrap_or_else(|| super::delivery::DEFAULT_ZONE.to_owned()),
	})
}

/// The signed-in admin's main-site account, and who what they do is
/// recorded as: its email, else its name, else their name in the admin.
pub(crate) async fn recorded_as(
	admin: &Admin,
	account: leptoskit_db::Id<leptoskit_auth::Account>,
) -> Result<(Option<crate::MainSiteAccount>, String), crate::AdminError> {
	let inner = admin.inner();
	let found = access::main_site_account(&inner.db, account).await?;
	let who = match found
		.as_ref()
		.and_then(|found| found.email.clone().or_else(|| found.name.clone()))
	{
		Some(who) => who,
		None => access::display_name(&inner.db, account).await?,
	};

	Ok((found, who))
}

/// `POST {BASE}/rpc/<name>`: one of the composer's operations, run as the
/// signed-in admin once they may write.
async fn run<O>(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
	body: Bytes,
) -> Response
where
	O: rpc::Operation<Context = rpc::server::ActionCx> + DeserializeOwned + Needs,
	O::Output: Serialize,
{
	let composing = match writer(&admin, me, O::CAPABILITY, &headers).await {
		Ok(composing) => composing,
		Err(error) => return refused(&error),
	};
	let op: O = match serde_json::from_slice(&body) {
		Ok(op) => op,
		Err(error) => {
			return refused(&rpc::Error::invalid(format!(
				"the arguments of `{}` don't fit: {error}",
				O::NAME
			)));
		}
	};
	// Whatever it changes, the Learn track reads afresh on the next page.
	let (connection, who) = (composing.connection.clone(), composing.who.clone());
	let context = leptoskit_db::Context::new().with(ComposePort(Arc::new(composing)));
	let identity = rpc::server::Identity::new(context);
	let answer = rpc::server::call_as(&admin.inner().db, identity, None, op).await;
	connection.kept().forget(&who);

	match answer {
		Ok(output) => server::no_store(axum::Json(output).into_response()),
		// A broadcast from someone who didn't sign in at the main site
		// lately: the page sends them there, and back to the draft.
		Err(rpc::Error::Refused { code, message, .. }) if code == FRESH_SIGN_IN => {
			server::no_store(
				(
					StatusCode::FORBIDDEN,
					axum::Json(serde_json::json!({ "error": FRESH_SIGN_IN, "sign_in": message })),
				)
					.into_response(),
			)
		}
		Err(error) => refused(&error),
	}
}

/// `POST {BASE}/notifications/new`: starts a draft as the signed-in admin
/// and opens its composer.
async fn new(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
) -> Response {
	let composing = match writer(&admin, me, NotificationCapability::Compose, &headers).await {
		Ok(composing) => composing,
		Err(error) => return refused(&error),
	};

	match composing.start(None).await {
		Ok(id) => Redirect::to(&edit_href(id)).into_response(),
		Err(error) => refused(&error),
	}
}

/// The delivery card for `spec`, on the wall of the zone the admin chose
/// (`chosen`), or the one a local time names, or UTC; and, for someone who
/// may write, their own devices to test on.
async fn delivery_card(
	admin: &Admin,
	connection: &Connection,
	account: Option<leptoskit_db::Id<leptoskit_auth::Account>>,
	spec: &SendSpec,
	chosen: Option<String>,
) -> Delivery {
	let zone = chosen
		.clone()
		.or_else(|| {
			spec.local_time
				.as_ref()
				.map(|local| local.default_zone().to_owned())
		})
		.unwrap_or_else(|| super::delivery::DEFAULT_ZONE.to_owned());
	let now = Utc::now();
	let devices = match account {
		None => Devices::default(),
		Some(account) => {
			let person = access::main_site_account(&admin.inner().db, account)
				.await
				.ok()
				.flatten()
				.and_then(|account| (admin.inner().notification_person)(&account));

			super::launch::own_devices(connection, person)
				.await
				.unwrap_or_else(|error| {
					Devices {
						devices: Vec::new(),
						note: Some(error.message().to_owned()),
					}
				})
		}
	};

	Delivery {
		fields: super::delivery::fields_of(spec, &zone),
		zones: if account.is_some() {
			super::delivery::zones()
		} else {
			Vec::new()
		},
		now: super::delivery::now_in(&zone, now),
		problem: super::delivery::passed(spec, &zone, now),
		words: super::delivery::words(spec, &zone),
		zone_chosen: chosen.is_some(),
		devices,
	}
}

/// Who may send, said for the viewer holding `roles`.
fn sending(admin: &Admin, roles: &[String]) -> Sending {
	let may_send = admin.may(roles, NotificationCapability::Send);
	let may_broadcast = admin.may(roles, NotificationCapability::Broadcast);
	let broadcasting = Broadcasting::new(&admin.inner().notification_roles, may_broadcast);
	let role = broadcasting.role();
	let over = super::people(broadcasting.over);
	let words = match (may_send, may_broadcast) {
		(false, _) => {
			"Your account may write drafts and test them on your own devices, but not send them. \
			 The main site gives the roles that can."
				.to_owned()
		}
		(true, false) => {
			format!(
				"Your account may send this. Sending to everyone, or to more than {over}, needs \
				 {role}, which your account doesn't have."
			)
		}
		(true, true) => {
			format!(
				"Your account may send this, and has {role}: sending to everyone, or to more than \
				 {over}, also asks you to type the count and to have signed in within five \
				 minutes."
			)
		}
	};

	Sending {
		may_send,
		may_broadcast,
		words,
	}
}

/// `GET {BASE}/notifications/campaigns/{id}/edit`: the composer. Someone
/// who may read but not write sees the draft as it is; a campaign that is
/// no longer a draft opens its results instead.
async fn edit(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
	Path(id): Path<String>,
) -> Response {
	let account = me.as_ref().map(|me| me.account);
	let gate = match super::routes::reader(&admin, me, &headers).await {
		Ok(gate) => gate,
		Err(response) => return response,
	};
	let editable = admin.may(&gate.roles, NotificationCapability::Compose);
	let chosen = super::delivery::chosen_zone(&headers);
	let mut drawers = Vec::new();
	let (title, state) = match (
		admin.inner().notifications.as_ref(),
		id.parse::<uuid::Uuid>(),
	) {
		(None, _) => (UNTITLED.to_owned(), State::NotConfigured),
		(Some(_), Err(_)) => {
			(
				UNTITLED.to_owned(),
				State::Missing(format!("`{id}` isn't a campaign's id.")),
			)
		}
		(Some(connection), Ok(id)) => {
			match connection.campaign(id).await {
				Err(failure) => (UNTITLED.to_owned(), State::Unreachable(failure.0)),
				Ok(super::client::Found::Missing(message)) => {
					(UNTITLED.to_owned(), State::Missing(message))
				}
				Ok(super::client::Found::Here(campaign)) => {
					if campaign.state != CampaignState::Draft {
						return Redirect::to(&format!("{BASE}/notifications/campaigns/{id}"))
							.into_response();
					}

					// Only who may write is offered the pickers and the count.
					let broadcasting = editable.then(|| {
						Broadcasting::new(
							&admin.inner().notification_roles,
							admin.may(&gate.roles, NotificationCapability::Broadcast),
						)
					});
					let offered = match broadcasting {
						Some(_) => addressing::offered(connection).await,
						None => Offered::default(),
					};
					let estimate = addressing::first_estimate(
						connection,
						campaign.draft.target.as_ref(),
						&campaign.draft.spec.category,
						broadcasting.as_ref(),
					)
					.await;
					let proofs = match measure(connection, campaign.draft.spec.clone()).await {
						Ok(proofs) => proofs,
						Err(error) => {
							Proofs {
								meters: Vec::new(),
								unmeasured: Some(error.message().to_owned()),
							}
						}
					};
					let draft = Draft {
						id: id.to_string(),
						revision: campaign.revision,
						editable,
						saved: format!(
							"Saved {} by {}",
							super::ago(campaign.updated_at, Utc::now()),
							campaign.updated_by
						),
						message: fields_of(&campaign.draft),
						limits: limits(),
						app: admin.inner().app_name.clone(),
						app_host: app_host(&admin),
						edit: edit_href(id),
						back: list::tab_href(Tab::Drafts),
						proofs,
						audience: leptoskit_admin_pages::audience::fields_of(
							campaign.draft.target.as_ref(),
						),
						offered,
						estimate,
						most_people: leptoskit_notifications::MAX_RECIPIENTS,
						delivery: delivery_card(
							&admin,
							connection,
							account.filter(|_| editable),
							&campaign.draft.spec,
							chosen.clone(),
						)
						.await,
						sending: sending(&admin, &gate.roles),
						held: Held {
							spec: campaign.draft.spec.clone(),
							target: campaign.draft.target.clone(),
						},
						by: match account {
							Some(account) => {
								recorded_as(&admin, account)
									.await
									.map_or_else(|_| gate.who.clone(), |(_, who)| who)
							}
							None => gate.who.clone(),
						},
					};
					drawers = vec![
						leptoskit_admin_pages::send_workings::Composing {
							id: &draft.id,
							revision: draft.revision,
							by: &draft.by,
							held: &draft.held,
							proofs: &draft.proofs,
							estimate: &draft.estimate,
						}
						.drawer(),
					];
					(
						campaign.draft.name.clone(),
						State::Connected(Box::new(draft)),
					)
				}
			}
		}
	};
	let status = match &state {
		State::Missing(_) => StatusCode::NOT_FOUND,
		_ => StatusCode::OK,
	};
	let page = Page::Composer(Box::new(Composer {
		title,
		state,
		drawers,
	}));

	super::routes::render(&admin, &gate, &headers, page, status).await
}

#[cfg(test)]
mod tests {
	use leptoskit_notifications::options::AppleOptions;

	use super::*;

	#[test]
	fn the_fields_write_over_a_draft_and_keep_what_they_dont_hold() {
		let mut draft = CampaignDraft {
			name: "Spring sale".into(),
			target: Some(SendTarget::Topic("news".into())),
			note: Some("Check with legal.".into()),
			..CampaignDraft::default()
		};
		draft.spec.options.apple = Some(AppleOptions {
			subtitle: Some("Today only".into()),
			..AppleOptions::default()
		});
		draft.spec.options.android = Some(AndroidOptions {
			color: Some("#e5304f".into()),
			..AndroidOptions::default()
		});

		let mut fields = fields_of(&draft);
		fields.title = "Half price".into();
		fields.sound = Sound::Named;
		fields.sound_name = "chime.aiff".into();
		fields.badge = Badge::Number;
		fields.badge_number = "3".into();
		fields.push_ttl = "not a number".into();
		fields.channel = "offers".into();
		fields.data = " {\"order\": \"42\"} ".into();

		let written = written(draft.clone(), &fields);
		assert_eq!(written.spec.title, "Half price");
		assert_eq!(
			written.spec.options.sound,
			Some(NotificationSound::Named("chime.aiff".into()))
		);
		assert_eq!(written.spec.options.badge, Some(BadgeSetting::Set(3)));
		assert_eq!(written.spec.options.push_ttl, None, "not a number: unset");
		assert_eq!(written.spec.data.as_deref(), Some("{\"order\": \"42\"}"));
		let android = written.spec.options.android.clone().unwrap();
		assert_eq!(android.channel_id.as_deref(), Some("offers"));
		assert_eq!(android.color.as_deref(), Some("#e5304f"), "kept");
		// What the composer doesn't write is kept.
		assert_eq!(written.target, draft.target);
		assert_eq!(written.note, draft.note);
		assert_eq!(written.spec.options.apple, draft.spec.options.apple);

		// The fields read back as they were written.
		let mut back = fields_of(&written);
		back.push_ttl = fields.push_ttl.clone();
		back.data = fields.data.clone();
		assert_eq!(back, fields);

		// Clearing the channel leaves no empty Android block behind.
		let mut bare = CampaignDraft::default();
		let mut fields = fields_of(&bare);
		fields.channel = "offers".into();
		bare = super::written(bare, &fields);
		fields.channel = String::new();
		assert_eq!(super::written(bare, &fields).spec.options.android, None);
	}
}
