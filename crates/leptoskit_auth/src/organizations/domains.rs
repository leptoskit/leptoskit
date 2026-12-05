//! An organization's email domains, such as `acme.com`. Someone who may
//! manage them adds one, then proves it:
//!
//! - by a code emailed to an address there, or an address there already
//!   confirmed on their account, which shows someone at the domain added it,
//!   as [Clerk's affiliation](https://clerk.com/docs/guides/organizations/domain-verification)
//!   does;
//! - or by a DNS `TXT` record, which shows the organization controls the
//!   domain, as [WorkOS's verification](https://workos.com/docs/authkit/domain-verification)
//!   does.
//!
//! Once proven, its [`DomainEnrollment`] says what people with a confirmed
//! address at exactly that domain may do: nothing more, join with the
//! default role, or ask to join. Several organizations may have one domain,
//! since anyone at a company may set one up; once one proves it by DNS,
//! only its enrollment applies, and the latest to prove it owns it. Public
//! email domains, such as `gmail.com`, and throwaway ones can't be added.

use std::collections::BTreeMap;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::Duration;

use leptoskit_db::Email;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;
use leptoskit_db::Tx;

use super::server::permit;
use crate::Account;
use crate::Auth;
use crate::AuthError;
use crate::Challenge;
use crate::ConfirmDomain;
use crate::DnsRecord;
use crate::DomainCode;
use crate::DomainEnrollment;
use crate::DomainInfo;
use crate::EmailAddress;
use crate::EventKind;
use crate::JoinOutcome;
use crate::MANAGE_DOMAINS;
use crate::MANAGE_MEMBERS;
use crate::Mail;
use crate::Membership;
use crate::MembershipRequest;
use crate::MembershipRequestInfo;
use crate::NewChallenge;
use crate::NewMembership;
use crate::NewMembershipRequest;
use crate::NewOrganizationDomain;
use crate::Organization;
use crate::OrganizationDomain;
use crate::OrganizationSuggestion;
use crate::Purpose;
use crate::RequestInfo;
use crate::Result;
use crate::SignedIn;
use crate::auth::finish;
use crate::secrets;

/// Email domains anyone can sign up at, one a line.
const PUBLIC: &str = include_str!("public_domains.txt");

/// The most domains one organization may have.
const DOMAINS_PER_ORGANIZATION: u64 = 10;

/// DNS checks one domain may have in an hour.
const DNS_CHECKS_PER_HOUR: u32 = 30;

/// What adding a domain anyone can have an address at is told.
const PUBLIC_DOMAIN: &str =
	"anyone can have an address at that domain, so it can't belong to an organization";

impl Auth {
	/// `organization`'s email domains, oldest first, for those who may
	/// manage them.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when `me` isn't in it;
	/// [`AuthError::OrganizationRefused`] when their role may not manage its
	/// domains; [`AuthError::Unsupported`] when the app has no
	/// organizations; when the database fails.
	pub async fn organization_domains(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
	) -> Result<Vec<DomainInfo>> {
		let options = self.organization_options()?;
		let (_, mine) = self.membership_of(me.account, organization).await?;
		permit(options, &mine, MANAGE_DOMAINS)?;
		let rows = OrganizationDomain::query()
			.filter(|row| row.organization_id.eq(organization))
			.order_by(|row| row.created_at.asc())
			.all(&self.inner.db)
			.await?;
		let elsewhere = self.owned_elsewhere(organization, &rows).await?;

		Ok(rows
			.iter()
			.map(|row| self.domain_info(row, elsewhere.contains(&row.domain)))
			.collect())
	}

	/// Adds an email domain to `organization`, such as `acme.com`. It's
	/// proven at once when `me` has confirmed an address there; otherwise
	/// [`Auth::send_domain_code`] or [`Auth::check_domain_record`] proves
	/// it.
	///
	/// # Errors
	///
	/// [`AuthError::OrganizationRefused`] for something that isn't a
	/// domain, a public or throwaway one, one the organization has, or past
	/// ten; as [`Auth::organization_domains`].
	pub async fn add_organization_domain(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		domain: &str,
		request: &RequestInfo,
	) -> Result<DomainInfo> {
		let options = self.organization_options()?;
		let domain = checked_domain(domain)?;
		let (_, mine) = self.membership_of(me.account, organization).await?;
		permit(options, &mine, MANAGE_DOMAINS)?;
		let db = &self.inner.db;
		let count = OrganizationDomain::query()
			.filter(|row| row.organization_id.eq(organization))
			.count(db)
			.await?;

		if count >= DOMAINS_PER_ORGANIZATION {
			return Err(AuthError::OrganizationRefused(
				"an organization may have 10 domains",
			));
		}

		// Someone with a confirmed address there proves it by adding it.
		let affiliated = !self.addresses_at(me.account, &domain).await?.is_empty();
		let token =
			secrets::random::<16>()?
				.iter()
				.fold(String::with_capacity(32), |mut token, byte| {
					let _ = write!(token, "{byte:02x}");
					token
				});
		let tx = db.begin().await?;
		let result = async {
			let added = NewOrganizationDomain {
				organization_id: organization,
				domain: domain.clone(),
				enrollment: DomainEnrollment::Manual,
				affiliated_at: affiliated.then(leptoskit_db::now),
				owned_at: None,
				dns_token: token,
				created_by: Some(me.account),
			}
			.insert(&tx)
			.await
			.map_err(|error| match error {
				leptoskit_db::DbError::Conflict { .. } => {
					AuthError::OrganizationRefused("this organization has that domain already")
				}
				error => AuthError::Db(error),
			})?;

			if affiliated {
				self.record(
					&tx,
					Some(me.account),
					EventKind::OrganizationDomainVerified,
					Some(&domain),
					request,
				)
				.await?;
			}

			Ok(added)
		}
		.await;
		let added = finish(tx, result).await?;
		let elsewhere = self
			.owned_elsewhere(organization, std::slice::from_ref(&added))
			.await?;
		Ok(self.domain_info(&added, !elsewhere.is_empty()))
	}

	/// Takes an email domain away from `organization`: people at it are no
	/// longer offered it.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when it has no such domain; as
	/// [`Auth::organization_domains`].
	pub async fn remove_organization_domain(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		domain: Id<OrganizationDomain>,
		request: &RequestInfo,
	) -> Result<()> {
		let row = self.managed_domain(me, organization, domain).await?;
		let tx = self.inner.db.begin().await?;
		let result = async {
			OrganizationDomain::query()
				.filter(|old| old.id.eq(row.id))
				.delete(&tx)
				.await?;
			self.record(
				&tx,
				Some(me.account),
				EventKind::OrganizationDomainRemoved,
				Some(&row.domain),
				request,
			)
			.await
		}
		.await;
		finish(tx, result).await
	}

	/// Says how people with a confirmed address at the domain join
	/// `organization`. Anything but
	/// [`DomainEnrollment::Manual`] needs the domain proven.
	///
	/// # Errors
	///
	/// [`AuthError::OrganizationRefused`] for an unproven domain; as
	/// [`Auth::remove_organization_domain`].
	pub async fn set_domain_enrollment(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		domain: Id<OrganizationDomain>,
		enrollment: DomainEnrollment,
	) -> Result<DomainInfo> {
		let mut row = self.managed_domain(me, organization, domain).await?;

		if enrollment != DomainEnrollment::Manual
			&& row.affiliated_at.is_none()
			&& row.owned_at.is_none()
		{
			return Err(AuthError::OrganizationRefused(
				"verify the domain before people at it can join",
			));
		}

		OrganizationDomain::update()
			.filter(|old| old.id.eq(row.id))
			.set(|old| old.enrollment, enrollment)
			.run(&self.inner.db)
			.await?;
		row.enrollment = enrollment;
		let elsewhere = self
			.owned_elsewhere(organization, std::slice::from_ref(&row))
			.await?;
		Ok(self.domain_info(&row, !elsewhere.is_empty()))
	}

	/// Emails a code to `code.email`, an address at the domain, to prove
	/// someone there is adding it. An earlier code for the domain stops
	/// working. [`Auth::confirm_domain`] takes the code.
	///
	/// # Errors
	///
	/// [`AuthError::InvalidEmail`]; [`AuthError::OrganizationRefused`] for
	/// an address at another domain; [`AuthError::AddressNotAllowed`] when
	/// the app's address rules refuse it; [`AuthError::RateLimited`] by the
	/// same limits as sign-in codes; [`AuthError::Mail`]; as
	/// [`Auth::remove_organization_domain`].
	pub async fn send_domain_code(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		domain: Id<OrganizationDomain>,
		code: &DomainCode,
		request: &RequestInfo,
	) -> Result<()> {
		let row = self.managed_domain(me, organization, domain).await?;
		let address = Email::parse(&code.email).map_err(|_| AuthError::InvalidEmail)?;

		if domain_of(&address) != row.domain {
			return Err(AuthError::OrganizationRefused(
				"send the code to an address at the domain you're verifying",
			));
		}

		self.check_address(&address)?;
		let limits = self.inner.limits;

		if let Some(ip) = request.limit_ip_text() {
			self.limit(&[b"email-code-ip", ip.as_bytes()], limits.code_per_ip)
				.await?;
		}

		self.limit(
			&[b"email-code-address", address.as_bytes()],
			limits.code_per_address,
		)
		.await?;
		let db = &self.inner.db;
		let secret = secrets::generate_code()?;
		// The hash covers the code as typed codes are checked: normalized.
		let typed = secrets::normalize_code(&secret).unwrap_or_default();
		let id = row.id.uuid();
		let hash = self
			.inner
			.keys
			.hash(&code_parts(id.as_bytes(), &address, &typed));
		let ttl = self.inner.codes.lifetime;
		let expires_at = leptoskit_db::now() + crate::sessions::lifetime(ttl)?;
		let subject = code_subject(row.id);
		let tx = db.begin().await?;
		let result = async {
			Challenge::update()
				.filter(|old| {
					old.purpose.eq(Purpose::DomainCode)
						& old.subject.eq(subject.clone())
						& old.used_at.is_null()
				})
				.set(|old| old.used_at, Some(leptoskit_db::now()))
				.run(&tx)
				.await?;
			NewChallenge {
				purpose: Purpose::DomainCode,
				subject: subject.clone(),
				secret_hash: hash,
				state: None,
				attempts: 0,
				expires_at,
				used_at: None,
			}
			.insert(&tx)
			.await?;
			Ok(())
		}
		.await;
		finish(tx, result).await?;
		let name = Organization::find(db, organization)
			.await?
			.map(|organization| organization.name)
			.unwrap_or_default();
		let rendered = self
			.inner
			.email_renderer
			.domain_code(&crate::DomainCodeEmail {
				code: crate::SignInCodeEmail {
					app_name: &self.inner.app_name,
					origin: self.inner.origin.as_deref(),
					recipient: address.as_str(),
					code: &secret,
					expires_minutes: ttl.as_secs().div_ceil(60),
				},
				organization: &name,
				domain: &row.domain,
			});
		self.inner
			.mailer
			.send(Mail {
				to: address.to_string(),
				subject: rendered.subject,
				text: rendered.text,
				html: rendered.html,
			})
			.await?;
		Ok(())
	}

	/// Proves the domain with the code [`Auth::send_domain_code`] emailed
	/// to `confirm.email`.
	///
	/// # Errors
	///
	/// [`AuthError::InvalidCode`] for a wrong, expired, used, or
	/// over-guessed code, without saying which; [`AuthError::RateLimited`];
	/// as [`Auth::remove_organization_domain`].
	pub async fn confirm_domain(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		domain: Id<OrganizationDomain>,
		confirm: &ConfirmDomain,
		request: &RequestInfo,
	) -> Result<DomainInfo> {
		let mut row = self.managed_domain(me, organization, domain).await?;
		let address = Email::parse(&confirm.email).map_err(|_| AuthError::InvalidEmail)?;
		self.limit_code_checks(request).await?;
		let code = secrets::normalize_code(&confirm.code).unwrap_or_default();
		let id = row.id.uuid();
		let challenge = self
			.check_code(
				Purpose::DomainCode,
				&code_subject(row.id),
				&code_parts(id.as_bytes(), &address, &code),
			)
			.await?
			.ok_or(AuthError::InvalidCode)?;
		let now = leptoskit_db::now();
		let tx = self.inner.db.begin().await?;
		let result = async {
			self.claim_code(&tx, &challenge).await?;
			OrganizationDomain::update()
				.filter(|old| old.id.eq(row.id) & old.affiliated_at.is_null())
				.set(|old| old.affiliated_at, Some(now))
				.run(&tx)
				.await?;
			self.record(
				&tx,
				Some(me.account),
				EventKind::OrganizationDomainVerified,
				Some(&row.domain),
				request,
			)
			.await
		}
		.await;
		finish(tx, result).await?;
		row.affiliated_at.get_or_insert(now);
		let elsewhere = self
			.owned_elsewhere(organization, std::slice::from_ref(&row))
			.await?;
		Ok(self.domain_info(&row, !elsewhere.is_empty()))
	}

	/// Proves `organization` controls the domain by its DNS `TXT` record,
	/// [`DomainInfo::record`]. It then owns the domain: another
	/// organization that owned it no longer does, and only this one's
	/// enrollment applies.
	///
	/// # Errors
	///
	/// [`AuthError::DomainUnproven`] when the record isn't there yet;
	/// [`AuthError::Dns`] when the records couldn't be read;
	/// [`AuthError::RateLimited`] past 30 checks an hour; as
	/// [`Auth::remove_organization_domain`].
	pub async fn check_domain_record(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		domain: Id<OrganizationDomain>,
		request: &RequestInfo,
	) -> Result<DomainInfo> {
		let mut row = self.managed_domain(me, organization, domain).await?;
		let id = row.id.uuid();
		self.limit(
			&[b"domain-dns", id.as_bytes()],
			crate::Limit::new(DNS_CHECKS_PER_HOUR, Duration::from_hours(1)),
		)
		.await?;
		let record = self.record_for(&row);
		let reader = self
			.inner
			.domain_records
			.as_ref()
			.ok_or(AuthError::Unsupported("this app can't read DNS records"))?;
		let found = reader.txt(&record.name).await?;

		if !found.iter().any(|value| value.trim() == record.value) {
			return Err(AuthError::DomainUnproven);
		}

		let now = leptoskit_db::now();
		let tx = self.inner.db.begin().await?;
		let result = async {
			// The latest proof wins: DNS says who controls the domain now.
			OrganizationDomain::update()
				.filter(|other| {
					other.domain.eq(row.domain.clone())
						& other.organization_id.ne(organization)
						& other.owned_at.is_not_null()
				})
				.set(|other| other.owned_at, None::<Timestamp>)
				.run(&tx)
				.await?;
			OrganizationDomain::update()
				.filter(|old| old.id.eq(row.id))
				.set(|old| old.owned_at, Some(now))
				.run(&tx)
				.await?;
			self.record(
				&tx,
				Some(me.account),
				EventKind::OrganizationDomainVerified,
				Some(&row.domain),
				request,
			)
			.await
		}
		.await;
		finish(tx, result).await?;
		row.owned_at = Some(now);
		Ok(self.domain_info(&row, false))
	}

	/// The organizations `me` may join, or ask to, because a confirmed
	/// address of theirs is at one of their proven domains: not those
	/// they're in, or that turned them away.
	///
	/// # Errors
	///
	/// [`AuthError::Unsupported`] when the app has no organizations; when
	/// the database fails.
	pub async fn organization_suggestions(
		&self,
		me: &SignedIn,
	) -> Result<Vec<OrganizationSuggestion>> {
		self.organization_options()?;
		let db = &self.inner.db;
		let mut domains: Vec<String> = EmailAddress::query()
			.filter(|email| email.account_id.eq(me.account) & email.verified_at.is_not_null())
			.all(db)
			.await?
			.iter()
			.map(|email| domain_of(&email.address).to_owned())
			.collect();
		domains.sort();
		domains.dedup();

		if domains.is_empty() {
			return Ok(Vec::new());
		}

		let rows = OrganizationDomain::query()
			.filter(|row| {
				row.domain.in_list(domains.clone()) & row.enrollment.ne(DomainEnrollment::Manual)
			})
			.order_by(|row| row.created_at.asc())
			.all(db)
			.await?;
		let owners: BTreeMap<String, Id<Organization>> = OrganizationDomain::query()
			.filter(|row| row.domain.in_list(domains) & row.owned_at.is_not_null())
			.all(db)
			.await?
			.into_iter()
			.map(|row| (row.domain, row.organization_id))
			.collect();
		let mine: HashSet<Id<Organization>> = Membership::query()
			.filter(|row| row.account_id.eq(me.account))
			.all(db)
			.await?
			.into_iter()
			.map(|row| row.organization_id)
			.collect();
		let requests = MembershipRequest::query()
			.filter(|row| row.account_id.eq(me.account))
			.all(db)
			.await?;
		let mut offered: BTreeMap<Id<Organization>, OrganizationSuggestion> = BTreeMap::new();

		for row in rows {
			let proven = row.affiliated_at.is_some() || row.owned_at.is_some();
			let owned_by_another = owners
				.get(&row.domain)
				.is_some_and(|owner| *owner != row.organization_id);
			let request = requests
				.iter()
				.find(|request| request.organization_id == row.organization_id);
			let turned_away = request.is_some_and(|request| request.closed_at.is_some());

			if !proven || owned_by_another || turned_away || mine.contains(&row.organization_id) {
				continue;
			}

			let suggestion =
				offered
					.entry(row.organization_id)
					.or_insert_with(|| OrganizationSuggestion {
						organization_id: row.organization_id,
						organization: String::new(),
						image_url: None,
						domain: row.domain.clone(),
						enrollment: row.enrollment,
						requested: request.is_some(),
					});

			// Of two of its domains, the one that lets them in wins.
			if row.enrollment == DomainEnrollment::AutomaticInvitation {
				suggestion.enrollment = row.enrollment;
				suggestion.domain = row.domain;
			}
		}

		let ids: Vec<Id<Organization>> = offered.keys().copied().collect();
		let organizations = Organization::query()
			.filter(|row| row.id.in_list(ids))
			.order_by(|row| row.name.asc())
			.all(db)
			.await?;

		Ok(organizations
			.into_iter()
			.filter_map(|organization| {
				let mut suggestion = offered.remove(&organization.id)?;
				suggestion.organization = organization.name;
				suggestion.image_url = organization.image_url;
				Some(suggestion)
			})
			.collect())
	}

	/// Joins `organization` because a confirmed address of `me`'s is at one
	/// of its domains: at once, with the default role, when the domain
	/// invites them, and their session works in it; or, when it suggests
	/// it, by asking someone who manages its members.
	///
	/// # Errors
	///
	/// [`AuthError::OrganizationRefused`] when none of its domains offers
	/// it to them; [`AuthError::Unsupported`] when the app has no
	/// organizations; when the database fails.
	pub async fn join_organization(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		request: &RequestInfo,
	) -> Result<JoinOutcome> {
		let options = self.organization_options()?;

		if self
			.organization_role(me.account, organization)
			.await?
			.is_some()
		{
			return Ok(JoinOutcome::Joined {
				organization: self.organization(me, organization).await?,
			});
		}

		let suggestion = self
			.organization_suggestions(me)
			.await?
			.into_iter()
			.find(|suggestion| suggestion.organization_id == organization)
			.ok_or(AuthError::OrganizationRefused(
				"you can join this organization only with an invitation",
			))?;
		if suggestion.enrollment == DomainEnrollment::AutomaticInvitation {
			let tx = self.inner.db.begin().await?;
			let result = async {
				forget_request(&tx, organization, me.account).await?;
				NewMembership {
					organization_id: organization,
					account_id: me.account,
					role: options.default_role.clone(),
				}
				.insert(&tx)
				.await?;
				self.record(
					&tx,
					Some(me.account),
					EventKind::OrganizationJoined,
					Some(&suggestion.organization),
					request,
				)
				.await
			}
			.await;
			finish(tx, result).await?;
			self.choose_organization(me, Some(organization)).await?;
			return Ok(JoinOutcome::Joined {
				organization: self.organization(me, organization).await?,
			});
		}

		if suggestion.requested {
			return Ok(JoinOutcome::Requested);
		}

		// Read before the transaction, which may hold the only connection.
		let email = self
			.addresses_at(me.account, &suggestion.domain)
			.await?
			.into_iter()
			.next();
		let tx = self.inner.db.begin().await?;
		let result = async {
			NewMembershipRequest {
				organization_id: organization,
				account_id: me.account,
				email,
				closed_at: None,
			}
			.insert(&tx)
			.await?;
			self.record(
				&tx,
				Some(me.account),
				EventKind::OrganizationJoinRequested,
				Some(&suggestion.organization),
				request,
			)
			.await?;
			Ok(JoinOutcome::Requested)
		}
		.await;
		finish(tx, result).await
	}

	/// The requests to join `organization` waiting for an answer, oldest
	/// first, for those who may manage its members.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when `me` isn't in it;
	/// [`AuthError::OrganizationRefused`] when their role may not manage its
	/// members; when the database fails.
	pub async fn membership_requests(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
	) -> Result<Vec<MembershipRequestInfo>> {
		let options = self.organization_options()?;
		let (_, mine) = self.membership_of(me.account, organization).await?;
		permit(options, &mine, MANAGE_MEMBERS)?;
		Ok(MembershipRequest::query()
			.filter(|row| row.organization_id.eq(organization) & row.closed_at.is_null())
			.order_by(|row| row.created_at.asc())
			.all(&self.inner.db)
			.await?
			.into_iter()
			.map(|row| MembershipRequestInfo {
				id: row.id,
				account_id: row.account_id,
				email: row.email,
				created_at: row.created_at,
			})
			.collect())
	}

	/// Lets in someone who asked to join `organization`, with the default
	/// role.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when there's no such request waiting; as
	/// [`Auth::membership_requests`].
	pub async fn accept_membership_request(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		asked: Id<MembershipRequest>,
		request: &RequestInfo,
	) -> Result<()> {
		let options = self.organization_options()?;
		let (row, mine) = self.membership_of(me.account, organization).await?;
		permit(options, &mine, MANAGE_MEMBERS)?;
		let waiting = self.waiting_request(organization, asked).await?;
		let already = self
			.organization_role(waiting.account_id, organization)
			.await?
			.is_some();
		let tx = self.inner.db.begin().await?;
		let result = async {
			forget_request(&tx, organization, waiting.account_id).await?;

			if !already {
				NewMembership {
					organization_id: organization,
					account_id: waiting.account_id,
					role: options.default_role.clone(),
				}
				.insert(&tx)
				.await?;
				self.record(
					&tx,
					Some(waiting.account_id),
					EventKind::OrganizationJoined,
					Some(&row.name),
					request,
				)
				.await?;
			}

			Ok(())
		}
		.await;
		finish(tx, result).await
	}

	/// Turns away someone who asked to join `organization`: its domains
	/// stop offering it to them, until an invitation.
	///
	/// # Errors
	///
	/// As [`Auth::accept_membership_request`].
	pub async fn decline_membership_request(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		asked: Id<MembershipRequest>,
	) -> Result<()> {
		let options = self.organization_options()?;
		let (_, mine) = self.membership_of(me.account, organization).await?;
		permit(options, &mine, MANAGE_MEMBERS)?;
		let waiting = self.waiting_request(organization, asked).await?;
		MembershipRequest::update()
			.filter(|row| row.id.eq(waiting.id))
			.set(|row| row.closed_at, Some(leptoskit_db::now()))
			.run(&self.inner.db)
			.await?;
		Ok(())
	}

	/// The request `asked` to join `organization`, while it waits.
	async fn waiting_request(
		&self,
		organization: Id<Organization>,
		asked: Id<MembershipRequest>,
	) -> Result<MembershipRequest> {
		MembershipRequest::find(&self.inner.db, asked)
			.await?
			.filter(|row| row.organization_id == organization && row.closed_at.is_none())
			.ok_or(AuthError::NotFound)
	}

	/// `organization`'s domain `domain`, when `me` may manage its domains.
	async fn managed_domain(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		domain: Id<OrganizationDomain>,
	) -> Result<OrganizationDomain> {
		let options = self.organization_options()?;
		let (_, mine) = self.membership_of(me.account, organization).await?;
		permit(options, &mine, MANAGE_DOMAINS)?;
		OrganizationDomain::find(&self.inner.db, domain)
			.await?
			.filter(|row| row.organization_id == organization)
			.ok_or(AuthError::NotFound)
	}

	/// Which of `rows`' domains another organization than `organization`
	/// owns by DNS.
	async fn owned_elsewhere(
		&self,
		organization: Id<Organization>,
		rows: &[OrganizationDomain],
	) -> Result<HashSet<String>> {
		let domains: Vec<String> = rows.iter().map(|row| row.domain.clone()).collect();

		if domains.is_empty() {
			return Ok(HashSet::new());
		}

		Ok(OrganizationDomain::query()
			.filter(|row| {
				row.domain.in_list(domains)
					& row.organization_id.ne(organization)
					& row.owned_at.is_not_null()
			})
			.all(&self.inner.db)
			.await?
			.into_iter()
			.map(|row| row.domain)
			.collect())
	}

	/// `account`'s confirmed addresses at exactly `domain`.
	async fn addresses_at(&self, account: Id<Account>, domain: &str) -> Result<Vec<Email>> {
		Ok(EmailAddress::query()
			.filter(|email| email.account_id.eq(account) & email.verified_at.is_not_null())
			.all(&self.inner.db)
			.await?
			.into_iter()
			.map(|email| email.address)
			.filter(|address| domain_of(address) == domain)
			.collect())
	}

	/// The API's view of `row`.
	fn domain_info(&self, row: &OrganizationDomain, owned_elsewhere: bool) -> DomainInfo {
		DomainInfo {
			id: row.id,
			domain: row.domain.clone(),
			enrollment: row.enrollment,
			affiliated_at: row.affiliated_at,
			owned_at: row.owned_at,
			owned_elsewhere: owned_elsewhere && row.owned_at.is_none(),
			record: self.record_for(row),
			created_at: row.created_at,
		}
	}

	/// The `TXT` record that proves `row`'s organization controls its
	/// domain, named for the app, such as
	/// `_myapp-challenge.acme.com` holding `myapp-domain-verification=…`.
	fn record_for(&self, row: &OrganizationDomain) -> DnsRecord {
		let app = super::slug_from(&self.inner.app_name);
		let app = if app.is_empty() { "auth" } else { app.as_str() };
		DnsRecord {
			name: format!("_{app}-challenge.{}", row.domain),
			value: format!("{app}-domain-verification={}", row.dns_token),
		}
	}
}

/// Stops `organization`'s domains offering it to `account`, whom it removed:
/// an invitation brings them back.
pub(super) async fn turn_away(
	tx: &Tx,
	organization: Id<Organization>,
	account: Id<Account>,
) -> Result<()> {
	let now = leptoskit_db::now();
	let closed = MembershipRequest::update()
		.filter(|row| row.organization_id.eq(organization) & row.account_id.eq(account))
		.set(|row| row.closed_at, Some(now))
		.run(tx)
		.await?;

	if closed == 0 {
		NewMembershipRequest {
			organization_id: organization,
			account_id: account,
			email: None,
			closed_at: Some(now),
		}
		.insert(tx)
		.await?;
	}

	Ok(())
}

/// Forgets `account`'s request to join `organization`, or its refusal, as
/// they join.
pub(super) async fn forget_request(
	tx: &Tx,
	organization: Id<Organization>,
	account: Id<Account>,
) -> Result<()> {
	MembershipRequest::query()
		.filter(|row| row.organization_id.eq(organization) & row.account_id.eq(account))
		.delete(tx)
		.await?;
	Ok(())
}

/// `input` as a domain an organization may claim: lowercase, without a
/// leading `@` or a trailing dot.
pub(crate) fn checked_domain(input: &str) -> Result<String> {
	let trimmed = input.trim().trim_start_matches('@').trim_end_matches('.');

	if !trimmed.is_ascii() {
		return Err(AuthError::OrganizationRefused(
			"enter the domain in its ASCII form, which starts with xn--",
		));
	}

	let domain = trimmed.to_ascii_lowercase();
	let labels: Vec<&str> = domain.split('.').collect();
	let valid = domain.len() <= 253
		&& labels.len() >= 2
		&& labels.iter().all(|label| {
			(1..=63).contains(&label.len())
				&& label
					.bytes()
					.all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
				&& !label.starts_with('-')
				&& !label.ends_with('-')
		}) && labels
		.last()
		.is_some_and(|top| !top.bytes().all(|byte| byte.is_ascii_digit()));

	if !valid {
		return Err(AuthError::OrganizationRefused(
			"enter an email domain, such as acme.com",
		));
	}

	if public(&domain) {
		return Err(AuthError::OrganizationRefused(PUBLIC_DOMAIN));
	}

	Ok(domain)
}

/// Whether anyone can have an address at `domain`: a public email domain,
/// a domain under one, or a throwaway one.
fn public(domain: &str) -> bool {
	static DOMAINS: OnceLock<HashSet<&'static str>> = OnceLock::new();
	let domains = DOMAINS.get_or_init(|| {
		PUBLIC
			.lines()
			.map(str::trim)
			.filter(|line| !line.is_empty() && !line.starts_with('#'))
			.collect()
	});
	let mut candidate = domain;

	loop {
		if domains.contains(candidate) {
			return true;
		}

		match candidate.split_once('.') {
			Some((_, parent)) if parent.contains('.') => candidate = parent,
			_ => return crate::addresses::disposable(domain),
		}
	}
}

/// The part of `address` after the `@`.
fn domain_of(address: &Email) -> &str {
	address
		.as_str()
		.rsplit_once('@')
		.map_or("", |(_, domain)| domain)
}

/// The subject of a domain's code: its row.
fn code_subject(domain: Id<OrganizationDomain>) -> String {
	format!("domain:{domain}")
}

/// What a domain code's hash covers: the code, bound to the domain's row
/// and the address it went to.
fn code_parts<'a>(domain: &'a [u8], address: &'a Email, code: &'a str) -> [&'a [u8]; 4] {
	[b"domain-code", domain, address.as_bytes(), code.as_bytes()]
}

#[cfg(test)]
mod tests {
	use super::checked_domain;

	#[test]
	fn domains_are_lowercase_ascii_names_with_a_dot() {
		assert_eq!(checked_domain(" @Acme.COM. ").unwrap(), "acme.com");
		assert_eq!(checked_domain("eu.acme.co.uk").unwrap(), "eu.acme.co.uk");
		assert_eq!(
			checked_domain("xn--bcher-kva.example").unwrap(),
			"xn--bcher-kva.example"
		);

		for bad in [
			"acme",
			"acme..com",
			"-acme.com",
			"acme-.com",
			"ac me.com",
			"ada@acme.com",
			"10.0.0.1",
			"bücher.example",
			"",
		] {
			assert!(checked_domain(bad).is_err(), "{bad}");
		}
	}

	#[test]
	fn public_and_throwaway_domains_belong_to_no_one() {
		for public in [
			"gmail.com",
			"GMAIL.com",
			"outlook.com",
			"icloud.com",
			"proton.me",
			"yahoo.co.uk",
			"mailinator.com",
			"inbox.mailinator.com",
		] {
			assert!(checked_domain(public).is_err(), "{public}");
		}

		for company in ["acme.com", "gmail.example", "google.com", "apple.com"] {
			assert!(checked_domain(company).is_ok(), "{company}");
		}
	}
}
