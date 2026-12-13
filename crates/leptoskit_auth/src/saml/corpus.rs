//! The response checks against responses real identity providers sent, and
//! against attacks made from them.
//!
//! `tests/data/saml/corpus/` holds responses from Google Workspace, Microsoft
//! Entra ID's wire format, ADFS, Okta, `PingFederate`, Auth0, Oracle Access
//! Manager, `OneLogin` and Secureworks, and the responses of Okta's SAML
//! security test tool, as other open-source service providers published
//! them for their own tests (its `README.md` says where each came from).
//! `cases.json` says what each must come to: an assertion that says who
//! signed in, or a refusal and why. Its attacks are made at test time from
//! those responses, by cutting and pasting the exact bytes, so a signed part
//! stays byte for byte what the identity provider signed: comments inside
//! the signed name, and each of the signature wrapping permutations.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;

use super::*;

mod mutations;

/// The corpus's manifest.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Corpus {
	cases: Vec<Case>,
	attacks: Vec<Attack>,
	metadata: Vec<Metadata>,
}

/// An identity provider's metadata, as its admin pages offer it, and what
/// reading it must come to.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
	/// Its file, under `metadata/`.
	file: String,
	#[serde(flatten)]
	outcome: MetadataOutcome,
}

/// What reading metadata must come to.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum MetadataOutcome {
	/// It's read, and names this provider, and where and how it takes
	/// sign-in requests.
	Read {
		entity_id: String,
		sso_url: String,
		binding: crate::SamlBinding,
	},
	/// It's refused, with a reason that says this.
	Refused(String),
}

/// A response as an identity provider sent it, and what it must come to.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
	/// Its file, `responses/<name>.xml`.
	name: String,
	/// Who sent it, and where it was published.
	#[allow(dead_code, reason = "for whoever reads the manifest")]
	source: String,
	/// The identity provider's metadata (`.xml`) or certificates (`.pem`).
	keys: String,
	issuer: String,
	audience: String,
	recipient: String,
	/// The sign-in the response must answer.
	request: String,
	/// When it's checked, as RFC 3339.
	now: String,
	#[serde(flatten)]
	outcome: Outcome,
}

/// What a response must come to.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
	/// It's accepted, and says this.
	Accepted(Accepted),
	/// It's refused, with a reason that says this.
	Refused(String),
}

/// What an accepted response says about who signed in.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Accepted {
	name_id: String,
	email: Option<String>,
	/// Some of its attributes, which must be there with these values.
	#[serde(default)]
	attributes: BTreeMap<String, Vec<String>>,
}

/// An attack made from a case's response.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attack {
	name: String,
	/// The case whose response it starts from, and whose settings check it.
	on: String,
	/// How it's made.
	make: Make,
	/// What its refusal must say.
	refused: String,
}

/// How an attack is made from a response.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
enum Make {
	/// Replaces the first `find` with `with`.
	Replace { find: String, with: String },
	/// One of the signature wrapping permutations.
	Wrap { permutation: u8 },
}

fn corpus_dir() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/saml/corpus")
}

fn read(path: &str) -> String {
	std::fs::read_to_string(corpus_dir().join(path))
		.unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn corpus() -> Corpus {
	serde_json::from_str(&read("cases.json")).expect("cases.json")
}

fn at(text: &str) -> Timestamp {
	chrono::DateTime::parse_from_rfc3339(text)
		.unwrap_or_else(|error| panic!("{text}: {error}"))
		.with_timezone(&chrono::Utc)
}

/// The identity provider's keys, from its certificates or its metadata's
/// signing certificates. Metadata is read for its keys alone here:
/// [`real_metadata_reads_as_the_corpus_says`] checks how the app reads the
/// rest.
fn keys(path: &str) -> Vec<PublicKey> {
	let text = read(path);
	let certificates = if Path::new(path)
		.extension()
		.is_some_and(|extension| extension.eq_ignore_ascii_case("xml"))
	{
		let document = roxmltree::Document::parse(&text).expect("the metadata parses");
		document
			.descendants()
			.filter(|node| xmldsig::is(*node, METADATA, "KeyDescriptor"))
			.filter(|key| {
				key.attribute("use")
					.is_none_or(|purpose| purpose == "signing")
			})
			.flat_map(|key| key.descendants())
			.filter(|node| xmldsig::is(*node, xmldsig::DS, "X509Certificate"))
			.flat_map(|certificate| split_certificates(certificate.text().unwrap_or_default()))
			.collect()
	} else {
		split_certificates(&text)
	};

	certificates
		.iter()
		.map(|certificate| {
			PublicKey::from_certificate(certificate)
				.unwrap_or_else(|refused| panic!("{path}: {refused}"))
		})
		.collect()
}

fn check(case: &Case, xml: &str) -> Result<Assertion, Refused> {
	let expected = Expected {
		issuer: &case.issuer,
		audience: &case.audience,
		recipient: &case.recipient,
		request_id: &case.request,
		now: at(&case.now),
		max_age: None,
	};

	check_response(xml, &keys(&case.keys), &expected)
}

/// Whether `outcome` is what `wanted` says, and if not, why.
fn compare(result: &Result<Assertion, Refused>, wanted: &Outcome) -> Result<(), String> {
	match (result, wanted) {
		(Ok(assertion), Outcome::Accepted(accepted)) => {
			if assertion.name_id != accepted.name_id {
				return Err(format!("signed in {:?}", assertion.name_id));
			}

			if assertion.email() != accepted.email {
				return Err(format!("with the address {:?}", assertion.email()));
			}

			for (name, values) in &accepted.attributes {
				if assertion.attributes.get(name) != Some(values) {
					return Err(format!(
						"with {name} = {:?}",
						assertion.attributes.get(name)
					));
				}
			}

			Ok(())
		}

		(Err(refused), Outcome::Refused(reason)) if refused.0.contains(reason.as_str()) => Ok(()),
		(Err(refused), _) => Err(format!("refused: {refused}")),
		(Ok(assertion), Outcome::Refused(_)) => {
			Err(format!("accepted, signing in {:?}", assertion.name_id))
		}
	}
}

#[test]
fn real_identity_providers_responses_come_to_what_the_corpus_says() {
	let corpus = corpus();
	let mut wrong = Vec::new();

	for case in &corpus.cases {
		let xml = read(&format!("responses/{}.xml", case.name));

		if let Err(why) = compare(&check(case, &xml), &case.outcome) {
			wrong.push(format!("{}: {why}", case.name));
		}
	}

	assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn real_metadata_reads_as_the_corpus_says() {
	let mut wrong = Vec::new();

	for metadata in corpus().metadata {
		let read = read_metadata(&read(&format!("metadata/{}", metadata.file)));

		let right = match (&read, &metadata.outcome) {
			(
				Ok(read),
				MetadataOutcome::Read {
					entity_id,
					sso_url,
					binding,
				},
			) => {
				read.entity_id == *entity_id && read.sso_url == *sso_url && read.binding == *binding
			}
			(Err(refused), MetadataOutcome::Refused(reason)) => refused.0.contains(reason.as_str()),
			_ => false,
		};

		if !right {
			wrong.push(format!("{}: {read:?}", metadata.file));
		}
	}

	assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn attacks_made_from_real_responses_are_refused() {
	let corpus = corpus();
	let mut wrong = Vec::new();

	for attack in &corpus.attacks {
		let case = corpus
			.cases
			.iter()
			.find(|case| case.name == attack.on)
			.unwrap_or_else(|| panic!("{}: no case {}", attack.name, attack.on));
		let original = read(&format!("responses/{}.xml", case.name));

		let xml = match &attack.make {
			Make::Replace { find, with } => {
				assert!(
					original.contains(find.as_str()),
					"{}: no {find:?}",
					attack.name
				);
				original.replacen(find.as_str(), with, 1)
			}
			Make::Wrap { permutation } => wrap(&original, *permutation),
		};

		let refused = Outcome::Refused(attack.refused.clone());

		if let Err(why) = compare(&check(case, &xml), &refused) {
			wrong.push(format!("{}: {why}", attack.name));
		}
	}

	assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A response's parts, by byte range in its text.
struct Pieces<'a> {
	xml: &'a str,
	/// The response's own start tag, `<samlp:Response …>`.
	response_open: std::ops::Range<usize>,
	/// Its end tag.
	response_close: std::ops::Range<usize>,
	/// Its own signature, if it has one.
	response_signature: Option<std::ops::Range<usize>>,
	/// The assertion.
	assertion: std::ops::Range<usize>,
	/// The assertion's signature, if it has one.
	assertion_signature: Option<std::ops::Range<usize>>,
	/// The assertion's subject's name, the text inside `NameID`.
	name_id: std::ops::Range<usize>,
}

impl<'a> Pieces<'a> {
	fn of(xml: &'a str) -> Self {
		let document = roxmltree::Document::parse(xml).expect("the response parses");
		let response = document.root_element();
		let signature_of = |node: Node<'_, '_>| {
			node.children()
				.find(|child| xmldsig::is(*child, xmldsig::DS, "Signature"))
				.map(|signature| signature.range())
		};
		let assertion = response
			.children()
			.find(|child| xmldsig::is(*child, ASSERTION, "Assertion"))
			.expect("an assertion");
		let name_id = assertion
			.descendants()
			.find(|node| xmldsig::is(*node, ASSERTION, "NameID"))
			.and_then(|name| name.first_child())
			.expect("a name");
		let open = |node: Node<'_, '_>| {
			let start = node.range().start;
			let end = start + xml[start..].find('>').expect("a start tag") + 1;
			start..end
		};
		let close = |node: Node<'_, '_>| {
			let end = node.range().end;
			let start = xml[..end].rfind("</").expect("an end tag");
			start..end
		};

		Self {
			xml,
			response_open: open(response),
			response_close: close(response),
			response_signature: signature_of(response),
			assertion: assertion.range(),
			assertion_signature: signature_of(assertion),
			name_id: name_id.range(),
		}
	}

	fn text(&self, range: &std::ops::Range<usize>) -> &'a str {
		&self.xml[range.clone()]
	}

	/// The assertion as an attacker would have it say: someone else's name,
	/// and a new ID, with the original's signature left in, or taken out.
	fn evil_assertion(&self, keep_signature: bool) -> String {
		let mut evil = String::new();
		let assertion = self.assertion.clone();
		let mut at = assertion.start;
		let mut cuts = vec![self.name_id.clone()];

		if !keep_signature {
			cuts.extend(self.assertion_signature.clone());
		}

		cuts.sort_by_key(|cut| cut.start);

		for cut in cuts {
			evil.push_str(&self.xml[at..cut.start]);

			if cut == self.name_id {
				evil.push_str("attacker@evil.example");
			}

			at = cut.end;
		}

		evil.push_str(&self.xml[at..assertion.end]);
		rename_id(&evil, "_evil-assertion")
	}

	/// The response as an attacker would have it say, with its signature
	/// left out.
	fn evil_response(&self, inner: &str) -> String {
		rename_id(
			&format!(
				"{}{inner}{}",
				self.text(&self.response_open),
				self.text(&self.response_close)
			),
			"_evil-response",
		)
	}
}

/// `element` with the `ID` of its start tag changed to `id`.
fn rename_id(element: &str, id: &str) -> String {
	let tag_end = element.find('>').expect("a start tag");
	let tag = &element[..tag_end];
	let start = tag.find(" ID=\"").expect("an ID") + 5;
	let end = start + tag[start..].find('"').expect("the ID's end");
	format!("{}{id}{}", &element[..start], &element[end..])
}

/// The signature wrapping permutations, as SAML Raider names them
/// (`https://github.com/CompassSecurity/SAMLRaider`), after "On Breaking
/// SAML: Be Whoever You Want to Be" (Somorovsky et al., 2012). Each keeps
/// the signed element byte for byte, and moves it where a checker that
/// finds signatures and claims separately would verify one and read the
/// other.
fn wrap(xml: &str, permutation: u8) -> String {
	let pieces = Pieces::of(xml);
	let inner = |from: usize, to: usize| &xml[from..to];
	let response_body = inner(pieces.response_open.end, pieces.response_close.start);
	let original_response = &xml[pieces.response_open.start..pieces.response_close.end];
	let original_assertion = pieces.text(&pieces.assertion);
	let without = |body: &str, part: &str, with: &str| body.replacen(part, with, 1);

	match permutation {
		// The response's signature: an evil response whose signature holds
		// the original, signed response.
		1 | 2 => {
			let signature = pieces
				.response_signature
				.clone()
				.expect("XSW1 and 2 need a signed response");
			let signature = pieces.text(&signature);
			let evil_body = without(
				&without(response_body, signature, ""),
				original_assertion,
				&pieces.evil_assertion(true),
			);
			let wrapped_signature = if permutation == 1 {
				// The original response inside the signature.
				let close = signature.rfind("</").expect("the signature's end tag");
				format!(
					"{}{original_response}{}",
					&signature[..close],
					&signature[close..]
				)
			} else {
				// The original response before the signature.
				format!("{original_response}{signature}")
			};

			pieces.evil_response(&format!("{wrapped_signature}{evil_body}"))
		}
		// The assertion's signature from here on.
		3 => without(
			original_response,
			original_assertion,
			&format!("{}{original_assertion}", pieces.evil_assertion(false)),
		),
		4 => {
			// The original assertion inside the evil one.
			let evil = pieces.evil_assertion(false);
			let close = evil.rfind("</").expect("the assertion's end tag");
			without(
				original_response,
				original_assertion,
				&format!("{}{original_assertion}{}", &evil[..close], &evil[close..]),
			)
		}
		5 => {
			// The evil assertion keeps the signature; the original, unsigned,
			// goes after it.
			let signature = pieces
				.assertion_signature
				.clone()
				.expect("XSW5 needs a signed assertion");
			let unsigned = without(original_assertion, pieces.text(&signature), "");
			without(
				original_response,
				original_assertion,
				&format!("{}{unsigned}", pieces.evil_assertion(true)),
			)
		}
		6 => {
			// The original assertion inside the signature the evil one kept.
			let signature = pieces
				.assertion_signature
				.clone()
				.expect("XSW6 needs a signed assertion");
			let signature_text = pieces.text(&signature);
			let close = signature_text.rfind("</").expect("the signature's end tag");
			let wrapped = format!(
				"{}{original_assertion}{}",
				&signature_text[..close],
				&signature_text[close..]
			);
			let evil = without(&pieces.evil_assertion(true), signature_text, &wrapped);
			without(original_response, original_assertion, &evil)
		}
		7 => {
			// The original assertion in an extension, the evil one where it
			// was.
			let extensions = format!(
				"<samlp:Extensions xmlns:samlp=\"{PROTOCOL}\">{original_assertion}</samlp:Extensions>"
			);
			without(
				original_response,
				original_assertion,
				&format!("{extensions}{}", pieces.evil_assertion(false)),
			)
		}
		8 => {
			// The original assertion, unsigned, in an `Object` inside the
			// signature the evil one kept.
			let signature = pieces
				.assertion_signature
				.clone()
				.expect("XSW8 needs a signed assertion");
			let signature_text = pieces.text(&signature);
			let unsigned = without(original_assertion, signature_text, "");
			let close = signature_text.rfind("</").expect("the signature's end tag");
			let wrapped = format!(
				"{}<ds:Object xmlns:ds=\"{}\">{unsigned}</ds:Object>{}",
				&signature_text[..close],
				xmldsig::DS,
				&signature_text[close..]
			);
			let evil = without(&pieces.evil_assertion(true), signature_text, &wrapped);
			without(original_response, original_assertion, &evil)
		}
		other => panic!("no permutation {other}"),
	}
}

/// Prints what every case and attack comes to, for writing `cases.json`:
/// `cargo test -p leptoskit_auth --features saml --lib -- saml::corpus::record --ignored --nocapture`.
#[test]
#[ignore = "prints the corpus's outcomes"]
fn record() {
	let corpus = corpus();

	for case in &corpus.cases {
		let xml = read(&format!("responses/{}.xml", case.name));

		match check(case, &xml) {
			Ok(assertion) => println!(
				"{}: accepted {:?} email {:?} attributes {:?}",
				case.name,
				assertion.name_id,
				assertion.email(),
				assertion.attributes
			),
			Err(refused) => println!("{}: refused {refused}", case.name),
		}
	}

	for attack in &corpus.attacks {
		let case = corpus
			.cases
			.iter()
			.find(|case| case.name == attack.on)
			.expect("its case");
		let original = read(&format!("responses/{}.xml", case.name));

		let xml = match &attack.make {
			Make::Replace { find, with } => original.replacen(find.as_str(), with, 1),
			Make::Wrap { permutation } => wrap(&original, *permutation),
		};

		match check(case, &xml) {
			Ok(assertion) => println!("ATTACK {}: ACCEPTED {:?}", attack.name, assertion.name_id),
			Err(refused) => println!("attack {}: refused {refused}", attack.name),
		}
	}
}
