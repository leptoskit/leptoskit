//! Organizations' single sign-on over SAML 2.0: the service provider's side
//! of the [Web Browser SSO
//! profile](https://docs.oasis-open.org/security/saml/v2.0/saml-profiles-2.0-os.pdf),
//! started by the app. The sign-in request goes to the identity provider by
//! HTTP redirect, which SAML's [conformance
//! rules](https://docs.oasis-open.org/security/saml/v2.0/saml-conformance-2.0-os.pdf)
//! require every identity provider to take, or, for one whose metadata
//! offers only HTTP POST, in a form a page on this site posts. Its response
//! comes back by HTTP POST to the same `/auth/callback/sso-…` address an
//! organization's OpenID Connect provider returns to.
//!
//! Like [`xmldsig`](crate::xmldsig), it reads a strict subset: the response
//! must answer a request this browser started (`InResponseTo`, which is
//! used once), be meant for this app (`Destination`, `Recipient`, and the
//! audience), come from the organization's identity provider (its issuer),
//! still be valid, and hold exactly one assertion, signed by a key from one
//! of the certificates the organization set up. Who signed in is read from
//! that very node, never from a search of the document. Encrypted
//! assertions, identity-provider-started sign-ins, and the artifact binding
//! aren't supported.
//!
//! The checks follow GitHub's account of [ruby-saml's parser
//! differentials](https://github.blog/security/vulnerability-research/sign-in-as-anyone-bypassing-saml-sso-authentication-with-parser-differentials/)
//! and the SAML [core](https://docs.oasis-open.org/security/saml/v2.0/saml-core-2.0-os.pdf)
//! and [bindings](https://docs.oasis-open.org/security/saml/v2.0/saml-bindings-2.0-os.pdf)
//! specifications.

use std::collections::BTreeMap;

use base64::Engine as _;
use leptoskit_db::Email;
use leptoskit_db::Timestamp;
use roxmltree::Node;

use crate::xmldsig;
use crate::xmldsig::PublicKey;
use crate::xmldsig::Refused;

/// SAML's protocol namespace.
const PROTOCOL: &str = "urn:oasis:names:tc:SAML:2.0:protocol";
/// SAML's assertion namespace.
const ASSERTION: &str = "urn:oasis:names:tc:SAML:2.0:assertion";
/// SAML's metadata namespace.
const METADATA: &str = "urn:oasis:names:tc:SAML:2.0:metadata";
const SUCCESS: &str = "urn:oasis:names:tc:SAML:2.0:status:Success";
const BEARER: &str = "urn:oasis:names:tc:SAML:2.0:cm:bearer";
const HTTP_REDIRECT: &str = "urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect";
const HTTP_POST: &str = "urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST";
const TRANSIENT: &str = "urn:oasis:names:tc:SAML:2.0:nameid-format:transient";
const ENTITY: &str = "urn:oasis:names:tc:SAML:2.0:nameid-format:entity";
const EMAIL_FORMAT: &str = "urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress";

/// How far clocks may disagree, in seconds, when checking a response's
/// times.
const SKEW: i64 = 60;

/// The most nodes an identity provider's metadata may have: more than a
/// response, since some list every claim they can send.
const METADATA_NODES: u32 = 100_000;

/// The authentication contexts that mean the identity provider asked for
/// more than one factor: [REFEDS MFA](https://refeds.org/profile/mfa),
/// Microsoft's, and SAML's own two-factor classes.
const MFA_CONTEXTS: &[&str] = &[
	"https://refeds.org/profile/mfa",
	"http://schemas.microsoft.com/claims/multipleauthn",
	"urn:oasis:names:tc:SAML:2.0:ac:classes:MobileTwoFactorContract",
	"urn:oasis:names:tc:SAML:2.0:ac:classes:MobileTwoFactorUnregistered",
];

/// The attribute Microsoft Entra ID and AD FS list the methods the person
/// used in, which includes [`MFA_CONTEXTS`]' Microsoft one after a second
/// factor.
const MICROSOFT_METHODS: &str = "http://schemas.microsoft.com/claims/authnmethodsreferences";

/// Attribute names identity providers send the address under, compared
/// without case: their own short names, and the URIs of WS-Federation
/// (Entra ID, AD FS) and LDAP (`mail`).
const EMAIL_ATTRIBUTES: &[&str] = &[
	"email",
	"mail",
	"emailaddress",
	"user.email",
	"http://schemas.xmlsoap.org/ws/2005/05/identity/claims/emailaddress",
	"urn:oid:0.9.2342.19200300.100.1.3",
];
/// The person's whole name.
const NAME_ATTRIBUTES: &[&str] = &[
	"name",
	"displayname",
	"display_name",
	"http://schemas.microsoft.com/identity/claims/displayname",
	"urn:oid:2.16.840.1.113730.3.1.241",
];
/// Their given name.
const GIVEN_NAME_ATTRIBUTES: &[&str] = &[
	"firstname",
	"first_name",
	"givenname",
	"given_name",
	"http://schemas.xmlsoap.org/ws/2005/05/identity/claims/givenname",
	"urn:oid:2.5.4.42",
];
/// Their family name.
const FAMILY_NAME_ATTRIBUTES: &[&str] = &[
	"lastname",
	"last_name",
	"surname",
	"sn",
	"family_name",
	"http://schemas.xmlsoap.org/ws/2005/05/identity/claims/surname",
	"urn:oid:2.5.4.4",
];

/// An organization's identity provider, as it set it up.
#[derive(Clone, Debug)]
pub(crate) struct IdentityProvider {
	/// What people call it, such as "Okta".
	pub name: String,
	/// Its entity ID, which its responses name as their issuer.
	pub entity_id: String,
	/// Where it takes sign-in requests.
	pub sso_url: String,
	/// How it takes them there.
	pub binding: crate::SamlBinding,
	/// The keys that may sign its responses.
	pub keys: Vec<PublicKey>,
}

/// What a response must say to answer this sign-in.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Expected<'a> {
	/// The identity provider's entity ID.
	pub issuer: &'a str,
	/// The app's entity ID, which the assertion must be restricted to.
	pub audience: &'a str,
	/// Where the response was posted: the assertion consumer service.
	pub recipient: &'a str,
	/// The ID of the request it answers.
	pub request_id: &'a str,
	/// Now.
	pub now: Timestamp,
	/// How long ago, in seconds, the person may have signed in at the
	/// identity provider, when the sign-in asked for a fresh one.
	pub max_age: Option<u64>,
}

/// What a checked assertion says about who signed in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Assertion {
	/// The subject's name: the identity provider's ID for them.
	pub name_id: String,
	/// What kind of name it is, such as persistent or an email address.
	pub name_id_format: Option<String>,
	/// When they authenticated at the identity provider.
	pub authn_instant: Option<Timestamp>,
	/// How they authenticated there.
	pub authn_context: Option<String>,
	/// The identity provider's session.
	pub session_index: Option<String>,
	/// The attributes it released, by name, with their text values.
	pub attributes: BTreeMap<String, Vec<String>>,
}

impl Assertion {
	/// The address it gives: an address attribute, or else the name, when
	/// it's an address.
	pub(crate) fn email(&self) -> Option<String> {
		self.attribute(EMAIL_ATTRIBUTES)
			.or_else(|| {
				let address = self.name_id_format.as_deref() == Some(EMAIL_FORMAT)
					|| Email::parse(&self.name_id).is_ok();
				address.then(|| self.name_id.clone())
			})
			.filter(|address| Email::parse(address).is_ok())
	}

	/// The person's name: given whole, or from its parts.
	pub(crate) fn name(&self) -> Option<String> {
		self.attribute(NAME_ATTRIBUTES).or_else(|| {
			let given = self.attribute(GIVEN_NAME_ATTRIBUTES);
			let family = self.attribute(FAMILY_NAME_ATTRIBUTES);

			match (given, family) {
				(Some(given), Some(family)) => Some(format!("{given} {family}")),
				(given, family) => given.or(family),
			}
		})
	}

	/// Whether the identity provider says it asked for more than one
	/// factor.
	pub(crate) fn multiple_factors(&self) -> bool {
		let context = self
			.authn_context
			.as_deref()
			.is_some_and(|context| MFA_CONTEXTS.contains(&context));
		let methods = self
			.attributes
			.get(MICROSOFT_METHODS)
			.is_some_and(|methods| {
				methods
					.iter()
					.any(|method| MFA_CONTEXTS.contains(&method.as_str()))
			});
		context || methods
	}

	/// The claims a sign-in gate sees: the name, how the person
	/// authenticated, the attributes under `attributes`, and `amr` holding
	/// `mfa` when the identity provider asked for more than one factor,
	/// as an OpenID Connect provider would say it
	/// ([RFC 8176](https://www.rfc-editor.org/rfc/rfc8176)).
	pub(crate) fn claims(&self) -> serde_json::Map<String, serde_json::Value> {
		use serde_json::Value;

		let mut claims = serde_json::Map::new();
		claims.insert("name_id".into(), Value::String(self.name_id.clone()));

		let optional = [
			("name_id_format", &self.name_id_format),
			("authn_context", &self.authn_context),
			("session_index", &self.session_index),
		];

		for (name, value) in optional {
			if let Some(value) = value {
				claims.insert(name.into(), Value::String(value.clone()));
			}
		}

		let attributes = self
			.attributes
			.iter()
			.map(|(name, values)| {
				let values = values.iter().cloned().map(Value::String).collect();
				(name.clone(), Value::Array(values))
			})
			.collect();
		claims.insert("attributes".into(), Value::Object(attributes));

		if self.multiple_factors() {
			claims.insert(
				"amr".into(),
				Value::Array(vec![Value::String("mfa".into())]),
			);
		}

		claims
	}

	/// The first value of the first attribute named one of `names`,
	/// compared without case.
	fn attribute(&self, names: &[&str]) -> Option<String> {
		names.iter().find_map(|wanted| {
			self.attributes
				.iter()
				.find(|(name, _)| name.eq_ignore_ascii_case(wanted))
				.and_then(|(_, values)| values.iter().find(|value| !value.trim().is_empty()))
				.map(|value| value.trim().to_owned())
		})
	}
}

/// Checks the identity provider's response, the XML in a `SAMLResponse`
/// once decoded, and returns what its assertion says.
pub(crate) fn check_response(
	xml: &str,
	keys: &[PublicKey],
	expected: &Expected<'_>,
) -> Result<Assertion, Refused> {
	let document = xmldsig::parse(xml)?;
	let response = document.root_element();

	if !xmldsig::is(response, PROTOCOL, "Response") {
		return Err(Refused("it isn't a SAML response"));
	}

	version(response)?;

	if response
		.attribute("Destination")
		.is_some_and(|destination| destination != expected.recipient)
	{
		return Err(Refused("the response was sent to another address"));
	}

	if response
		.attribute("InResponseTo")
		.is_some_and(|id| id != expected.request_id)
	{
		return Err(Refused("the response answers another sign-in"));
	}

	let mut parts = Parts::default();

	for child in elements(response)? {
		if xmldsig::is(child, ASSERTION, "Issuer") {
			once(&mut parts.issuer, child)?;
		} else if xmldsig::is(child, xmldsig::DS, "Signature") {
			parts.signed = true;
		} else if xmldsig::is(child, PROTOCOL, "Status") {
			once(&mut parts.status, child)?;
		} else if xmldsig::is(child, ASSERTION, "Assertion") {
			parts.assertions.push(child);
		} else if xmldsig::is(child, ASSERTION, "EncryptedAssertion") {
			return Err(Refused(
				"the assertion is encrypted, which isn't supported: turn assertion encryption off \
				 at the identity provider",
			));
		} else if !xmldsig::is(child, PROTOCOL, "Extensions") {
			return Err(Refused("the response has parts SAML doesn't use"));
		}
	}

	if let Some(issuer) = parts.issuer {
		check_issuer(issuer, expected)?;
	}

	check_status(parts.status.ok_or(Refused("the response has no status"))?)?;

	let [assertion] = parts.assertions[..] else {
		return Err(Refused("the response must hold exactly one assertion"));
	};
	let assertion_signed = elements(assertion)?
		.iter()
		.any(|child| xmldsig::is(*child, xmldsig::DS, "Signature"));

	if !parts.signed && !assertion_signed {
		return Err(Refused("neither the response nor its assertion is signed"));
	}

	// Whatever is signed must check out. Either signature covers the
	// assertion, which is read from the node checked.
	if parts.signed {
		xmldsig::verify(xml, response, keys)?;
	}

	if assertion_signed {
		xmldsig::verify(xml, assertion, keys)?;
	}

	read_assertion(assertion, expected)
}

/// The parts of a response or assertion, as they're met.
#[derive(Default)]
struct Parts<'a, 'input> {
	issuer: Option<Node<'a, 'input>>,
	status: Option<Node<'a, 'input>>,
	assertions: Vec<Node<'a, 'input>>,
	signed: bool,
	subject: Option<Node<'a, 'input>>,
	conditions: Option<Node<'a, 'input>>,
	authn: Option<Node<'a, 'input>>,
	attribute_statements: Vec<Node<'a, 'input>>,
}

/// Keeps `node` in `slot`, refusing a second.
fn once<'a, 'input>(
	slot: &mut Option<Node<'a, 'input>>,
	node: Node<'a, 'input>,
) -> Result<(), Refused> {
	if slot.replace(node).is_some() {
		return Err(Refused("an element SAML allows once appears twice"));
	}

	Ok(())
}

/// Reads the signed assertion: it must come from the identity provider,
/// be restricted to this app, confirm its subject for this sign-in, and
/// still be valid.
fn read_assertion(assertion: Node<'_, '_>, expected: &Expected<'_>) -> Result<Assertion, Refused> {
	version(assertion)?;
	not_after(assertion, "IssueInstant", expected.now)?;
	let mut parts = Parts::default();

	for child in elements(assertion)? {
		match (child.tag_name().namespace(), child.tag_name().name()) {
			(Some(ASSERTION), "Issuer") => once(&mut parts.issuer, child)?,
			(Some(xmldsig::DS), "Signature") | (Some(ASSERTION), "Advice") => {}
			(Some(ASSERTION), "Subject") => once(&mut parts.subject, child)?,
			(Some(ASSERTION), "Conditions") => once(&mut parts.conditions, child)?,
			(Some(ASSERTION), "AuthnStatement") => once(&mut parts.authn, child)?,
			(Some(ASSERTION), "AttributeStatement") => parts.attribute_statements.push(child),
			_ => {
				return Err(Refused(
					"the assertion has statements this app doesn't understand",
				));
			}
		}
	}

	check_issuer(
		parts
			.issuer
			.ok_or(Refused("the assertion doesn't name its issuer"))?,
		expected,
	)?;
	check_conditions(
		parts
			.conditions
			.ok_or(Refused("the assertion has no conditions, so no audience"))?,
		expected,
	)?;
	let mut read = read_subject(
		parts
			.subject
			.ok_or(Refused("the assertion has no subject"))?,
		expected,
	)?;
	read_authn(
		parts.authn.ok_or(Refused(
			"the assertion doesn't say how the person signed in",
		))?,
		expected,
		&mut read,
	)?;

	for statement in parts.attribute_statements {
		read_attributes(statement, &mut read)?;
	}

	Ok(read)
}

/// Checks an `Issuer` names the identity provider.
fn check_issuer(issuer: Node<'_, '_>, expected: &Expected<'_>) -> Result<(), Refused> {
	if issuer
		.attribute("Format")
		.is_some_and(|format| format != ENTITY)
	{
		return Err(Refused("the issuer isn't named as an entity"));
	}

	if xmldsig::text(issuer)?.trim_ascii() != expected.issuer {
		return Err(Refused(
			"the response comes from another identity provider than the organization's",
		));
	}

	Ok(())
}

/// Checks the response's status is success, saying why the identity
/// provider refused when it isn't.
fn check_status(status: Node<'_, '_>) -> Result<(), Refused> {
	let code = elements(status)?
		.into_iter()
		.find(|child| xmldsig::is(*child, PROTOCOL, "StatusCode"))
		.ok_or(Refused("the response's status has no code"))?;

	if code.attribute("Value") == Some(SUCCESS) {
		return Ok(());
	}

	let detail = elements(code)?
		.into_iter()
		.find(|child| xmldsig::is(*child, PROTOCOL, "StatusCode"))
		.and_then(|detail| detail.attribute("Value"))
		.and_then(|value| value.rsplit(':').next());

	Err(Refused(match detail {
		Some("AuthnFailed") => "the identity provider couldn't sign the person in",
		Some("RequestDenied") => "the identity provider turned the sign-in down",
		Some("NoPassive" | "NoAuthnContext") => {
			"the identity provider couldn't sign the person in the way this app asked"
		}
		Some("UnknownPrincipal") => "the identity provider doesn't know the person",
		_ => "the identity provider refused the sign-in",
	}))
}

/// Checks the conditions: in force now, and restricted to this app.
fn check_conditions(conditions: Node<'_, '_>, expected: &Expected<'_>) -> Result<(), Refused> {
	not_after(conditions, "NotBefore", expected.now)?;
	not_before(conditions, "NotOnOrAfter", expected.now)?;
	let mut restricted = false;

	for condition in elements(conditions)? {
		match (
			condition.tag_name().namespace(),
			condition.tag_name().name(),
		) {
			(Some(ASSERTION), "AudienceRestriction") => {
				// Each restriction must name this app (SAML core 2.5.1.4).
				let mut audiences = elements(condition)?.into_iter();
				let ours = audiences.try_fold(false, |found, audience| {
					if !xmldsig::is(audience, ASSERTION, "Audience") {
						return Err(Refused(
							"an audience restriction has parts SAML doesn't use",
						));
					}

					Ok(found || xmldsig::text(audience)?.trim_ascii() == expected.audience)
				})?;

				if !ours {
					return Err(Refused("the assertion is meant for another app"));
				}

				restricted = true;
			}
			// This app uses each response once anyway, and passes it on to
			// no one.
			(Some(ASSERTION), "OneTimeUse" | "ProxyRestriction") => {}
			_ => {
				return Err(Refused(
					"the assertion has a condition this app doesn't understand",
				));
			}
		}
	}

	if !restricted {
		return Err(Refused("the assertion isn't restricted to this app"));
	}

	Ok(())
}

/// Reads the subject's name, and checks a bearer confirmation that it's
/// for this sign-in, here, now.
fn read_subject(subject: Node<'_, '_>, expected: &Expected<'_>) -> Result<Assertion, Refused> {
	let mut name = None;
	let mut confirmed = Err(Refused("the subject isn't confirmed for this sign-in"));

	for child in elements(subject)? {
		match (child.tag_name().namespace(), child.tag_name().name()) {
			(Some(ASSERTION), "NameID") => {
				if name.replace(child).is_some() {
					return Err(Refused("the subject has two names"));
				}
			}
			(Some(ASSERTION), "EncryptedID") => {
				return Err(Refused(
					"the subject's name is encrypted, which isn't supported",
				));
			}
			(Some(ASSERTION), "SubjectConfirmation") => {
				if confirmed.is_err() {
					confirmed = confirm(child, expected);
				}
			}

			_ => return Err(Refused("the subject has parts this app doesn't understand")),
		}
	}

	confirmed?;
	let name = name.ok_or(Refused("the subject has no name"))?;
	let format = name.attribute("Format");

	if format == Some(TRANSIENT) {
		return Err(Refused(
			"the identity provider names the person differently each time (a transient name \
			 ID): have it send a persistent one, or their email address",
		));
	}

	let name_id = xmldsig::text(name)?.trim_ascii();

	if name_id.is_empty() || name_id.len() > 1024 {
		return Err(Refused("the subject's name is empty or too long"));
	}

	Ok(Assertion {
		name_id: name_id.to_owned(),
		name_id_format: format.map(str::to_owned),
		..Assertion::default()
	})
}

/// Checks a subject confirmation is a bearer's, for this sign-in, posted
/// here, and not yet expired.
fn confirm(confirmation: Node<'_, '_>, expected: &Expected<'_>) -> Result<(), Refused> {
	if confirmation.attribute("Method") != Some(BEARER) {
		return Err(Refused("the subject isn't confirmed as a bearer"));
	}

	let data = elements(confirmation)?
		.into_iter()
		.find(|child| xmldsig::is(*child, ASSERTION, "SubjectConfirmationData"))
		.ok_or(Refused("the subject's confirmation has no data"))?;

	if data.attribute("Recipient") != Some(expected.recipient) {
		return Err(Refused("the assertion was sent to another address"));
	}

	if data.attribute("InResponseTo") != Some(expected.request_id) {
		return Err(Refused("the assertion answers another sign-in"));
	}

	if data.attribute("NotOnOrAfter").is_none() {
		return Err(Refused("the subject's confirmation never expires"));
	}

	not_before(data, "NotOnOrAfter", expected.now)?;
	not_after(data, "NotBefore", expected.now)
}

/// Reads when and how the person authenticated, checking it's recent
/// enough when the sign-in asked for a fresh one.
fn read_authn(
	statement: Node<'_, '_>,
	expected: &Expected<'_>,
	read: &mut Assertion,
) -> Result<(), Refused> {
	let instant = time(statement, "AuthnInstant")?.ok_or(Refused(
		"the assertion doesn't say when the person signed in",
	))?;

	if instant > expected.now + chrono::TimeDelta::seconds(SKEW) {
		return Err(Refused("the person signed in at a time still to come"));
	}

	if let Some(max_age) = expected.max_age {
		let oldest = expected.now
			- chrono::TimeDelta::seconds(i64::try_from(max_age).unwrap_or(i64::MAX / 2))
			- chrono::TimeDelta::seconds(SKEW);

		if instant < oldest {
			return Err(Refused(
				"the identity provider didn't sign the person in recently enough",
			));
		}
	}

	read.authn_instant = Some(instant);
	read.session_index = statement.attribute("SessionIndex").map(str::to_owned);
	read.authn_context = statement
		.descendants()
		.find(|node| xmldsig::is(*node, ASSERTION, "AuthnContextClassRef"))
		.map(xmldsig::text)
		.transpose()?
		.map(|context| context.trim_ascii().to_owned());
	Ok(())
}

/// Reads an attribute statement's attributes with text values. A value
/// that holds markup is left out.
fn read_attributes(statement: Node<'_, '_>, read: &mut Assertion) -> Result<(), Refused> {
	for attribute in elements(statement)? {
		if xmldsig::is(attribute, ASSERTION, "EncryptedAttribute") {
			continue;
		}

		if !xmldsig::is(attribute, ASSERTION, "Attribute") {
			return Err(Refused("an attribute statement has parts SAML doesn't use"));
		}

		let name = attribute
			.attribute("Name")
			.ok_or(Refused("an attribute has no name"))?;
		let values = elements(attribute)?
			.into_iter()
			.filter(|value| xmldsig::is(*value, ASSERTION, "AttributeValue"))
			.filter_map(|value| xmldsig::text(value).ok())
			.map(str::to_owned);
		read.attributes
			.entry(name.to_owned())
			.or_default()
			.extend(values);
	}

	Ok(())
}

/// Checks an element is SAML 2.0.
fn version(node: Node<'_, '_>) -> Result<(), Refused> {
	if node.attribute("Version") == Some("2.0") {
		Ok(())
	} else {
		Err(Refused("it isn't SAML 2.0"))
	}
}

/// Checks the time in `attribute`, if there is one, has come: it's no
/// later than now, give or take the clocks' skew.
fn not_after(node: Node<'_, '_>, attribute: &str, now: Timestamp) -> Result<(), Refused> {
	match time(node, attribute)? {
		Some(at) if at > now + chrono::TimeDelta::seconds(SKEW) => {
			Err(Refused("the response isn't valid yet; check the clocks"))
		}

		_ => Ok(()),
	}
}

/// Checks the time in `attribute`, if there is one, hasn't passed.
fn not_before(node: Node<'_, '_>, attribute: &str, now: Timestamp) -> Result<(), Refused> {
	match time(node, attribute)? {
		Some(at) if at <= now - chrono::TimeDelta::seconds(SKEW) => {
			Err(Refused("the response has expired"))
		}

		_ => Ok(()),
	}
}

/// The time in `attribute`: an `xs:dateTime`, in UTC (SAML core 1.3.3),
/// with or without the `Z`.
fn time(node: Node<'_, '_>, attribute: &str) -> Result<Option<Timestamp>, Refused> {
	let Some(text) = node.attribute(attribute) else {
		return Ok(None);
	};
	let utc = chrono::DateTime::parse_from_rfc3339(text)
		.map(|time| time.with_timezone(&chrono::Utc))
		.or_else(|_| {
			chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f")
				.map(|time| time.and_utc())
		})
		.map_err(|_| Refused("a time in the response isn't a date and time"))?;
	Ok(Some(utc))
}

/// `node`'s child elements, refusing text between them but whitespace.
fn elements<'a, 'input>(node: Node<'a, 'input>) -> Result<Vec<Node<'a, 'input>>, Refused> {
	let mut children = Vec::new();

	for child in node.children() {
		if child.is_element() {
			children.push(child);
		} else if child
			.text()
			.is_some_and(|text| !text.trim_ascii().is_empty())
		{
			return Err(Refused("the response has text where SAML has none"));
		}
	}

	Ok(children)
}

/// A sign-in request (`AuthnRequest`) with ID `id`, from the app at
/// `entity_id`, asking for the response to be posted to `acs_url`.
/// `force` asks the identity provider to have the person sign in again,
/// rather than use its session.
pub(crate) fn authn_request(
	id: &str,
	issued: Timestamp,
	entity_id: &str,
	acs_url: &str,
	destination: &str,
	force: bool,
) -> String {
	let force = if force { " ForceAuthn=\"true\"" } else { "" };
	format!(
		"<samlp:AuthnRequest xmlns:samlp=\"{PROTOCOL}\" xmlns:saml=\"{ASSERTION}\" ID=\"{id}\" \
		 Version=\"2.0\" IssueInstant=\"{issued}\" Destination=\"{destination}\" \
		 AssertionConsumerServiceURL=\"{acs}\" ProtocolBinding=\"{HTTP_POST}\"{force}>\
		 <saml:Issuer>{issuer}</saml:Issuer>\
		 <samlp:NameIDPolicy AllowCreate=\"true\"/>\
		 </samlp:AuthnRequest>",
		id = escape(id),
		issued = issued.format("%Y-%m-%dT%H:%M:%SZ"),
		destination = escape(destination),
		acs = escape(acs_url),
		issuer = escape(entity_id),
	)
}

/// `request` as the HTTP-POST binding sends it, in a form's `SAMLRequest`:
/// base64-encoded, without the HTTP-Redirect binding's DEFLATE.
pub(crate) fn post_request(request: &str) -> String {
	base64::engine::general_purpose::STANDARD.encode(request)
}

/// Where the browser goes to send `request` to the identity provider by
/// the HTTP-Redirect binding: its SSO URL with the request deflated and
/// base64-encoded in `SAMLRequest`, and `relay_state` to come back with.
pub(crate) fn redirect_url(sso_url: &str, request: &str, relay_state: &str) -> Option<String> {
	let encoded = base64::engine::general_purpose::STANDARD.encode(deflate(request.as_bytes()));
	let mut url = url::Url::parse(sso_url).ok()?;
	url.query_pairs_mut()
		.append_pair("SAMLRequest", &encoded)
		.append_pair("RelayState", relay_state);
	Some(url.into())
}

/// `bytes` as DEFLATE ([RFC 1951](https://www.rfc-editor.org/rfc/rfc1951)),
/// which the HTTP-Redirect binding asks for, in stored blocks: every
/// inflater reads them, and a request is too small for compression to
/// matter.
fn deflate(bytes: &[u8]) -> Vec<u8> {
	let mut out = Vec::with_capacity(bytes.len() + 5 * (bytes.len() / 0xFFFF + 1));
	let mut chunks = bytes.chunks(0xFFFF).peekable();

	if chunks.peek().is_none() {
		// One empty final block.
		out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
	}

	while let Some(chunk) = chunks.next() {
		let last = chunks.peek().is_none();
		let length = u16::try_from(chunk.len()).unwrap_or(u16::MAX);
		out.push(u8::from(last));
		out.extend_from_slice(&length.to_le_bytes());
		out.extend_from_slice(&(!length).to_le_bytes());
		out.extend_from_slice(chunk);
	}

	out
}

/// The app's metadata as a service provider, which an identity provider
/// can read to set the app up: its entity ID and where to post responses.
/// The app doesn't sign its requests, and wants assertions signed.
pub(crate) fn service_provider_metadata(entity_id: &str, acs_url: &str) -> String {
	format!(
		"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
		 <md:EntityDescriptor xmlns:md=\"{METADATA}\" entityID=\"{entity}\">\
		 <md:SPSSODescriptor AuthnRequestsSigned=\"false\" WantAssertionsSigned=\"true\" \
		 protocolSupportEnumeration=\"{PROTOCOL}\">\
		 <md:NameIDFormat>{EMAIL_FORMAT}</md:NameIDFormat>\
		 <md:NameIDFormat>urn:oasis:names:tc:SAML:2.0:nameid-format:persistent</md:NameIDFormat>\
		 <md:AssertionConsumerService Binding=\"{HTTP_POST}\" Location=\"{acs}\" index=\"0\" \
		 isDefault=\"true\"/>\
		 </md:SPSSODescriptor>\
		 </md:EntityDescriptor>\n",
		entity = escape(entity_id),
		acs = escape(acs_url),
	)
}

/// What an identity provider's metadata says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IdentityProviderMetadata {
	/// Its entity ID.
	pub entity_id: String,
	/// Where it takes sign-in requests.
	pub sso_url: String,
	/// How it takes them there: by HTTP redirect when it offers that, which
	/// needs nothing from this site, and otherwise by HTTP POST.
	pub binding: crate::SamlBinding,
	/// Its signing certificates, as PEM.
	pub certificates: String,
}

/// Reads an identity provider's metadata, as its admin pages offer it:
/// one `EntityDescriptor` with an `IDPSSODescriptor`, or an
/// `EntitiesDescriptor` holding exactly one. Its signature, if it has one,
/// isn't checked: whoever sets the connection up vouches for it, as they
/// would for the values typed in.
pub(crate) fn read_metadata(xml: &str) -> Result<IdentityProviderMetadata, Refused> {
	let options = roxmltree::ParsingOptions {
		allow_dtd: false,
		nodes_limit: METADATA_NODES,
		..roxmltree::ParsingOptions::default()
	};
	let document = roxmltree::Document::parse_with_options(xml, options)
		.map_err(|_| Refused("the metadata isn't well-formed XML, or has a DTD"))?;
	let mut providers = document
		.descendants()
		.filter(|node| xmldsig::is(*node, METADATA, "IDPSSODescriptor"));
	let descriptor = providers.next().ok_or(Refused(
		"the metadata doesn't describe an identity provider",
	))?;

	if providers.next().is_some() {
		return Err(Refused(
			"the metadata describes more than one identity provider",
		));
	}

	let entity = descriptor
		.parent_element()
		.filter(|entity| xmldsig::is(*entity, METADATA, "EntityDescriptor"))
		.ok_or(Refused("the identity provider isn't in an entity"))?;
	let entity_id = entity
		.attribute("entityID")
		.ok_or(Refused("the metadata has no entity ID"))?;

	if !descriptor
		.attribute("protocolSupportEnumeration")
		.unwrap_or_default()
		.split_ascii_whitespace()
		.any(|protocol| protocol == PROTOCOL)
	{
		return Err(Refused("the identity provider doesn't speak SAML 2.0"));
	}

	// `WantAuthnRequestsSigned` is no reason to refuse: Keycloak says it of
	// every realm, whatever each client needs. An identity provider that
	// does insist on signed requests shows its own error at the test sign-in.
	let services: Vec<_> = descriptor
		.children()
		.filter(|node| xmldsig::is(*node, METADATA, "SingleSignOnService"))
		.collect();
	let location = |binding: &str| {
		services
			.iter()
			.find(|service| service.attribute("Binding") == Some(binding))
			.and_then(|service| service.attribute("Location"))
	};
	let (sso_url, binding) = location(HTTP_REDIRECT)
		.map(|url| (url, crate::SamlBinding::Redirect))
		.or_else(|| location(HTTP_POST).map(|url| (url, crate::SamlBinding::Post)))
		.ok_or(if services.is_empty() {
			Refused("the metadata names no single sign-on service")
		} else {
			Refused(
				"the identity provider takes sign-in requests by neither HTTP redirect nor HTTP \
				 POST",
			)
		})?;

	let mut certificates = String::new();

	for key in descriptor
		.children()
		.filter(|node| xmldsig::is(*node, METADATA, "KeyDescriptor"))
		.filter(|key| {
			key.attribute("use")
				.is_none_or(|purpose| purpose == "signing")
		}) {
		for certificate in key
			.descendants()
			.filter(|node| xmldsig::is(*node, xmldsig::DS, "X509Certificate"))
		{
			let body: String = xmldsig::text(certificate)?
				.split_ascii_whitespace()
				.collect();
			certificates.push_str(&pem(&body));
		}
	}

	if certificates.is_empty() {
		return Err(Refused("the metadata has no signing certificate"));
	}

	Ok(IdentityProviderMetadata {
		entity_id: entity_id.trim().to_owned(),
		sso_url: sso_url.trim().to_owned(),
		binding,
		certificates,
	})
}

/// A certificate's base64 DER as PEM.
fn pem(body: &str) -> String {
	let mut pem = String::from("-----BEGIN CERTIFICATE-----\n");

	for line in body.as_bytes().chunks(64) {
		pem.push_str(&String::from_utf8_lossy(line));
		pem.push('\n');
	}

	pem.push_str("-----END CERTIFICATE-----\n");
	pem
}

/// The certificates in `text`, PEM blocks one after another, each as its
/// own text.
pub(crate) fn split_certificates(text: &str) -> Vec<String> {
	let mut certificates = Vec::new();
	let mut current: Option<String> = None;

	for line in text.lines().map(str::trim) {
		if line.starts_with("-----BEGIN") {
			current = Some(String::new());
		} else if line.starts_with("-----END") {
			certificates.extend(current.take().map(|body| pem(&body)));
		} else if let Some(body) = &mut current {
			body.push_str(line);
		}
	}

	if certificates.is_empty() {
		// The base64 of one certificate, as metadata carries it.
		let body: String = text.split_ascii_whitespace().collect();

		if !body.is_empty() {
			certificates.push(pem(&body));
		}
	}

	certificates
}

/// `text` escaped for an attribute value or element content.
fn escape(text: &str) -> String {
	let mut escaped = String::with_capacity(text.len());

	for character in text.chars() {
		match character {
			'&' => escaped.push_str("&amp;"),
			'<' => escaped.push_str("&lt;"),
			'>' => escaped.push_str("&gt;"),
			'"' => escaped.push_str("&quot;"),
			'\'' => escaped.push_str("&apos;"),
			other => escaped.push(other),
		}
	}

	escaped
}

/// The response and metadata checks, for the fuzz targets in `fuzz/` to
/// call from outside the crate. Only a build for fuzzing has it: `cargo
/// fuzz` sets `--cfg fuzzing`. It isn't part of the API.
#[cfg(fuzzing)]
pub mod fuzzing {
	use super::Assertion;
	use super::Expected;
	use super::PublicKey;

	/// What an accepted response says about who signed in, to compare.
	#[derive(Clone, Debug, PartialEq, Eq)]
	pub struct Said(Assertion);

	/// The settings a response is checked with.
	pub struct Settings {
		keys: Vec<PublicKey>,
		issuer: String,
		audience: String,
		recipient: String,
		request_id: String,
		now: leptoskit_db::Timestamp,
	}

	impl Settings {
		/// Settings with the keys of `certificates` (PEM, or a metadata
		/// file's signing certificates), checked at `now` (RFC 3339).
		///
		/// # Panics
		///
		/// When a certificate or `now` doesn't read.
		#[must_use]
		pub fn new(
			certificates: &str,
			issuer: &str,
			audience: &str,
			recipient: &str,
			request_id: &str,
			now: &str,
		) -> Self {
			let pems = if certificates.contains("-----BEGIN") {
				super::split_certificates(certificates)
			} else {
				let document = roxmltree::Document::parse(certificates).expect("metadata");
				document
					.descendants()
					.filter(|node| super::xmldsig::is(*node, super::METADATA, "KeyDescriptor"))
					.filter(|key| {
						key.attribute("use")
							.is_none_or(|purpose| purpose == "signing")
					})
					.flat_map(|key| key.descendants())
					.filter(|node| super::xmldsig::is(*node, super::xmldsig::DS, "X509Certificate"))
					.flat_map(|node| super::split_certificates(node.text().unwrap_or_default()))
					.collect()
			};

			Self {
				keys: pems
					.iter()
					.map(|pem| PublicKey::from_certificate(pem).expect("a certificate"))
					.collect(),
				issuer: issuer.to_owned(),
				audience: audience.to_owned(),
				recipient: recipient.to_owned(),
				request_id: request_id.to_owned(),
				now: chrono::DateTime::parse_from_rfc3339(now)
					.expect("an RFC 3339 time")
					.with_timezone(&chrono::Utc),
			}
		}

		/// Checks `xml` as the response to this sign-in.
		///
		/// # Errors
		///
		/// Why it's refused.
		pub fn check(&self, xml: &str) -> Result<Said, String> {
			let expected = Expected {
				issuer: &self.issuer,
				audience: &self.audience,
				recipient: &self.recipient,
				request_id: &self.request_id,
				now: self.now,
				max_age: None,
			};
			super::check_response(xml, &self.keys, &expected)
				.map(Said)
				.map_err(|refused| refused.to_string())
		}
	}

	/// Reads `xml` as an identity provider's metadata.
	///
	/// # Errors
	///
	/// Why it's refused.
	pub fn read_metadata(xml: &str) -> Result<(), String> {
		super::read_metadata(xml)
			.map(drop)
			.map_err(|refused| refused.to_string())
	}
}

#[cfg(test)]
mod corpus;
#[cfg(test)]
mod tests;
