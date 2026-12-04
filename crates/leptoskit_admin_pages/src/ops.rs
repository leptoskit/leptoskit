//! What a page asks the admin's server for while it is open.
//!
//! The browser opens these by type. The admin runs their bodies, and each
//! body hands the request to the admin's own [`Backend`], which the admin
//! builds once it knows the caller is a signed-in admin. Nothing here reads
//! a cookie or the control service.

#![expect(
	unused_qualifications,
	reason = "the operation macros name `leptoskit::rpc` in full beside this module's import"
)]

use leptoskit::rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

use crate::components::Tone;
use crate::model::Pulse;
use crate::model::live::Arrival;
use crate::model::notifications::Checked;
use crate::model::notifications::Choice;
use crate::model::notifications::ChoicesOf;
use crate::model::notifications::DeliveryFields;
use crate::model::notifications::Devices;
use crate::model::notifications::Launched;
use crate::model::notifications::MessageFields;
use crate::model::notifications::Proofs;
use crate::model::notifications::Reach;
use crate::model::notifications::Saved;
use crate::model::notifications::Source;
use crate::model::notifications::TestOutcome;

/// What happened to an operation, as it happens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Progress {
	/// One step: its place in the operation, what it said, and its phase.
	Step {
		/// Steps count from 1, in the order they happened.
		sequence: u64,
		message: String,
		tone: Tone,
		/// The phase in a word: `Running`.
		word: String,
	},
	/// It finished. The page loads again to show how.
	Done,
}

/// Operation `id`'s steps from here on, then [`Progress::Done`] once it
/// finishes. An operation that already finished says `Done` at once.
#[rpc::stream(crate = "leptoskit::rpc")]
pub async fn operation_progress(
	cx: &rpc::StreamCx,
	id: String,
) -> rpc::Result<impl futures::Stream<Item = Progress>> {
	cx.require::<Port>()?.0.progress(id)
}

/// What the analytics stream says: how fast events arrive, and each event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum Live {
	/// The pulse, about once a second.
	Pulse(Pulse),
	/// One event, as it arrives.
	Event(Arrival),
}

/// The pulse about once a second, and with `events`, every event from now
/// on.
#[rpc::stream(crate = "leptoskit::rpc")]
pub async fn analytics_live(
	cx: &rpc::StreamCx,
	events: bool,
) -> rpc::Result<impl futures::Stream<Item = Live>> {
	cx.require::<Port>()?.0.analytics(events)
}

/// The admin's side of the streams, for one signed-in admin.
#[cfg(feature = "ssr")]
pub trait Backend: Send + Sync + 'static {
	/// What happens to operation `id` from now on.
	///
	/// # Errors
	///
	/// When there is no such operation, or no control service.
	fn progress(&self, id: String) -> rpc::Result<futures::stream::BoxStream<'static, Progress>>;

	/// The analytics pulse, and with `events`, each event.
	///
	/// # Errors
	///
	/// When the admin isn't connected to an analytics service.
	fn analytics(&self, events: bool) -> rpc::Result<futures::stream::BoxStream<'static, Live>>;
}

/// The caller's [`Backend`], as the streams find it in their context.
#[cfg(feature = "ssr")]
#[derive(Clone)]
pub struct Port(pub std::sync::Arc<dyn Backend>);

/// Starts a new draft, named by the signed-in admin's server, and answers
/// its composer's address. With `audience`, such as a topic a row of
/// Audiences names, the draft is addressed to it; the admin's server
/// refuses one the service's checks would.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_new(
	cx: &rpc::ActionCx,
	#[serde(default, skip_serializing_if = "Option::is_none")] audience: Option<
		leptoskit_notifications::SendTarget,
	>,
) -> rpc::Result<String> {
	composer(cx)?.0.create(audience).await
}

/// Saves what the composer's fields hold over draft `id`, made from
/// `revision`. A draft someone changed since is not overwritten: the answer
/// says who.
///
/// `audience` is who it goes to, once the page holds a whole audience: the
/// last one it could make, which a half-built condition doesn't replace.
/// Without one, the draft keeps the audience it has.
///
/// `delivery` is when it goes, once the page changed it: the admin's
/// server turns the time on the wall into the service's schedule, and
/// refuses one that has passed. Without one, the draft keeps its schedule.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_save(
	cx: &rpc::ActionCx,
	id: String,
	revision: u32,
	message: MessageFields,
	#[serde(default, skip_serializing_if = "Option::is_none")] audience: Option<
		leptoskit_notifications::SendTarget,
	>,
	#[serde(default, skip_serializing_if = "Option::is_none")] delivery: Option<DeliveryFields>,
) -> rpc::Result<Saved> {
	composer(cx)?
		.0
		.save(id, revision, message, audience, delivery)
		.await
}

/// The signed-in admin's own devices, which a test goes to.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_devices(cx: &rpc::ActionCx) -> rpc::Result<Devices> {
	composer(cx)?.0.devices().await
}

/// Pushes draft `id`, as it is saved, to the signed-in admin's own
/// devices now, or to `device`, one of them: a test, which writes no
/// inbox row and reaches nobody else. The campaign's trail records it.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_test(
	cx: &rpc::ActionCx,
	id: String,
	#[serde(default, skip_serializing_if = "Option::is_none")] device: Option<String>,
) -> rpc::Result<Vec<TestOutcome>> {
	composer(cx)?.0.test(id, device).await
}

/// Counts draft `id`'s whole audience now, as sending it would, and says
/// what sending it will ask.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_check(cx: &rpc::ActionCx, id: String) -> rpc::Result<Checked> {
	composer(cx)?.0.check(id).await
}

/// Sends or schedules draft `id` at `revision`, which the person reviewed
/// as reaching `counted` people. A broadcast also needs `confirmation`,
/// that count as they typed it, and a fresh sign-in. The admin's server
/// counts again first, and refuses an audience that grew by more than a
/// tenth. Pressing it twice sends once.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_launch(
	cx: &rpc::ActionCx,
	id: String,
	revision: u32,
	counted: u32,
	#[serde(default)] confirmation: String,
) -> rpc::Result<Launched> {
	composer(cx)?
		.0
		.launch(id, revision, counted, confirmation)
		.await
}

/// Cancels campaign `id`'s scheduled send before anyone sees it, and
/// answers its results' address.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_cancel(cx: &rpc::ActionCx, id: String) -> rpc::Result<String> {
	composer(cx)?.0.cancel(id).await
}

/// About how many people `target` reaches now, and how many of them opted
/// out of `category`, counted by the service and said as the audience
/// meter says it.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_estimate(
	cx: &rpc::ActionCx,
	target: leptoskit_notifications::SendTarget,
	#[serde(default)] category: String,
) -> rpc::Result<Reach> {
	composer(cx)?.0.estimate(target, category).await
}

/// What an audience picker offers for `prefix`: the topics, or one
/// attribute key's values, each with how many people it stands for.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_choices(
	cx: &rpc::ActionCx,
	of: ChoicesOf,
	#[serde(default)] prefix: String,
) -> rpc::Result<Vec<Choice>> {
	composer(cx)?.0.choices(of, prefix).await
}

/// What each provider would be sent for draft `id` with the composer's
/// fields, measured by the service.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_preview(
	cx: &rpc::ActionCx,
	id: String,
	message: MessageFields,
) -> rpc::Result<Proofs> {
	composer(cx)?.0.preview(id, message).await
}

/// Copies a campaign or a send as a new draft, and answers its composer's
/// address.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_duplicate(cx: &rpc::ActionCx, source: Source) -> rpc::Result<String> {
	composer(cx)?.0.duplicate(source).await
}

/// Archives draft `id`, read at `revision`, and answers the Drafts tab's
/// address.
#[rpc::action(crate = "leptoskit::rpc")]
pub async fn compose_archive(cx: &rpc::ActionCx, id: String, revision: u32) -> rpc::Result<String> {
	composer(cx)?.0.archive(id, revision).await
}

/// The caller's [`Compose`], which the admin's server puts in the context
/// of an admin who may write notifications.
#[cfg(feature = "ssr")]
fn composer(cx: &rpc::ActionCx) -> rpc::Result<&ComposePort> {
	cx.get::<ComposePort>()
		.ok_or_else(|| rpc::Error::forbidden("Only the admin's own pages write notifications."))
}

/// The admin's side of the composer, for one signed-in admin who may
/// write notifications. It acts as them: every change names them.
#[cfg(feature = "ssr")]
pub trait Compose: Send + Sync + 'static {
	/// A new draft, addressed to `audience` when there is one, and its
	/// composer's address.
	fn create(
		&self,
		audience: Option<leptoskit_notifications::SendTarget>,
	) -> futures::future::BoxFuture<'static, rpc::Result<String>>;

	/// Saves `message` over draft `id`, made from `revision`, with
	/// `audience` as who it goes to and `delivery` as when, when the page
	/// holds them.
	fn save(
		&self,
		id: String,
		revision: u32,
		message: MessageFields,
		audience: Option<leptoskit_notifications::SendTarget>,
		delivery: Option<DeliveryFields>,
	) -> futures::future::BoxFuture<'static, rpc::Result<Saved>>;

	/// The admin's own devices.
	fn devices(&self) -> futures::future::BoxFuture<'static, rpc::Result<Devices>>;

	/// Tests draft `id` on the admin's own devices, or one of them.
	fn test(
		&self,
		id: String,
		device: Option<String>,
	) -> futures::future::BoxFuture<'static, rpc::Result<Vec<TestOutcome>>>;

	/// Counts draft `id`'s whole audience.
	fn check(&self, id: String) -> futures::future::BoxFuture<'static, rpc::Result<Checked>>;

	/// Launches draft `id` at `revision`, reviewed as `counted` people.
	fn launch(
		&self,
		id: String,
		revision: u32,
		counted: u32,
		confirmation: String,
	) -> futures::future::BoxFuture<'static, rpc::Result<Launched>>;

	/// Cancels campaign `id`'s scheduled send.
	fn cancel(&self, id: String) -> futures::future::BoxFuture<'static, rpc::Result<String>>;

	/// About how many people `target` reaches, with `category`'s opt-outs.
	fn estimate(
		&self,
		target: leptoskit_notifications::SendTarget,
		category: String,
	) -> futures::future::BoxFuture<'static, rpc::Result<Reach>>;

	/// The topics, or one key's values, that start with `prefix`.
	fn choices(
		&self,
		of: ChoicesOf,
		prefix: String,
	) -> futures::future::BoxFuture<'static, rpc::Result<Vec<Choice>>>;

	/// Measures draft `id` with `message` in place.
	fn preview(
		&self,
		id: String,
		message: MessageFields,
	) -> futures::future::BoxFuture<'static, rpc::Result<Proofs>>;

	/// A copy of `source` as a new draft, and its composer's address.
	fn duplicate(&self, source: Source)
	-> futures::future::BoxFuture<'static, rpc::Result<String>>;

	/// Archives draft `id`, read at `revision`, and answers where to go.
	fn archive(
		&self,
		id: String,
		revision: u32,
	) -> futures::future::BoxFuture<'static, rpc::Result<String>>;
}

/// The caller's [`Compose`], as the composer's operations find it.
#[cfg(feature = "ssr")]
#[derive(Clone)]
pub struct ComposePort(pub std::sync::Arc<dyn Compose>);
