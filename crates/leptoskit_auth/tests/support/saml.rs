//! A SAML identity provider for tests. It signs with the test-only key in
//! `tests/data/saml`, and writes each element it signs already in its
//! exclusive canonical form, so its digests need no canonicaliser and it
//! shares no code with the checks it tests.

#![allow(dead_code, reason = "each test uses some of it")]

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::Digest as _;

pub const PROTOCOL: &str = "urn:oasis:names:tc:SAML:2.0:protocol";
pub const ASSERTION: &str = "urn:oasis:names:tc:SAML:2.0:assertion";
pub const DS: &str = "http://www.w3.org/2000/09/xmldsig#";
pub const SUCCESS: &str = "urn:oasis:names:tc:SAML:2.0:status:Success";
pub const EMAIL_FORMAT: &str = "urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress";
pub const PERSISTENT: &str = "urn:oasis:names:tc:SAML:2.0:nameid-format:persistent";
pub const PASSWORD: &str = "urn:oasis:names:tc:SAML:2.0:ac:classes:PasswordProtectedTransport";
pub const MFA: &str = "https://refeds.org/profile/mfa";

/// The certificate whose key signs.
pub const CERTIFICATE: &str = include_str!("../data/saml/idp-rsa.pem");
/// A certificate for another key.
pub const OTHER_CERTIFICATE: &str = include_str!("../data/saml/other-rsa.pem");
/// The key [`CERTIFICATE`] holds. It signs nothing outside the tests.
const KEY: &str = include_str!("../data/saml/test-only-idp-rsa-key.pem");

const EXC_C14N: &str = "http://www.w3.org/2001/10/xml-exc-c14n#";

/// A response, field by field, for a test to change before it's signed.
#[derive(Clone, Debug)]
pub struct Response {
	pub issuer: String,
	/// Whether the response, outside its assertion, names its issuer too.
	pub outer_issuer: bool,
	pub destination: Option<String>,
	/// The request the response says it answers.
	pub in_response_to: Option<String>,
	/// The request the subject's confirmation says it answers.
	pub confirms: String,
	pub recipient: String,
	pub audience: String,
	pub name_id: String,
	pub name_id_format: String,
	pub issue_instant: String,
	pub not_before: String,
	pub not_on_or_after: String,
	pub authn_instant: String,
	pub authn_context: String,
	pub attributes: Vec<(String, Vec<String>)>,
	pub status: String,
	pub sign_assertion: bool,
	/// Whether the whole response, around its assertion, is signed.
	pub sign_outer: bool,
	/// Canonical XML put in the conditions, after the audience
	/// restriction.
	pub conditions_extra: String,
	/// Canonical XML put in the assertion, after its conditions.
	pub assertion_extra: String,
	/// Canonical XML put in the response, after its assertion.
	pub outer_extra: String,
	/// The assertion's `ID`.
	pub assertion_id: String,
}

impl Response {
	/// A response that checks out: from `issuer`, to `acs_url`, for the
	/// app at `audience`, answering `request_id`, issued at `now`, for Ada
	/// at acme.example.
	pub fn new(
		issuer: &str,
		acs_url: &str,
		audience: &str,
		request_id: &str,
		now: chrono::DateTime<chrono::Utc>,
	) -> Self {
		let at = |seconds: i64| {
			(now + chrono::TimeDelta::seconds(seconds))
				.format("%Y-%m-%dT%H:%M:%SZ")
				.to_string()
		};

		Self {
			issuer: issuer.to_owned(),
			outer_issuer: true,
			destination: Some(acs_url.to_owned()),
			in_response_to: Some(request_id.to_owned()),
			confirms: request_id.to_owned(),
			recipient: acs_url.to_owned(),
			audience: audience.to_owned(),
			name_id: "ada@acme.example".into(),
			name_id_format: EMAIL_FORMAT.into(),
			issue_instant: at(0),
			not_before: at(-60),
			not_on_or_after: at(300),
			authn_instant: at(-30),
			authn_context: PASSWORD.into(),
			attributes: vec![
				("email".into(), vec!["ada@acme.example".into()]),
				("firstName".into(), vec!["Ada".into()]),
				("lastName".into(), vec!["Lovelace".into()]),
			],
			status: SUCCESS.into(),
			sign_assertion: true,
			sign_outer: false,
			conditions_extra: String::new(),
			assertion_extra: String::new(),
			outer_extra: String::new(),
			assertion_id: "_a1".into(),
		}
	}

	/// The assertion, signed if it's to be.
	pub fn assertion(&self) -> String {
		let open = format!(
			"<saml:Assertion xmlns:saml=\"{ASSERTION}\" ID=\"{}\" IssueInstant=\"{}\" \
			 Version=\"2.0\">",
			attribute(&self.assertion_id),
			attribute(&self.issue_instant),
		);
		let issuer = format!("<saml:Issuer>{}</saml:Issuer>", text(&self.issuer));
		let mut body = format!(
			"<saml:Subject><saml:NameID Format=\"{}\">{}</saml:NameID>\
			 <saml:SubjectConfirmation Method=\"urn:oasis:names:tc:SAML:2.0:cm:bearer\">\
			 <saml:SubjectConfirmationData InResponseTo=\"{}\" NotOnOrAfter=\"{}\" \
			 Recipient=\"{}\"></saml:SubjectConfirmationData></saml:SubjectConfirmation>\
			 </saml:Subject>\
			 <saml:Conditions NotBefore=\"{}\" NotOnOrAfter=\"{}\"><saml:AudienceRestriction>\
			 <saml:Audience>{}</saml:Audience></saml:AudienceRestriction>{}</saml:Conditions>{}\
			 <saml:AuthnStatement AuthnInstant=\"{}\" SessionIndex=\"_s1\"><saml:AuthnContext>\
			 <saml:AuthnContextClassRef>{}</saml:AuthnContextClassRef></saml:AuthnContext>\
			 </saml:AuthnStatement>",
			attribute(&self.name_id_format),
			text(&self.name_id),
			attribute(&self.confirms),
			attribute(&self.not_on_or_after),
			attribute(&self.recipient),
			attribute(&self.not_before),
			attribute(&self.not_on_or_after),
			text(&self.audience),
			self.conditions_extra,
			self.assertion_extra,
			attribute(&self.authn_instant),
			text(&self.authn_context),
		);

		if !self.attributes.is_empty() {
			body.push_str("<saml:AttributeStatement>");

			for (name, values) in &self.attributes {
				let _ = write!(body, "<saml:Attribute Name=\"{}\">", attribute(name));

				for value in values {
					let _ = write!(
						body,
						"<saml:AttributeValue>{}</saml:AttributeValue>",
						text(value)
					);
				}

				body.push_str("</saml:Attribute>");
			}

			body.push_str("</saml:AttributeStatement>");
		}

		let close = "</saml:Assertion>";
		let signature = if self.sign_assertion {
			signature(&format!("{open}{issuer}{body}{close}"), &self.assertion_id)
		} else {
			String::new()
		};

		format!("{open}{issuer}{signature}{body}{close}")
	}

	/// The whole response, signed as it's to be.
	pub fn xml(&self) -> String {
		let mut open = format!("<samlp:Response xmlns:samlp=\"{PROTOCOL}\"");

		if let Some(destination) = &self.destination {
			let _ = write!(open, " Destination=\"{}\"", attribute(destination));
		}

		open.push_str(" ID=\"_r1\"");

		if let Some(id) = &self.in_response_to {
			let _ = write!(open, " InResponseTo=\"{}\"", attribute(id));
		}

		let _ = write!(
			open,
			" IssueInstant=\"{}\" Version=\"2.0\">",
			attribute(&self.issue_instant)
		);
		let issuer = if self.outer_issuer {
			format!(
				"<saml:Issuer xmlns:saml=\"{ASSERTION}\">{}</saml:Issuer>",
				text(&self.issuer)
			)
		} else {
			String::new()
		};

		let body = format!(
			"<samlp:Status><samlp:StatusCode Value=\"{}\"></samlp:StatusCode></samlp:Status>{}{}",
			attribute(&self.status),
			self.assertion(),
			self.outer_extra,
		);
		let close = "</samlp:Response>";
		let signature = if self.sign_outer {
			signature(&format!("{open}{issuer}{body}{close}"), "_r1")
		} else {
			String::new()
		};

		format!("{open}{issuer}{signature}{body}{close}")
	}

	/// The response as a `SAMLResponse` form field carries it.
	pub fn encoded(&self) -> String {
		STANDARD.encode(self.xml())
	}
}

/// An enveloped signature over `canonical`, the element with ID `id` in
/// its exclusive canonical form.
fn signature(canonical: &str, id: &str) -> String {
	let digest = STANDARD.encode(sha2::Sha256::digest(canonical.as_bytes()));
	let inner = format!(
		"<ds:CanonicalizationMethod Algorithm=\"{EXC_C14N}\"></ds:CanonicalizationMethod>\
		 <ds:SignatureMethod Algorithm=\"http://www.w3.org/2001/04/xmldsig-more#rsa-sha256\">\
		 </ds:SignatureMethod><ds:Reference URI=\"#{id}\"><ds:Transforms>\
		 <ds:Transform Algorithm=\"http://www.w3.org/2000/09/xmldsig#enveloped-signature\">\
		 </ds:Transform><ds:Transform Algorithm=\"{EXC_C14N}\"></ds:Transform></ds:Transforms>\
		 <ds:DigestMethod Algorithm=\"http://www.w3.org/2001/04/xmlenc#sha256\">\
		 </ds:DigestMethod><ds:DigestValue>{digest}</ds:DigestValue></ds:Reference>"
	);
	// Signed alone, the signed info declares its own namespace; inside the
	// signature it inherits it, as canonicalising it there would show.
	let signed = format!("<ds:SignedInfo xmlns:ds=\"{DS}\">{inner}</ds:SignedInfo>");
	let value = STANDARD.encode(sign(signed.as_bytes()));
	format!(
		"<ds:Signature xmlns:ds=\"{DS}\"><ds:SignedInfo>{inner}</ds:SignedInfo>\
		 <ds:SignatureValue>{value}</ds:SignatureValue></ds:Signature>"
	)
}

/// `message` signed with RSA PKCS #1 and SHA-256, by [`KEY`].
fn sign(message: &[u8]) -> Vec<u8> {
	let body: String = KEY
		.lines()
		.filter(|line| !line.starts_with("-----"))
		.collect();
	let der = STANDARD.decode(body).expect("the test key is base64");
	let key = ring::signature::RsaKeyPair::from_pkcs8(&der).expect("the test key is PKCS #8");
	let mut signature = vec![0; key.public().modulus_len()];
	key.sign(
		&ring::signature::RSA_PKCS1_SHA256,
		&ring::rand::SystemRandom::new(),
		message,
		&mut signature,
	)
	.expect("the test key signs");
	signature
}

/// `value` as canonical text content.
pub fn text(value: &str) -> String {
	value
		.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('>', "&gt;")
}

/// `value` as a canonical attribute value.
pub fn attribute(value: &str) -> String {
	value
		.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('"', "&quot;")
}
