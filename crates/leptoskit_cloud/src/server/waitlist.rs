//! The waitlist of an invite-only cloud: a signed-in person who has no
//! invite asks to be let in, and an operator lets them in, oldest first.
//!
//! Joining needs a verified address, because admitting mails it. An entry
//! is kept once admitted, marked with when and by whom, so the list shows
//! who came in this way; one admitted another way, by an invite or an
//! organisation's invitation, is marked with no operator. Admitting does
//! what redeeming an invite does: it admits the account (`cloud_grants`),
//! makes the personal organisation with the plan the operator names, or
//! the trial when they name none, and then mails the person. The named plan
//! follows the invite's rule (`plans::may_replace`): it never replaces a
//! live grant from an operator or an invite, or a running subscription.
//! Someone in already, another way that left their entry waiting, has the
//! entry marked with no operator and nothing else: no plan, no mail.
//!
//! An admission isn't recorded in `cloud_invite_redemptions`: that table
//! keeps each invite from being redeemed twice by one account, and an
//! admission redeems no invite. `cloud_grants` and the entry record it.

use leptoskit_auth::Account;
use leptoskit_auth::Mailer as _;
use leptoskit_db::Id;
use leptoskit_db::Tx;
use leptoskit_rpc as rpc;
use uuid::Uuid;

use super::audit;
use super::audit::Actor;
use super::authorize;
use super::identity::Caller;
use super::identity::caller;
use super::identity::client;
use super::jobs;
use super::plans::OfferOutcome;
use super::services;
use crate::account::WaitlistPlace;
use crate::operator::AdmissionSkipped;
use crate::operator::WaitlistEntrySummary;
use crate::tables::CloudAdmission;
use crate::tables::NewCloudAdmission;

/// How many entries one read of the list takes.
const ENTRY_BATCH: u64 = 1_000;

/// Whether `account` is on the waitlist and not yet let in, for `whoami`.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn is_waiting(
	db: &impl leptoskit_db::Read,
	account: Id<Account>,
) -> leptoskit_db::Result<bool> {
	CloudAdmission::query()
		.filter(|row| {
			row.account_id.eq(account)
				& row.waitlist_joined_at.is_not_null()
				& row.admitted_at.is_null()
		})
		.exists(db)
		.await
}

/// Admits `account` directly (without an operator, e.g. via an invite code or
/// an organisation invitation). If `account` already has a waiting waitlist
/// row, marks it admitted in place; otherwise inserts a direct admission row.
///
/// # Errors
///
/// When the database fails, or `Conflict` when a concurrent admission races.
pub(crate) async fn admit_member(tx: &Tx, account: Id<Account>) -> leptoskit_db::Result<()> {
	let now = leptoskit_db::now();

	if let Some(mut existing) = CloudAdmission::query()
		.filter(|row| row.account_id.eq(account))
		.first(tx)
		.await?
	{
		if existing.admitted_at.is_none() {
			existing.admitted_at = Some(now);
			existing.save(tx).await?;
		}

		return Ok(());
	}

	NewCloudAdmission {
		account_id: account,
		email: None,
		waitlist_joined_at: None,
		admitted_at: Some(now),
		admitted_by: None,
	}
	.insert(tx)
	.await?;
	Ok(())
}

pub(crate) async fn join_waitlist(cx: &rpc::MutationCx) -> rpc::Result<WaitlistPlace> {
	let caller = caller(cx.context())?;

	let Caller::Person { account, .. } = caller else {
		return Err(authorize::person_required("join the waitlist"));
	};

	let account = *account;
	let services = services(cx.context())?;

	if !services.invite_only() {
		return Err(rpc::Error::conflict(
			"waitlist_closed: this cloud isn't invite-only, so there is no waitlist to join",
		));
	}

	let entry = CloudAdmission::query()
		.filter(|row| row.account_id.eq(account))
		.first(cx.tx())
		.await?;

	if super::personal::is_admitted(cx.tx(), account).await? {
		return Ok(WaitlistPlace {
			admitted: true,
			joined_at: entry.and_then(|entry| entry.waitlist_joined_at),
		});
	}

	if let Some(entry) = entry
		&& let Some(joined_at) = entry.waitlist_joined_at
	{
		return Ok(WaitlistPlace {
			admitted: false,
			joined_at: Some(joined_at),
		});
	}

	let Some(email) = super::primary_email(cx.tx(), account).await? else {
		return Err(rpc::Error::forbidden(
			"email_required: verify an email address first: it is where you hear that you're in",
		));
	};
	let now = leptoskit_db::now();
	let entry = NewCloudAdmission {
		account_id: account,
		email: Some(email),
		waitlist_joined_at: Some(now),
		admitted_at: None,
		admitted_by: None,
	}
	.insert(cx.tx())
	.await
	// A concurrent join of the same account inserted first: retry, and
	// answer the place it kept.
	.map_err(super::retry_conflict)?;
	audit::record(
		cx.tx(),
		&Actor::from(caller),
		"waitlist.join",
		None,
		None,
		Some(entry.id.to_string()),
		&client(cx.context()),
	)
	.await?;
	Ok(WaitlistPlace {
		admitted: false,
		joined_at: entry.waitlist_joined_at,
	})
}

fn summary(entry: &CloudAdmission) -> WaitlistEntrySummary {
	WaitlistEntrySummary {
		id: entry.id.uuid(),
		account: entry.account_id.uuid(),
		email: entry.email.clone().unwrap_or_default(),
		joined_at: entry.waitlist_joined_at.unwrap_or(entry.created_at),
		admitted_at: entry.admitted_at,
		admitted_by: entry.admitted_by.map(|id| id.uuid()),
		skipped: None,
	}
}

pub(crate) async fn waitlist(cx: &rpc::QueryCx) -> rpc::Result<Vec<WaitlistEntrySummary>> {
	super::operator::operator(cx.db(), cx.context()).await?;
	let mut entries = Vec::new();
	let mut after: Option<Id<CloudAdmission>> = None;

	// IDs are time-ordered, so paging by them reads the whole list oldest
	// first without one unbounded read.
	loop {
		let page = CloudAdmission::query()
			.filter(|row| {
				let waitlisted = row.waitlist_joined_at.is_not_null();
				match after {
					Some(after) => waitlisted & row.id.gt(after),
					None => waitlisted,
				}
			})
			.order_by(|row| row.id.asc())
			.limit(ENTRY_BATCH)
			.all(cx.db())
			.await?;
		let done = (page.len() as u64) < ENTRY_BATCH;
		after = page.last().map(|row| row.id);
		entries.extend(page.iter().map(summary));

		if done {
			break;
		}
	}

	Ok(entries)
}

pub(crate) async fn admit_from_waitlist(
	cx: &rpc::MutationCx,
	entry: Uuid,
	plan: Option<String>,
	days: Option<u32>,
) -> rpc::Result<WaitlistEntrySummary> {
	let operator = super::operator::operator(cx.tx(), cx.context()).await?;
	let services = &services(cx.context())?.with_pricing(cx.tx()).await?;

	let plan = match &plan {
		Some(plan) => Some(super::plans::catalogued(services, plan)?),

		None if days.is_some() => {
			return Err(rpc::Error::invalid(
				"invalid_days: days need a plan to grant",
			));
		}

		None => None,
	};

	super::plans::check_days(days)?;
	let id = Id::<CloudAdmission>::from_uuid(entry);
	let mut entry = CloudAdmission::query()
		.filter(|row| row.id.eq(id) & row.waitlist_joined_at.is_not_null())
		.first(cx.tx())
		.await?
		.ok_or_else(|| rpc::Error::not_found("entry_not_found: there is no such waitlist entry"))?;

	if entry.admitted_at.is_some() {
		return Err(rpc::Error::conflict(
			"already_admitted: that person is in already",
		));
	}

	let account = entry.account_id;
	let client = client(cx.context());

	// In already, another way that left the entry waiting, such as being
	// made an operator: mark the entry, and grant and mail nothing, so a
	// plan they hold stays and they aren't told twice.
	if super::personal::is_admitted(cx.tx(), account).await? {
		entry.admitted_at = Some(leptoskit_db::now());
		entry.save(cx.tx()).await?;
		audit::record(
			cx.tx(),
			&Actor::Person(operator),
			"waitlist.admit",
			None,
			None,
			Some(format!("{}, in already", entry.id)),
			&client,
		)
		.await?;
		return Ok(WaitlistEntrySummary {
			skipped: Some(AdmissionSkipped::AlreadyIn),
			..summary(&entry)
		});
	}

	let mut organization =
		super::personal::ensure_in_tx(cx.tx(), services, account, &client, plan.is_none()).await?;

	let outcome = match &plan {
		Some(plan) => Some(
			super::plans::grant_on_admission(
				cx.tx(),
				services,
				&mut organization,
				plan,
				days,
				operator,
			)
			.await?,
		),
		None => None,
	};

	let (woke, skipped) = match outcome {
		Some(OfferOutcome::Applied { woke }) => (woke, None),
		Some(OfferOutcome::KeptExisting { current_plan, .. }) => {
			(false, Some(AdmissionSkipped::PlanKept { current_plan }))
		}
		Some(OfferOutcome::NoPlan) | None => (false, None),
	};

	entry.admitted_at = Some(leptoskit_db::now());
	entry.admitted_by = Some(operator);
	entry.save(cx.tx()).await?;
	audit::record(
		cx.tx(),
		&Actor::Person(operator),
		"waitlist.admit",
		Some(organization.id),
		None,
		Some(match (&plan, &skipped) {
			(Some(plan), None) => format!("{}, granting {plan}", entry.id),
			(Some(plan), Some(_)) => {
				format!("{}, keeping {} over {plan}", entry.id, organization.plan)
			}
			(None, _) => entry.id.to_string(),
		}),
		&client,
	)
	.await?;

	if let Some(email) = entry.email.clone() {
		// The plan's end, a grant's or a trial's, so the mail says for how
		// long.
		let until = super::plans::granted(cx.tx(), services, organization.id, None)
			.await?
			.filter(|granted| granted.plan == organization.plan)
			.and_then(|granted| granted.expires_at);
		let mail = super::emails::waitlist_admission_mail(
			email,
			&organization.slug,
			&organization.plan,
			until,
			services.origin(),
		);
		let mailer = services.mailer().clone();
		let waker = services.clone();
		// The mail goes once the admission is kept, and never for a retried
		// run. A failure to send is the mailer's to log; the person is in
		// either way and can sign in.
		cx.after_commit(async move {
			let _ = mailer.send(mail).await;

			if woke {
				jobs::wake(&waker);
			}
		});
	} else if woke {
		let waker = services.clone();
		cx.after_commit(async move { jobs::wake(&waker) });
	}

	Ok(WaitlistEntrySummary {
		skipped,
		..summary(&entry)
	})
}
