//! XML signatures as SAML uses them, and nothing more: one enveloped
//! signature on the element the caller is about to read, found as that
//! element's child and naming it by its `ID`, canonicalised with exclusive
//! XML canonicalisation, digested with SHA-2, and signed with RSA or ECDSA
//! by a key the caller already trusts.
//!
//! SAML libraries are usually broken where two parts read the same document
//! differently: one parser checks the signature and another reads the
//! assertion, a comment splits a name in two, or a second element carries
//! the same `ID`. So the document is parsed once, here, with no DTD, no
//! comments and no processing instructions, and with every `ID` unique; the
//! caller reads its claims from the very node whose signature was checked.
//! Anything outside the subset (another transform, a SHA-1 digest, an
//! `Object`, a key carried in the document) is refused rather than
//! interpreted.
//!
//! References: [XML Signature](https://www.w3.org/TR/xmldsig-core1/),
//! [Exclusive XML Canonicalization](https://www.w3.org/TR/xml-exc-c14n/),
//! [Canonical XML](https://www.w3.org/TR/xml-c14n/) for the rules it
//! inherits, and [RFC 4051](https://www.rfc-editor.org/rfc/rfc4051) for the
//! ECDSA and SHA-2 identifiers.

use std::collections::HashSet;
use std::fmt::Write as _;

use base64::Engine as _;
use roxmltree::Document;
use roxmltree::Node;
use roxmltree::NodeType;
use roxmltree::ParsingOptions;

/// The XML signature namespace.
pub(crate) const DS: &str = "http://www.w3.org/2000/09/xmldsig#";
/// Exclusive canonicalisation without comments, and its namespace.
const EXC_C14N: &str = "http://www.w3.org/2001/10/xml-exc-c14n#";
const ENVELOPED: &str = "http://www.w3.org/2000/09/xmldsig#enveloped-signature";

/// The most nodes a document may have, so a huge one can't tie up the
/// server.
const MAX_NODES: u32 = 20_000;
/// The deepest an element may sit, so canonicalising can't run out of
/// stack.
const MAX_DEPTH: usize = 64;

/// Why a document or its signature was refused, in words for the log and
/// the error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Refused(pub(crate) &'static str);

impl std::fmt::Display for Refused {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(self.0)
	}
}

/// Parses `text` strictly: no DTD (so no entities beyond XML's own), no
/// comments, no processing instructions, at most [`MAX_NODES`] nodes
/// nested at most [`MAX_DEPTH`] deep, and no two elements sharing an `ID`
/// (or `Id`, or `id`), so a reference can name only one.
pub(crate) fn parse(text: &str) -> Result<Document<'_>, Refused> {
	let options = ParsingOptions {
		allow_dtd: false,
		nodes_limit: MAX_NODES,
		..ParsingOptions::default()
	};
	let document = Document::parse_with_options(text, options)
		.map_err(|_| Refused("the XML isn't well-formed, or has a DTD"))?;
	let mut ids = HashSet::new();

	for node in document.descendants() {
		match node.node_type() {
			NodeType::Comment => return Err(Refused("the XML has a comment")),
			NodeType::PI => return Err(Refused("the XML has a processing instruction")),
			NodeType::Element => {
				if node.ancestors().count() > MAX_DEPTH {
					return Err(Refused("the XML is nested too deeply"));
				}

				for attribute in node.attributes() {
					let id = attribute.namespace().is_none()
						&& matches!(attribute.name(), "ID" | "Id" | "id");

					if id && !ids.insert(attribute.value()) {
						return Err(Refused("two elements have the same ID"));
					}
				}
			}
			NodeType::Root | NodeType::Text => {}
		}
	}

	Ok(document)
}

/// A key that may sign: an identity provider's, from its certificate.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum PublicKey {
	/// An RSA key, as PKCS #1 `RSAPublicKey` DER.
	Rsa(Vec<u8>),
	/// An ECDSA key on P-256, as an uncompressed point.
	P256(Vec<u8>),
	/// An ECDSA key on P-384, as an uncompressed point.
	P384(Vec<u8>),
}

impl std::fmt::Debug for PublicKey {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(match self {
			Self::Rsa(_) => "PublicKey::Rsa",
			Self::P256(_) => "PublicKey::P256",
			Self::P384(_) => "PublicKey::P384",
		})
	}
}

const RSA_ENCRYPTION: &str = "1.2.840.113549.1.1.1";
const EC_PUBLIC_KEY: &str = "1.2.840.10045.2.1";
const P256: &str = "1.2.840.10045.3.1.7";
const P384: &str = "1.3.132.0.34";

impl PublicKey {
	/// The key in an X.509 certificate, given as PEM or as the base64 of its
	/// DER, as SAML metadata carries it. Its dates and issuer don't matter:
	/// the organization chose this key, as with a pinned key.
	pub(crate) fn from_certificate(text: &str) -> Result<Self, Refused> {
		Certificate::read(text).map(|certificate| certificate.key)
	}
}

/// An identity provider's certificate: its key, and what tells it apart
/// for whoever sets the connection up.
#[derive(Clone, Debug)]
pub(crate) struct Certificate {
	/// Its key.
	pub key: PublicKey,
	/// Its subject's distinguished name, such as `CN=acme.okta.com`.
	pub subject: String,
	/// The SHA-256 of its DER, as uppercase hex pairs joined by colons, as
	/// identity providers show it.
	pub sha256: String,
	/// When it expires. Signatures by its key still count afterwards, as
	/// with a pinned key, but it's a sign the provider rotates soon.
	pub expires_at: leptoskit_db::Timestamp,
}

impl Certificate {
	/// Reads a certificate, given as PEM or as the base64 of its DER, as
	/// SAML metadata carries it.
	pub(crate) fn read(text: &str) -> Result<Self, Refused> {
		use sha2::Digest as _;
		use x509_cert::der::Decode as _;

		let refused = || Refused("the certificate isn't a base64 X.509 certificate");
		let body: String = text
			.lines()
			.filter(|line| !line.trim_start().starts_with("-----"))
			.flat_map(str::split_ascii_whitespace)
			.collect();
		let der = base64::engine::general_purpose::STANDARD
			.decode(body)
			.map_err(|_| refused())?;
		let certificate = x509_cert::Certificate::from_der(&der).map_err(|_| refused())?;
		let key = PublicKey::from_info(&certificate.tbs_certificate.subject_public_key_info)?;
		let sha256 = sha2::Sha256::digest(&der)
			.iter()
			.map(|byte| format!("{byte:02X}"))
			.collect::<Vec<_>>()
			.join(":");
		let expires_at = certificate
			.tbs_certificate
			.validity
			.not_after
			.to_unix_duration();
		let expires_at = leptoskit_db::Timestamp::from_timestamp(
			i64::try_from(expires_at.as_secs()).map_err(|_| refused())?,
			0,
		)
		.ok_or_else(refused)?;

		Ok(Self {
			key,
			subject: certificate.tbs_certificate.subject.to_string(),
			sha256,
			expires_at,
		})
	}
}

impl PublicKey {
	/// The key a certificate holds: RSA, or ECDSA on P-256 or P-384.
	fn from_info(info: &x509_cert::spki::SubjectPublicKeyInfoOwned) -> Result<Self, Refused> {
		let refused = || Refused("the certificate isn't a base64 X.509 certificate");
		let key = info
			.subject_public_key
			.as_bytes()
			.ok_or_else(refused)?
			.to_vec();
		let unsupported =
			Refused("the certificate's key is neither RSA nor ECDSA on P-256 or P-384");

		match info.algorithm.oid.to_string().as_str() {
			RSA_ENCRYPTION => Ok(Self::Rsa(key)),
			EC_PUBLIC_KEY => {
				let curve = info
					.algorithm
					.parameters
					.as_ref()
					.and_then(|parameters| {
						parameters
							.decode_as::<x509_cert::der::asn1::ObjectIdentifier>()
							.ok()
					})
					.ok_or(unsupported)?;

				match curve.to_string().as_str() {
					P256 => Ok(Self::P256(key)),
					P384 => Ok(Self::P384(key)),
					_ => Err(unsupported),
				}
			}
			_ => Err(unsupported),
		}
	}

	/// Whether `signature` over `message` checks out with this key, for
	/// `method`, which must suit the key.
	fn verifies(&self, method: SignatureMethod, message: &[u8], signature: &[u8]) -> bool {
		use ring::signature;

		let (algorithm, key): (&dyn signature::VerificationAlgorithm, &[u8]) = match (method, self)
		{
			(SignatureMethod::RsaSha256, Self::Rsa(key)) => {
				(&signature::RSA_PKCS1_2048_8192_SHA256, key)
			}
			(SignatureMethod::RsaSha384, Self::Rsa(key)) => {
				(&signature::RSA_PKCS1_2048_8192_SHA384, key)
			}
			(SignatureMethod::RsaSha512, Self::Rsa(key)) => {
				(&signature::RSA_PKCS1_2048_8192_SHA512, key)
			}
			(SignatureMethod::EcdsaSha256, Self::P256(key)) => {
				(&signature::ECDSA_P256_SHA256_FIXED, key)
			}
			(SignatureMethod::EcdsaSha384, Self::P384(key)) => {
				(&signature::ECDSA_P384_SHA384_FIXED, key)
			}

			_ => return false,
		};

		signature::UnparsedPublicKey::new(algorithm, key)
			.verify(message, signature)
			.is_ok()
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SignatureMethod {
	RsaSha256,
	RsaSha384,
	RsaSha512,
	EcdsaSha256,
	EcdsaSha384,
}

impl SignatureMethod {
	fn from_uri(uri: &str) -> Result<Self, Refused> {
		match uri {
			"http://www.w3.org/2001/04/xmldsig-more#rsa-sha256" => Ok(Self::RsaSha256),
			"http://www.w3.org/2001/04/xmldsig-more#rsa-sha384" => Ok(Self::RsaSha384),
			"http://www.w3.org/2001/04/xmldsig-more#rsa-sha512" => Ok(Self::RsaSha512),
			"http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha256" => Ok(Self::EcdsaSha256),
			"http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha384" => Ok(Self::EcdsaSha384),
			_ => Err(Refused(
				"the signature method isn't RSA or ECDSA with SHA-256 or stronger",
			)),
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DigestMethod {
	Sha256,
	Sha384,
	Sha512,
}

impl DigestMethod {
	fn from_uri(uri: &str) -> Result<Self, Refused> {
		match uri {
			"http://www.w3.org/2001/04/xmlenc#sha256" => Ok(Self::Sha256),
			"http://www.w3.org/2001/04/xmldsig-more#sha384" => Ok(Self::Sha384),
			"http://www.w3.org/2001/04/xmlenc#sha512" => Ok(Self::Sha512),
			_ => Err(Refused("the digest isn't SHA-256 or stronger")),
		}
	}

	fn digest(self, bytes: &[u8]) -> Vec<u8> {
		use sha2::Digest as _;

		match self {
			Self::Sha256 => sha2::Sha256::digest(bytes).to_vec(),
			Self::Sha384 => sha2::Sha384::digest(bytes).to_vec(),
			Self::Sha512 => sha2::Sha512::digest(bytes).to_vec(),
		}
	}
}

/// Checks the enveloped signature on `element`, a node of the document
/// `source` parsed into with [`parse`], against `keys`. The signature must
/// be a child of `element` and reference it by its `ID`, so it can't vouch
/// for another element that the caller then reads.
pub(crate) fn verify(
	source: &str,
	element: Node<'_, '_>,
	keys: &[PublicKey],
) -> Result<(), Refused> {
	let id = element
		.attribute("ID")
		.ok_or(Refused("the signed element has no ID"))?;
	let mut signatures = element
		.children()
		.filter(|child| is(*child, DS, "Signature"));
	let signature = signatures.next().ok_or(Refused("it isn't signed"))?;

	if signatures.next().is_some() {
		return Err(Refused("it has two signatures"));
	}

	let (signed_info, signature_value) = match elements(signature)?.as_slice() {
		[signed_info, value, rest @ ..]
			if is(*signed_info, DS, "SignedInfo")
				&& is(*value, DS, "SignatureValue")
				&& matches!(rest, [] | [_])
				&& rest.iter().all(|key_info| is(*key_info, DS, "KeyInfo")) =>
		{
			(*signed_info, *value)
		}
		// An `Object` could hold another copy of what's signed.
		_ => return Err(Refused("the signature has parts SAML doesn't use")),
	};

	let [canonicalization, method, reference] = elements(signed_info)?[..] else {
		return Err(Refused("the signed info isn't one reference"));
	};

	if !is(canonicalization, DS, "CanonicalizationMethod")
		|| canonicalization.attribute("Algorithm") != Some(EXC_C14N)
	{
		return Err(Refused("the signed info isn't exclusively canonicalised"));
	}

	let signed_info_prefixes = inclusive_prefixes(canonicalization)?;

	if !is(method, DS, "SignatureMethod") || !elements(method)?.is_empty() {
		return Err(Refused("the signature method isn't one SAML uses"));
	}

	let method = SignatureMethod::from_uri(method.attribute("Algorithm").unwrap_or_default())?;

	if !is(reference, DS, "Reference")
		|| reference
			.attribute("URI")
			.and_then(|uri| uri.strip_prefix('#'))
			!= Some(id)
	{
		return Err(Refused(
			"the signature doesn't reference the element it's on",
		));
	}

	let [transforms, digest_method, digest_value] = elements(reference)?[..] else {
		return Err(Refused("the reference has parts SAML doesn't use"));
	};

	if !is(transforms, DS, "Transforms")
		|| !is(digest_method, DS, "DigestMethod")
		|| !is(digest_value, DS, "DigestValue")
		|| !elements(digest_method)?.is_empty()
	{
		return Err(Refused("the reference has parts SAML doesn't use"));
	}

	let [enveloped, canonical] = elements(transforms)?[..] else {
		return Err(Refused(
			"the transforms aren't the enveloped signature and exclusive canonicalisation",
		));
	};

	if !is(enveloped, DS, "Transform")
		|| enveloped.attribute("Algorithm") != Some(ENVELOPED)
		|| !elements(enveloped)?.is_empty()
		|| !is(canonical, DS, "Transform")
		|| canonical.attribute("Algorithm") != Some(EXC_C14N)
	{
		return Err(Refused(
			"the transforms aren't the enveloped signature and exclusive canonicalisation",
		));
	}

	let reference_prefixes = inclusive_prefixes(canonical)?;
	let digest = DigestMethod::from_uri(digest_method.attribute("Algorithm").unwrap_or_default())?;
	let expected = base64_text(digest_value)?;
	let canonical = canonicalize(source, element, Some(signature), &reference_prefixes)?;

	if digest.digest(canonical.as_bytes()) != expected {
		return Err(Refused("the signed element was changed"));
	}

	let signature_bytes = base64_text(signature_value)?;
	let signed = canonicalize(source, signed_info, None, &signed_info_prefixes)?;

	if keys
		.iter()
		.any(|key| key.verifies(method, signed.as_bytes(), &signature_bytes))
	{
		Ok(())
	} else {
		Err(Refused("the signature isn't the identity provider's"))
	}
}

/// Whether `node` is the element `name` in `namespace`.
pub(crate) fn is(node: Node<'_, '_>, namespace: &str, name: &str) -> bool {
	node.is_element()
		&& node.tag_name().namespace() == Some(namespace)
		&& node.tag_name().name() == name
}

/// `node`'s child elements, refusing any text between them but whitespace.
fn elements<'a, 'input>(node: Node<'a, 'input>) -> Result<Vec<Node<'a, 'input>>, Refused> {
	let mut children = Vec::new();

	for child in node.children() {
		if child.is_element() {
			children.push(child);
		} else if child
			.text()
			.is_some_and(|text| !text.trim_ascii().is_empty())
		{
			return Err(Refused("the signature has text where SAML has none"));
		}
	}

	Ok(children)
}

/// The text of `node`, which must have nothing else in it, such as an
/// element that would split it.
pub(crate) fn text<'a>(node: Node<'a, '_>) -> Result<&'a str, Refused> {
	let mut children = node.children();

	match (children.next(), children.next()) {
		(None, _) => Ok(""),

		(Some(child), None) if child.is_text() => Ok(child.text().unwrap_or_default()),
		_ => Err(Refused("an element meant to hold only text holds more")),
	}
}

/// The bytes in `node`'s base64 text, which may be wrapped.
fn base64_text(node: Node<'_, '_>) -> Result<Vec<u8>, Refused> {
	let compact: String = text(node)?.split_ascii_whitespace().collect();

	base64::engine::general_purpose::STANDARD
		.decode(compact)
		.map_err(|_| Refused("a signature value isn't base64"))
}

/// The prefixes an `InclusiveNamespaces` child of `method` lists, which
/// exclusive canonicalisation treats as inclusive canonicalisation would.
/// `#default` isn't supported: no identity provider sends it, and
/// implementations disagree on it.
fn inclusive_prefixes<'a>(method: Node<'a, '_>) -> Result<Vec<&'a str>, Refused> {
	match elements(method)?.as_slice() {
		[] => Ok(Vec::new()),

		[list] if is(*list, EXC_C14N, "InclusiveNamespaces") && elements(*list)?.is_empty() => {
			let prefixes: Vec<&str> = list
				.attribute("PrefixList")
				.unwrap_or_default()
				.split_ascii_whitespace()
				.collect();

			if prefixes.contains(&"#default") {
				Err(Refused("an inclusive namespace list names #default"))
			} else {
				Ok(prefixes)
			}
		}

		_ => Err(Refused(
			"a canonicalisation method has parts SAML doesn't use",
		)),
	}
}

/// The exclusive canonical form, without comments, of `apex` and what's in
/// it but `leave_out` (the enveloped signature), with `prefixes` treated as
/// inclusive canonicalisation would. `source` is the text the document was
/// parsed from: the prefixes elements and attributes were written with are
/// read from it.
pub(crate) fn canonicalize(
	source: &str,
	apex: Node<'_, '_>,
	leave_out: Option<Node<'_, '_>>,
	prefixes: &[&str],
) -> Result<String, Refused> {
	let mut canonical = Canonical {
		source,
		leave_out: leave_out.map(|node| node.id()),
		prefixes,
		out: String::new(),
	};
	canonical.element(apex, &[], 0)?;
	Ok(canonical.out)
}

struct Canonical<'s> {
	source: &'s str,
	leave_out: Option<roxmltree::NodeId>,
	prefixes: &'s [&'s str],
	out: String,
}

impl Canonical<'_> {
	/// Writes `node`. `rendered` holds the namespace declarations its output
	/// ancestors wrote, latest last.
	fn element(
		&mut self,
		node: Node<'_, '_>,
		rendered: &[(String, String)],
		depth: usize,
	) -> Result<(), Refused> {
		if depth > MAX_DEPTH {
			return Err(Refused("the XML is nested too deeply"));
		}

		let name = element_name(self.source, node)?;
		let mut used = vec![prefix(name)];
		let mut attributes = Vec::new();

		for attribute in node.attributes() {
			let qualified = attribute_name(self.source, &attribute)?;

			if qualified.contains(':') {
				used.push(prefix(qualified));
			}

			attributes.push((
				attribute.namespace().unwrap_or_default(),
				attribute.name(),
				qualified,
				attribute.value(),
			));
		}

		// The listed prefixes are written wherever they're in scope and an
		// output ancestor hasn't written them already, as inclusive
		// canonicalisation would.
		used.extend(
			self.prefixes
				.iter()
				.copied()
				.filter(|listed| node.lookup_namespace_uri(Some(listed)).is_some()),
		);
		used.retain(|used| *used != "xml");
		used.sort_unstable();
		used.dedup();

		let mut declared = rendered.to_vec();
		let mut namespaces = Vec::new();

		for prefix in used {
			let uri = if prefix.is_empty() {
				node.lookup_namespace_uri(None).unwrap_or_default()
			} else {
				node.lookup_namespace_uri(Some(prefix))
					.ok_or(Refused("a prefix has no namespace"))?
			};

			let before = declared
				.iter()
				.rev()
				.find(|(declared, _)| declared == prefix)
				.map(|(_, uri)| uri.as_str());
			// No default namespace written yet is the same as an empty one.
			let written = if prefix.is_empty() {
				before.unwrap_or_default() != uri
			} else {
				before != Some(uri)
			};

			if written {
				namespaces.push((prefix, uri));
				declared.push((prefix.to_owned(), uri.to_owned()));
			}
		}

		attributes.sort_unstable_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
		self.out.push('<');
		self.out.push_str(name);

		for (prefix, uri) in namespaces {
			if prefix.is_empty() {
				self.out.push_str(" xmlns=\"");
			} else {
				let _ = write!(self.out, " xmlns:{prefix}=\"");
			}

			escape_attribute(&mut self.out, uri);
			self.out.push('"');
		}

		for (_, _, qualified, value) in attributes {
			let _ = write!(self.out, " {qualified}=\"");
			escape_attribute(&mut self.out, value);
			self.out.push('"');
		}

		self.out.push('>');

		for child in node.children() {
			match child.node_type() {
				NodeType::Element if Some(child.id()) != self.leave_out => {
					self.element(child, &declared, depth + 1)?;
				}

				NodeType::Text => escape_text(&mut self.out, child.text().unwrap_or_default()),
				NodeType::PI => {
					if let Some(pi) = child.pi() {
						self.out.push_str("<?");
						self.out.push_str(pi.target);

						if let Some(value) = pi.value.filter(|value| !value.is_empty()) {
							self.out.push(' ');
							self.out.push_str(value);
						}

						self.out.push_str("?>");
					}
				}
				NodeType::Element | NodeType::Comment | NodeType::Root => {}
			}
		}

		let _ = write!(self.out, "</{name}>");
		Ok(())
	}
}

/// The prefix of a qualified name, or `""` for none.
fn prefix(qualified: &str) -> &str {
	qualified.split_once(':').map_or("", |(prefix, _)| prefix)
}

/// The name `node` was written with, prefix and all, from the source:
/// the parsed tree keeps only namespaces.
fn element_name<'s>(source: &'s str, node: Node<'_, '_>) -> Result<&'s str, Refused> {
	let refused = || Refused("an element's name couldn't be read");
	let tag = source.get(node.range().start + 1..).ok_or_else(refused)?;
	let end = tag
		.find([' ', '\t', '\r', '\n', '>', '/'])
		.ok_or_else(refused)?;
	let name = &tag[..end];

	if name.rsplit(':').next() == Some(node.tag_name().name()) {
		Ok(name)
	} else {
		Err(refused())
	}
}

/// The name `attribute` was written with, prefix and all.
fn attribute_name<'s>(
	source: &'s str,
	attribute: &roxmltree::Attribute<'_, '_>,
) -> Result<&'s str, Refused> {
	source
		.get(attribute.range_qname())
		.filter(|name| name.rsplit(':').next() == Some(attribute.name()))
		.ok_or(Refused("an attribute's name couldn't be read"))
}

/// Text as canonical XML writes it.
fn escape_text(out: &mut String, text: &str) {
	for c in text.chars() {
		match c {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			'\r' => out.push_str("&#xD;"),
			c => out.push(c),
		}
	}
}

/// An attribute's value as canonical XML writes it.
fn escape_attribute(out: &mut String, value: &str) {
	for c in value.chars() {
		match c {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'"' => out.push_str("&quot;"),
			'\t' => out.push_str("&#x9;"),
			'\n' => out.push_str("&#xA;"),
			'\r' => out.push_str("&#xD;"),
			c => out.push(c),
		}
	}
}

#[cfg(test)]
mod tests;
