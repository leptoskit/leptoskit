//! The response checks against responses signed by another implementation
//! (`tests/data/saml/make_fixtures.sh`) and by the tests' own identity
//! provider, which turns each knob a check looks at; and the request,
//! metadata, and certificate handling.

#[path = "../../tests/support/saml.rs"]
mod idp;

use idp::Response;

use super::*;

const ASSERTION_SIGNED: &str = include_str!("../../tests/data/saml/assertion-signed.xml");
const RESPONSE_SIGNED: &str = include_str!("../../tests/data/saml/response-signed.xml");
const BOTH_SIGNED: &str = include_str!("../../tests/data/saml/both-signed.xml");
const EC_SIGNED: &str = include_str!("../../tests/data/saml/ec-signed.xml");
const PREFIX_LIST_SIGNED: &str = include_str!("../../tests/data/saml/prefix-list-signed.xml");
const SHA1_SIGNED: &str = include_str!("../../tests/data/saml/sha1-signed.xml");
const OTHER_KEY_SIGNED: &str = include_str!("../../tests/data/saml/other-key-signed.xml");
const UNSIGNED: &str = include_str!("../../tests/data/saml/unsigned.xml");

const EC_CERTIFICATE: &str = include_str!("../../tests/data/saml/idp-ec.pem");

const ISSUER: &str = "https://idp.example/metadata";
const AUDIENCE: &str = "https://app.example/auth/sso/org/metadata";
const ACS: &str = "https://app.example/auth/callback/sso-org";
const REQUEST: &str = "_req1";

fn at(text: &str) -> Timestamp {
	chrono::DateTime::parse_from_rfc3339(text)
		.expect("a time")
		.with_timezone(&chrono::Utc)
}

/// When the fixtures were issued, plus a minute.
fn fixture_now() -> Timestamp {
	at("2026-12-05T10:01:00Z")
}

fn now() -> Timestamp {
	at("2026-12-05T12:00:00Z")
}

fn expected(now: Timestamp) -> Expected<'static> {
	Expected {
		issuer: ISSUER,
		audience: AUDIENCE,
		recipient: ACS,
		request_id: REQUEST,
		now,
		max_age: None,
	}
}

fn keys() -> Vec<PublicKey> {
	vec![
		PublicKey::from_certificate(idp::CERTIFICATE).expect("the RSA certificate"),
		PublicKey::from_certificate(EC_CERTIFICATE).expect("the EC certificate"),
	]
}

fn response() -> Response {
	Response::new(ISSUER, ACS, AUDIENCE, REQUEST, now())
}

fn check(response: &Response) -> Result<Assertion, Refused> {
	check_response(&response.xml(), &keys(), &expected(now()))
}

fn refused(response: &Response) -> &'static str {
	match check(response) {
		Ok(read) => panic!("accepted {read:?}"),
		Err(Refused(why)) => why,
	}
}

#[test]
fn responses_signed_by_another_implementation_check_out() {
	for (name, xml) in [
		("assertion signed", ASSERTION_SIGNED),
		("response signed", RESPONSE_SIGNED),
		("both signed", BOTH_SIGNED),
		("ECDSA", EC_SIGNED),
		("prefix list", PREFIX_LIST_SIGNED),
	] {
		let read = check_response(xml, &keys(), &expected(fixture_now()))
			.unwrap_or_else(|refused| panic!("{name}: {refused}"));
		assert_eq!(read.name_id, "ada@acme.example", "{name}");
		assert_eq!(read.email().as_deref(), Some("ada@acme.example"), "{name}");
		assert_eq!(read.session_index.as_deref(), Some("_s1"), "{name}");
		assert_eq!(
			read.authn_instant,
			Some(at("2026-12-05T09:59:30Z")),
			"{name}"
		);
		assert!(!read.multiple_factors(), "{name}");
	}
}

#[test]
fn responses_signed_badly_by_another_implementation_are_refused() {
	for (xml, why) in [
		(UNSIGNED, "neither the response nor its assertion is signed"),
		(
			OTHER_KEY_SIGNED,
			"the signature isn't the identity provider's",
		),
		(
			SHA1_SIGNED,
			"the signature method isn't RSA or ECDSA with SHA-256 or stronger",
		),
	] {
		assert_eq!(
			check_response(xml, &keys(), &expected(fixture_now())),
			Err(Refused(why))
		);
	}
}

#[test]
fn a_response_checks_out_signed_either_way() {
	let read = check(&response()).expect("assertion signed");
	assert_eq!(read.name_id, "ada@acme.example");
	assert_eq!(read.name_id_format.as_deref(), Some(idp::EMAIL_FORMAT));
	assert_eq!(read.name().as_deref(), Some("Ada Lovelace"));
	assert_eq!(read.authn_context.as_deref(), Some(idp::PASSWORD));

	let mut both = response();
	both.sign_outer = true;
	check(&both).expect("both signed");

	let mut only_response = response();
	only_response.sign_assertion = false;
	only_response.sign_outer = true;
	check(&only_response).expect("response signed");
}

#[test]
fn what_is_read_comes_from_the_signed_assertion() {
	let mut response = response();
	response.name_id_format = idp::PERSISTENT.into();
	response.name_id = "00u1abcd".into();
	response.attributes = vec![
		(
			"http://schemas.xmlsoap.org/ws/2005/05/identity/claims/emailaddress".into(),
			vec!["Ada@acme.example".into()],
		),
		(
			"http://schemas.microsoft.com/identity/claims/displayname".into(),
			vec!["Ada L.".into()],
		),
		("groups".into(), vec!["eng".into(), "admins".into()]),
	];
	let read = check(&response).expect("checks out");
	assert_eq!(read.name_id, "00u1abcd");
	assert_eq!(read.email().as_deref(), Some("Ada@acme.example"));
	assert_eq!(read.name().as_deref(), Some("Ada L."));

	let claims = read.claims();
	assert_eq!(claims["name_id"], "00u1abcd");
	assert_eq!(
		claims["attributes"]["groups"],
		serde_json::json!(["eng", "admins"])
	);
	assert!(!claims.contains_key("amr"));

	// An opaque name and no address attribute give no address.
	response.attributes.clear();
	assert_eq!(check(&response).expect("checks out").email(), None);
}

#[test]
fn a_second_factor_at_the_identity_provider_reads_as_mfa() {
	let mut refeds = response();
	refeds.authn_context = idp::MFA.into();
	let read = check(&refeds).expect("checks out");
	assert!(read.multiple_factors());
	assert_eq!(read.claims()["amr"], serde_json::json!(["mfa"]));

	let mut entra = response();
	entra.attributes.push((
		MICROSOFT_METHODS.into(),
		vec![
			"http://schemas.microsoft.com/ws/2008/06/identity/authenticationmethod/password".into(),
			"http://schemas.microsoft.com/claims/multipleauthn".into(),
		],
	));
	assert!(check(&entra).expect("checks out").multiple_factors());

	// An attribute that merely shares the claim's name changes nothing.
	let mut spoof = response();
	spoof.attributes.push(("amr".into(), vec!["mfa".into()]));
	let claims = check(&spoof).expect("checks out").claims();
	assert!(!claims.contains_key("amr"));
}

#[test]
fn a_response_for_another_app_or_sign_in_is_refused() {
	let mut audience = response();
	audience.audience = "https://other.example/metadata".into();
	assert_eq!(refused(&audience), "the assertion is meant for another app");

	let mut recipient = response();
	recipient.recipient = "https://other.example/acs".into();
	assert_eq!(
		refused(&recipient),
		"the assertion was sent to another address"
	);

	let mut destination = response();
	destination.destination = Some("https://other.example/acs".into());
	assert_eq!(
		refused(&destination),
		"the response was sent to another address"
	);

	let mut answers = response();
	answers.in_response_to = Some("_other".into());
	assert_eq!(refused(&answers), "the response answers another sign-in");

	// Without the response saying, the confirmation must.
	let mut confirms = response();
	confirms.in_response_to = None;
	confirms.confirms = "_other".into();
	assert_eq!(refused(&confirms), "the assertion answers another sign-in");

	let mut issuer = response();
	issuer.issuer = "https://evil.example/metadata".into();
	assert_eq!(
		refused(&issuer),
		"the response comes from another identity provider than the organization's"
	);

	let mut restricted = response();
	restricted.conditions_extra =
		"<saml:AudienceRestriction><saml:Audience>https://other.example</saml:Audience>\
		 </saml:AudienceRestriction>"
			.into();
	assert_eq!(
		refused(&restricted),
		"the assertion is meant for another app"
	);
}

#[test]
fn only_a_valid_response_is_accepted_now() {
	let late = |minutes: i64| {
		(now() + chrono::TimeDelta::minutes(minutes))
			.format("%Y-%m-%dT%H:%M:%SZ")
			.to_string()
	};

	let mut expired = response();
	expired.not_on_or_after = late(-2);
	assert_eq!(refused(&expired), "the response has expired");

	let mut early = response();
	early.not_before = late(5);
	assert_eq!(
		refused(&early),
		"the response isn't valid yet; check the clocks"
	);

	let mut future = response();
	future.authn_instant = late(5);
	assert_eq!(
		refused(&future),
		"the person signed in at a time still to come"
	);

	// Within the minute clocks may disagree by.
	let mut skewed = response();
	skewed.not_before = (now() + chrono::TimeDelta::seconds(30))
		.format("%Y-%m-%dT%H:%M:%S%.3fZ")
		.to_string();
	check(&skewed).expect("within the skew");

	// SAML's times are UTC, which some send without the `Z`.
	let mut naive = response();
	naive.issue_instant = now().format("%Y-%m-%dT%H:%M:%S").to_string();
	check(&naive).expect("a time without its zone");
}

#[test]
fn a_fresh_sign_in_must_be_recent_at_the_identity_provider() {
	let mut stale = response();
	stale.authn_instant = (now() - chrono::TimeDelta::minutes(10))
		.format("%Y-%m-%dT%H:%M:%SZ")
		.to_string();
	let fresh = Expected {
		max_age: Some(300),
		..expected(now())
	};
	assert_eq!(
		check_response(&stale.xml(), &keys(), &fresh),
		Err(Refused(
			"the identity provider didn't sign the person in recently enough"
		))
	);
	check_response(&response().xml(), &keys(), &fresh).expect("signed in 30 seconds ago");
}

#[test]
fn the_identity_providers_refusal_is_told() {
	let mut failed = response();
	failed.status = "urn:oasis:names:tc:SAML:2.0:status:Responder".into();
	assert_eq!(
		refused(&failed),
		"the identity provider refused the sign-in"
	);
}

#[test]
fn a_transient_name_is_refused() {
	let mut transient = response();
	transient.name_id_format = TRANSIENT.into();
	assert!(refused(&transient).contains("transient name ID"));
}

#[test]
fn an_unsigned_or_changed_response_is_refused() {
	let mut unsigned = response();
	unsigned.sign_assertion = false;
	assert_eq!(
		refused(&unsigned),
		"neither the response nor its assertion is signed"
	);

	let changed = response()
		.xml()
		.replace("ada@acme.example", "eve@acme.example");
	assert_eq!(
		check_response(&changed, &keys(), &expected(now())),
		Err(Refused("the signed element was changed"))
	);

	// A comment that would split the name, as in CVE-2017-11427.
	let split = response()
		.xml()
		.replacen("ada@acme.example<", "ada@acme.example<!---->.evil<", 1);
	assert_eq!(
		check_response(&split, &keys(), &expected(now())),
		Err(Refused("the XML has a comment"))
	);
}

#[test]
fn a_second_or_encrypted_assertion_is_refused() {
	let mut evil = Response::new(ISSUER, ACS, AUDIENCE, REQUEST, now());
	evil.assertion_id = "_evil".into();
	evil.name_id = "eve@acme.example".into();
	evil.sign_assertion = false;

	let mut two = response();
	two.outer_extra = evil.assertion();
	assert_eq!(
		refused(&two),
		"the response must hold exactly one assertion"
	);

	// Signed around it, as an attacker can't, it's still refused.
	two.sign_outer = true;
	assert_eq!(
		refused(&two),
		"the response must hold exactly one assertion"
	);

	let mut encrypted = response();
	encrypted.outer_extra = format!(
		"<saml:EncryptedAssertion xmlns:saml=\"{}\"></saml:EncryptedAssertion>",
		idp::ASSERTION
	);
	assert!(refused(&encrypted).starts_with("the assertion is encrypted"));
}

#[test]
fn an_assertion_hidden_elsewhere_is_never_read() {
	let mut evil = Response::new(ISSUER, ACS, AUDIENCE, REQUEST, now());
	evil.assertion_id = "_evil".into();
	evil.name_id = "eve@acme.example".into();
	evil.sign_assertion = false;

	let mut hidden = response();
	hidden.outer_extra = format!("<samlp:Extensions>{}</samlp:Extensions>", evil.assertion());
	let read = check(&hidden).expect("the extension is ignored");
	assert_eq!(read.name_id, "ada@acme.example");
}

#[test]
fn an_assertion_says_each_thing_once() {
	let mut two_subjects = response();
	two_subjects.assertion_extra = "<saml:Subject><saml:NameID>eve@acme.example</saml:NameID>\
	                                </saml:Subject>"
		.into();
	assert_eq!(
		refused(&two_subjects),
		"an element SAML allows once appears twice"
	);

	let mut unknown = response();
	unknown.conditions_extra = "<saml:Condition></saml:Condition>".into();
	assert_eq!(
		refused(&unknown),
		"the assertion has a condition this app doesn't understand"
	);

	let mut one_time = response();
	one_time.conditions_extra = "<saml:OneTimeUse></saml:OneTimeUse>".into();
	check(&one_time).expect("one-time use is fine: every response is used once");

	let mut statement = response();
	statement.assertion_extra =
		"<saml:AuthzDecisionStatement Decision=\"Permit\" Resource=\"x\"></saml:AuthzDecisionStatement>"
			.into();
	assert_eq!(
		refused(&statement),
		"the assertion has statements this app doesn't understand"
	);
}

#[test]
fn a_request_asks_for_a_posted_response_here() {
	let request = authn_request(
		"_abc",
		at("2026-12-05T10:00:00.5Z"),
		"https://app.example/auth/sso/o&1/metadata",
		ACS,
		"https://idp.example/sso?x=1",
		true,
	);
	let document = roxmltree::Document::parse(&request).expect("well-formed");
	let root = document.root_element();
	assert!(xmldsig::is(root, PROTOCOL, "AuthnRequest"));
	assert_eq!(root.attribute("ID"), Some("_abc"));
	assert_eq!(root.attribute("Version"), Some("2.0"));
	assert_eq!(root.attribute("IssueInstant"), Some("2026-12-05T10:00:00Z"));
	assert_eq!(
		root.attribute("Destination"),
		Some("https://idp.example/sso?x=1")
	);

	assert_eq!(root.attribute("AssertionConsumerServiceURL"), Some(ACS));
	assert_eq!(root.attribute("ProtocolBinding"), Some(HTTP_POST));
	assert_eq!(root.attribute("ForceAuthn"), Some("true"));
	let issuer = root
		.children()
		.find(|node| xmldsig::is(*node, ASSERTION, "Issuer"))
		.expect("an issuer");
	assert_eq!(
		issuer.text(),
		Some("https://app.example/auth/sso/o&1/metadata")
	);

	let unforced = authn_request(
		"_abc",
		now(),
		AUDIENCE,
		ACS,
		"https://idp.example/sso",
		false,
	);
	assert!(!unforced.contains("ForceAuthn"));
}

/// Reads DEFLATE's stored blocks, the only kind [`deflate`] writes.
fn inflate_stored(mut bytes: &[u8]) -> Vec<u8> {
	let mut out = Vec::new();

	loop {
		let header = bytes[0];
		assert_eq!(header & 0b110, 0, "a stored block");
		let length = u16::from_le_bytes([bytes[1], bytes[2]]);
		let check = u16::from_le_bytes([bytes[3], bytes[4]]);
		assert_eq!(length, !check);
		let end = 5 + usize::from(length);
		out.extend_from_slice(&bytes[5..end]);

		bytes = &bytes[end..];

		if header & 1 == 1 {
			assert!(bytes.is_empty(), "nothing after the last block");

			return out;
		}
	}
}

#[test]
fn the_request_rides_in_the_redirect_deflated() {
	let request = authn_request(
		"_abc",
		now(),
		AUDIENCE,
		ACS,
		"https://idp.example/sso",
		false,
	);
	let url =
		redirect_url("https://idp.example/sso?idpid=C01", &request, "state+/=").expect("a URL");
	let url = url::Url::parse(&url).expect("parses");
	let pairs: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
	assert_eq!(pairs["idpid"], "C01");
	assert_eq!(pairs["RelayState"], "state+/=");
	let deflated = base64::engine::general_purpose::STANDARD
		.decode(&pairs["SAMLRequest"])
		.expect("base64");

	assert_eq!(inflate_stored(&deflated), request.as_bytes());

	for size in [0, 1, 0xFFFF, 0x1_0000, 0x2_0003] {
		let bytes: Vec<u8> = (0..size).map(|index| (index % 251) as u8).collect();
		assert_eq!(inflate_stored(&deflate(&bytes)), bytes, "{size} bytes");
	}
}

#[test]
fn the_request_rides_in_a_post_as_it_is() {
	let request = authn_request(
		"_abc",
		now(),
		AUDIENCE,
		ACS,
		"https://idp.example/sso",
		true,
	);
	let posted = base64::engine::general_purpose::STANDARD
		.decode(post_request(&request))
		.expect("base64");
	assert_eq!(posted, request.as_bytes());
}

#[test]
fn the_apps_metadata_names_it_and_where_responses_go() {
	let metadata = service_provider_metadata(AUDIENCE, ACS);
	let document = roxmltree::Document::parse(&metadata).expect("well-formed");
	let root = document.root_element();
	assert!(xmldsig::is(root, METADATA, "EntityDescriptor"));
	assert_eq!(root.attribute("entityID"), Some(AUDIENCE));
	let service = document
		.descendants()
		.find(|node| xmldsig::is(*node, METADATA, "AssertionConsumerService"))
		.expect("a consumer service");
	assert_eq!(service.attribute("Binding"), Some(HTTP_POST));
	assert_eq!(service.attribute("Location"), Some(ACS));
}

fn certificate_body(pem: &str) -> String {
	pem.lines()
		.filter(|line| !line.starts_with("-----"))
		.collect()
}

/// Metadata as Okta's admin pages give it.
fn okta_metadata(extra: &str) -> String {
	format!(
		"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
		 <md:EntityDescriptor xmlns:md=\"urn:oasis:names:tc:SAML:2.0:metadata\" \
		 entityID=\"http://www.okta.com/exk1\">\
		 <!-- Okta's own words -->\
		 <md:IDPSSODescriptor WantAuthnRequestsSigned=\"false\" \
		 protocolSupportEnumeration=\"urn:oasis:names:tc:SAML:2.0:protocol\">{extra}\
		 <md:KeyDescriptor use=\"signing\"><ds:KeyInfo xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\">\
		 <ds:X509Data><ds:X509Certificate>\n{}\n</ds:X509Certificate></ds:X509Data></ds:KeyInfo>\
		 </md:KeyDescriptor>\
		 <md:KeyDescriptor use=\"encryption\"><ds:KeyInfo xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\">\
		 <ds:X509Data><ds:X509Certificate>{}</ds:X509Certificate></ds:X509Data></ds:KeyInfo>\
		 </md:KeyDescriptor>\
		 <md:NameIDFormat>urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress</md:NameIDFormat>\
		 <md:SingleSignOnService Binding=\"urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST\" \
		 Location=\"https://acme.okta.com/app/acme/exk1/sso/saml\"/>\
		 <md:SingleSignOnService Binding=\"urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect\" \
		 Location=\"https://acme.okta.com/app/acme/exk1/sso/saml\"/>\
		 </md:IDPSSODescriptor></md:EntityDescriptor>",
		certificate_body(idp::CERTIFICATE),
		certificate_body(idp::OTHER_CERTIFICATE),
	)
}

#[test]
fn an_identity_providers_metadata_is_read() {
	let read = read_metadata(&okta_metadata("")).expect("reads");
	assert_eq!(read.entity_id, "http://www.okta.com/exk1");
	assert_eq!(read.sso_url, "https://acme.okta.com/app/acme/exk1/sso/saml");
	// It lists HTTP POST first, but takes HTTP redirect too, which needs
	// no page of the app's own.
	assert_eq!(read.binding, crate::SamlBinding::Redirect);
	// Only the signing certificate.
	let certificates = split_certificates(&read.certificates);
	assert_eq!(certificates.len(), 1);
	assert_eq!(
		PublicKey::from_certificate(&certificates[0]),
		PublicKey::from_certificate(idp::CERTIFICATE)
	);

	// Two signing certificates while it rotates, the second without a use.
	let rotating = okta_metadata(&format!(
		"<md:KeyDescriptor><ds:KeyInfo xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\">\
		 <ds:X509Data><ds:X509Certificate>{}</ds:X509Certificate></ds:X509Data></ds:KeyInfo>\
		 </md:KeyDescriptor>",
		certificate_body(EC_CERTIFICATE)
	));
	let read = read_metadata(&rotating).expect("reads");
	assert_eq!(split_certificates(&read.certificates).len(), 2);

	// Inside an `EntitiesDescriptor`, as some publish it.
	let wrapped = format!(
		"<md:EntitiesDescriptor xmlns:md=\"urn:oasis:names:tc:SAML:2.0:metadata\">{}\
		 </md:EntitiesDescriptor>",
		okta_metadata("").replace("<?xml version=\"1.0\" encoding=\"UTF-8\"?>", "")
	);
	assert_eq!(
		read_metadata(&wrapped).expect("reads").entity_id,
		"http://www.okta.com/exk1"
	);

	// Only HTTP POST, as Google Workspace lists, at its own address.
	let post_only = okta_metadata("")
		.replace("bindings:HTTP-Redirect", "bindings:HTTP-Artifact")
		.replacen(
			"https://acme.okta.com/app/acme/exk1/sso/saml",
			"https://acme.okta.com/app/acme/exk1/sso/saml/post",
			1,
		);
	let read = read_metadata(&post_only).expect("reads");
	assert_eq!(
		read.sso_url,
		"https://acme.okta.com/app/acme/exk1/sso/saml/post"
	);
	assert_eq!(read.binding, crate::SamlBinding::Post);

	// Keycloak says every realm wants signed requests, whether or not the
	// app's client does.
	let keycloak = okta_metadata("").replace(
		"WantAuthnRequestsSigned=\"false\"",
		"WantAuthnRequestsSigned=\"true\"",
	);
	assert_eq!(
		read_metadata(&keycloak).expect("reads").entity_id,
		"http://www.okta.com/exk1"
	);
}

#[test]
fn metadata_this_app_cant_use_is_refused() {
	let artifact_only = okta_metadata("")
		.replace("bindings:HTTP-Redirect", "bindings:HTTP-Artifact")
		.replace("bindings:HTTP-POST", "bindings:HTTP-Artifact");
	assert_eq!(
		read_metadata(&artifact_only),
		Err(Refused(
			"the identity provider takes sign-in requests by neither HTTP redirect nor HTTP POST"
		))
	);

	let service_provider = service_provider_metadata(AUDIENCE, ACS);
	assert_eq!(
		read_metadata(&service_provider),
		Err(Refused(
			"the metadata doesn't describe an identity provider"
		))
	);

	let entity = "<!DOCTYPE x [<!ENTITY e \"x\">]><x>&e;</x>";
	assert_eq!(
		read_metadata(entity),
		Err(Refused("the metadata isn't well-formed XML, or has a DTD"))
	);
}

#[test]
fn certificates_are_split_and_described() {
	let both = format!("{}\n{}", idp::CERTIFICATE, EC_CERTIFICATE);
	let split = split_certificates(&both);
	assert_eq!(split.len(), 2);
	assert_eq!(split[0], pem(&certificate_body(idp::CERTIFICATE)));

	// The bare base64 metadata carries.
	assert_eq!(
		split_certificates(&certificate_body(EC_CERTIFICATE)),
		vec![pem(&certificate_body(EC_CERTIFICATE))]
	);
	assert!(split_certificates("  \n").is_empty());

	let described = xmldsig::Certificate::read(idp::CERTIFICATE).expect("reads");
	assert_eq!(described.subject, "CN=idp.example RSA");
	assert_eq!(described.sha256.len(), 32 * 3 - 1);
	assert!(
		described
			.sha256
			.split(':')
			.all(|pair| pair.len() == 2 && pair == pair.to_ascii_uppercase()),
		"{}",
		described.sha256
	);
	// Made on 1 December 2026, for 3,650 days.
	assert_eq!(described.expires_at, at("2036-11-28T00:00:00Z"));
}
