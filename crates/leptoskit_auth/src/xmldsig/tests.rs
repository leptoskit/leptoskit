//! The checks against fixtures made by another implementation (libxml2's
//! canonicalisation and Python's `cryptography`, by
//! `tests/data/saml/make_fixtures.sh`), and against the ways SAML
//! signatures have been bypassed.

use proptest::prelude::*;
use serde::Deserialize;

use super::*;

const ASSERTION_SIGNED: &str = include_str!("../../tests/data/saml/assertion-signed.xml");
const RESPONSE_SIGNED: &str = include_str!("../../tests/data/saml/response-signed.xml");
const BOTH_SIGNED: &str = include_str!("../../tests/data/saml/both-signed.xml");
const EC_SIGNED: &str = include_str!("../../tests/data/saml/ec-signed.xml");
const PREFIX_LIST_SIGNED: &str = include_str!("../../tests/data/saml/prefix-list-signed.xml");
const SHA1_SIGNED: &str = include_str!("../../tests/data/saml/sha1-signed.xml");
const OTHER_KEY_SIGNED: &str = include_str!("../../tests/data/saml/other-key-signed.xml");
const UNSIGNED: &str = include_str!("../../tests/data/saml/unsigned.xml");

const RSA_CERTIFICATE: &str = include_str!("../../tests/data/saml/idp-rsa.pem");
const EC_CERTIFICATE: &str = include_str!("../../tests/data/saml/idp-ec.pem");
const SAML: &str = "urn:oasis:names:tc:SAML:2.0:assertion";

#[derive(Deserialize)]
struct Vector {
	name: String,
	xml: String,
	prefixes: Vec<String>,
	c14n: String,
}

#[test]
fn canonical_forms_match_libxml2() {
	let vectors: Vec<Vector> =
		serde_json::from_str(include_str!("../../tests/data/saml/c14n.json")).expect("vectors");
	assert!(vectors.len() >= 20);

	for vector in vectors {
		let document =
			parse(&vector.xml).unwrap_or_else(|refused| panic!("{}: {refused}", vector.name));
		let apex = document
			.descendants()
			.find(|node| node.attribute("ID") == Some("t"))
			.expect("the subtree");
		let prefixes: Vec<&str> = vector.prefixes.iter().map(String::as_str).collect();
		let canonical = canonicalize(&vector.xml, apex, None, &prefixes)
			.unwrap_or_else(|refused| panic!("{}: {refused}", vector.name));

		assert_eq!(canonical, vector.c14n, "{}", vector.name);
	}
}

/// The signature on `node`.
fn signature_of<'a, 'input>(node: Node<'a, 'input>) -> Option<Node<'a, 'input>> {
	node.children().find(|child| is(*child, DS, "Signature"))
}

fn rsa() -> Vec<PublicKey> {
	vec![PublicKey::from_certificate(RSA_CERTIFICATE).expect("the RSA certificate")]
}

/// The response, and its one assertion.
fn assertion<'a, 'input>(document: &'a Document<'input>) -> Node<'a, 'input> {
	document
		.root_element()
		.children()
		.find(|child| is(*child, SAML, "Assertion"))
		.expect("an assertion")
}

fn check(
	xml: &str,
	keys: &[PublicKey],
	signed: for<'a> fn(&'a Document<'a>) -> Vec<Node<'a, 'a>>,
) -> Result<(), Refused> {
	let document = parse(xml)?;

	for element in signed(&document) {
		verify(xml, element, keys)?;
	}

	Ok(())
}

fn the_assertion<'a>(document: &'a Document<'a>) -> Vec<Node<'a, 'a>> {
	vec![assertion(document)]
}

fn the_response<'a>(document: &'a Document<'a>) -> Vec<Node<'a, 'a>> {
	vec![document.root_element()]
}

fn both<'a>(document: &'a Document<'a>) -> Vec<Node<'a, 'a>> {
	vec![assertion(document), document.root_element()]
}

#[test]
fn signatures_made_elsewhere_check_out() {
	assert_eq!(check(ASSERTION_SIGNED, &rsa(), the_assertion), Ok(()));
	assert_eq!(check(RESPONSE_SIGNED, &rsa(), the_response), Ok(()));
	assert_eq!(check(BOTH_SIGNED, &rsa(), both), Ok(()));
	assert_eq!(check(PREFIX_LIST_SIGNED, &rsa(), the_assertion), Ok(()));

	let ec = vec![PublicKey::from_certificate(EC_CERTIFICATE).expect("the EC certificate")];
	assert!(matches!(ec[0], PublicKey::P256(_)));
	assert_eq!(check(EC_SIGNED, &ec, the_assertion), Ok(()));
	assert_eq!(
		check(EC_SIGNED, &rsa(), the_assertion),
		Err(Refused("the signature isn't the identity provider's")),
		"an RSA key doesn't check an ECDSA signature"
	);
}

#[test]
fn a_key_the_document_carries_counts_for_nothing() {
	// Its `KeyInfo` holds the certificate that signed it, which isn't the
	// identity provider's.
	assert_eq!(
		check(OTHER_KEY_SIGNED, &rsa(), the_assertion),
		Err(Refused("the signature isn't the identity provider's"))
	);
}

#[test]
fn sha1_is_refused() {
	assert_eq!(
		check(SHA1_SIGNED, &rsa(), the_assertion),
		Err(Refused(
			"the signature method isn't RSA or ECDSA with SHA-256 or stronger"
		))
	);
}

#[test]
fn an_unsigned_element_is_refused() {
	assert_eq!(
		check(UNSIGNED, &rsa(), the_assertion),
		Err(Refused("it isn't signed"))
	);
	// The response's own signature says nothing about an assertion the
	// caller reads unless it's inside the response, so the caller checks the
	// one it reads.
	assert_eq!(
		check(ASSERTION_SIGNED, &rsa(), the_response),
		Err(Refused("it isn't signed"))
	);
}

#[test]
fn a_changed_name_is_refused() {
	let changed = ASSERTION_SIGNED.replacen(
		">ada@acme.example</saml:NameID>",
		">grace@acme.example</saml:NameID>",
		1,
	);
	assert_ne!(changed, ASSERTION_SIGNED);
	assert_eq!(
		check(&changed, &rsa(), the_assertion),
		Err(Refused("the signed element was changed"))
	);

	// A signed response covers its assertion too.
	let changed = RESPONSE_SIGNED.replacen(
		">ada@acme.example</saml:NameID>",
		">grace@acme.example</saml:NameID>",
		1,
	);
	assert_eq!(
		check(&changed, &rsa(), the_response),
		Err(Refused("the signed element was changed"))
	);
}

#[test]
fn a_changed_signed_info_is_refused() {
	// The digest is the attacker's own, of their own assertion: the
	// signature over the signed info no longer checks out.
	let document = parse(ASSERTION_SIGNED).expect("parses");
	let element = assertion(&document);
	let signature = element
		.children()
		.find(|child| is(*child, DS, "Signature"))
		.expect("signature");
	let changed_xml = ASSERTION_SIGNED.replacen(
		">ada@acme.example</saml:NameID>",
		">grace@acme.example</saml:NameID>",
		1,
	);
	let changed = parse(&changed_xml).expect("parses");
	let canonical = canonicalize(
		&changed_xml,
		assertion(&changed),
		Some(
			assertion(&changed)
				.children()
				.find(|child| is(*child, DS, "Signature"))
				.expect("signature"),
		),
		&[],
	)
	.expect("canonical");
	use sha2::Digest as _;
	let digest = base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(canonical));
	let old = text(
		signature
			.descendants()
			.find(|node| is(*node, DS, "DigestValue"))
			.expect("digest"),
	)
	.expect("text");

	let forged = changed_xml.replacen(old, &digest, 1);

	assert_eq!(
		check(&forged, &rsa(), the_assertion),
		Err(Refused("the signature isn't the identity provider's"))
	);
}

#[test]
fn comments_that_could_split_a_name_are_refused() {
	// The 2018 truncation: canonical XML drops the comment, so the signature
	// still checks out, but a reader taking the first text sees another
	// address.
	let split = ASSERTION_SIGNED.replacen(
		">ada@acme.example</saml:NameID>",
		">ada@acme.example<!---->.evil.example</saml:NameID>",
		1,
	);
	assert_eq!(parse(&split).err(), Some(Refused("the XML has a comment")));
}

#[test]
fn a_dtd_is_refused() {
	let body = ASSERTION_SIGNED.trim_start_matches("<?xml version='1.0' encoding='UTF-8'?>\n");
	let with_dtd = format!("<!DOCTYPE samlp:Response [<!ENTITY name \"ada@acme.example\">]>{body}");
	assert_eq!(
		parse(&with_dtd).err(),
		Some(Refused("the XML isn't well-formed, or has a DTD"))
	);
}

#[test]
fn a_copy_of_the_signed_assertion_beside_another_is_refused() {
	// Signature wrapping: the signed assertion moves into an extension,
	// keeping its ID, and an unsigned one takes its place. Two elements
	// with one ID never parse.
	let document = parse(ASSERTION_SIGNED).expect("parses");
	let signed = &ASSERTION_SIGNED[assertion(&document).range()];
	let evil = signed.replacen("ada@acme.example", "grace@acme.example", 2);
	let wrapped = ASSERTION_SIGNED.replacen(
		signed,
		&format!("<samlp:Extensions>{signed}</samlp:Extensions>{evil}"),
		1,
	);
	assert_eq!(
		parse(&wrapped).err(),
		Some(Refused("two elements have the same ID"))
	);

	// With another ID, the unsigned one has no signature of its own, and
	// the signature inside it names the other.
	let evil = evil.replacen("ID=\"_a1\"", "ID=\"_evil\"", 1);
	let wrapped = ASSERTION_SIGNED.replacen(
		signed,
		&format!("<samlp:Extensions>{signed}</samlp:Extensions>{evil}"),
		1,
	);
	let document = parse(&wrapped).expect("parses");
	let read = document
		.root_element()
		.children()
		.rfind(|child| is(*child, SAML, "Assertion"))
		.expect("the unsigned assertion");
	assert_eq!(read.attribute("ID"), Some("_evil"));
	assert_eq!(
		verify(&wrapped, read, &rsa()),
		Err(Refused(
			"the signature doesn't reference the element it's on"
		))
	);
}

#[test]
fn a_signature_naming_another_element_is_refused() {
	let elsewhere = ASSERTION_SIGNED.replacen("URI=\"#_a1\"", "URI=\"#_r1\"", 1);
	assert_eq!(
		check(&elsewhere, &rsa(), the_assertion),
		Err(Refused(
			"the signature doesn't reference the element it's on"
		))
	);
	let whole_document = ASSERTION_SIGNED.replacen("URI=\"#_a1\"", "URI=\"\"", 1);
	assert_eq!(
		check(&whole_document, &rsa(), the_assertion),
		Err(Refused(
			"the signature doesn't reference the element it's on"
		))
	);
}

#[test]
fn parts_saml_doesnt_use_are_refused() {
	let with_object = ASSERTION_SIGNED.replacen(
		"</ds:Signature>",
		"<ds:Object><x/></ds:Object></ds:Signature>",
		1,
	);
	assert_eq!(
		check(&with_object, &rsa(), the_assertion),
		Err(Refused("the signature has parts SAML doesn't use"))
	);

	let one_transform = ASSERTION_SIGNED.replacen(
		"<ds:Transform Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"/>",
		"",
		1,
	);
	assert_ne!(one_transform, ASSERTION_SIGNED);
	assert_eq!(
		check(&one_transform, &rsa(), the_assertion),
		Err(Refused(
			"the transforms aren't the enveloped signature and exclusive canonicalisation"
		))
	);

	let inclusive = ASSERTION_SIGNED.replacen(
		"<ds:CanonicalizationMethod Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"/>",
		"<ds:CanonicalizationMethod Algorithm=\"http://www.w3.org/TR/2001/REC-xml-c14n-20010315\"/>",
		1,
	);
	assert_ne!(inclusive, ASSERTION_SIGNED);
	assert_eq!(
		check(&inclusive, &rsa(), the_assertion),
		Err(Refused("the signed info isn't exclusively canonicalised"))
	);

	let two = ASSERTION_SIGNED.replacen(
		"<ds:Signature ",
		"<ds:Signature xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\"><ds:SignedInfo/></ds:Signature><ds:Signature ",
		1,
	);
	assert_eq!(
		check(&two, &rsa(), the_assertion),
		Err(Refused("it has two signatures"))
	);
}

#[test]
fn an_element_holding_more_than_text_is_refused_as_text() {
	let document = parse("<a><b>one<c/>two</b><d>three</d><e/></a>").expect("parses");
	let [b, d, e] = document.root_element().children().collect::<Vec<_>>()[..] else {
		panic!("three children");
	};
	assert_eq!(
		text(b),
		Err(Refused("an element meant to hold only text holds more"))
	);
	assert_eq!(text(d), Ok("three"));
	assert_eq!(text(e), Ok(""));
}

#[test]
fn the_limits_hold() {
	let deep = format!("{}{}", "<a>".repeat(70), "</a>".repeat(70));
	assert_eq!(
		parse(&deep).err(),
		Some(Refused("the XML is nested too deeply"))
	);

	let wide = format!("<a>{}</a>", "<b/>".repeat(25_000));
	assert!(parse(&wide).is_err());

	assert!(parse("<?xml version=\"1.0\"?><a><?pi x?></a>").is_err());
}

#[test]
fn certificates_are_read_as_pem_or_bare_base64() {
	let bare: String = RSA_CERTIFICATE
		.lines()
		.filter(|line| !line.starts_with("-----"))
		.collect();
	assert_eq!(
		PublicKey::from_certificate(&bare),
		PublicKey::from_certificate(RSA_CERTIFICATE)
	);
	assert_eq!(
		PublicKey::from_certificate("not a certificate"),
		Err(Refused("the certificate isn't a base64 X.509 certificate"))
	);
}

proptest! {
	#![proptest_config(ProptestConfig::with_cases(512))]

	/// Whatever one changed byte does, a document that still checks out
	/// canonicalises to what was signed.
	#[test]
	fn a_changed_byte_never_changes_what_was_signed(at in 0..ASSERTION_SIGNED.len(), byte in any::<u8>()) {
		let mut bytes = ASSERTION_SIGNED.as_bytes().to_vec();
		bytes[at] = byte;

		if let Ok(changed) = std::str::from_utf8(&bytes)
			&& let Ok(document) = parse(changed)
			&& let Some(element) = document
				.root_element()
				.children()
				.find(|child| is(*child, SAML, "Assertion"))
			&& verify(changed, element, &rsa()).is_ok()
		{
			let original = parse(ASSERTION_SIGNED).expect("parses");
			let before = assertion(&original);
			prop_assert_eq!(
				canonicalize(changed, element, signature_of(element), &[]).expect("canonical"),
				canonicalize(ASSERTION_SIGNED, before, signature_of(before), &[]).expect("canonical")
			);
		}
	}

	/// Nothing panics, whatever the input.
	#[test]
	fn any_text_parses_or_is_refused(text in ".{0,400}") {
		if let Ok(document) = parse(&text) {
			let root = document.root_element();
			let _ = canonicalize(&text, root, None, &["xs"]);
			let _ = verify(&text, root, &rsa());
		}
	}
}
