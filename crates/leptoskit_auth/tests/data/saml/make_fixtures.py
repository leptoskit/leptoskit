"""Makes the SAML and XML signature fixtures that leptoskit_auth's tests read.

They are made with libxml2's exclusive canonicalisation (through lxml) and
the `cryptography` package, which share no code with the Rust checks, so a
mistake in one shows up as a disagreement with the other.

    python3 -I make_fixtures.py

writes `c14n.json`, two IdP certificates, and signed responses beside this
file, and the RSA certificate's private key, `test-only-idp-rsa-key.pem`,
which the Rust tests sign responses of their own with. The keys are made
afresh, so the files change on every run; only rerun it to add a case.
"""

import base64
import copy
import datetime
import hashlib
import json
import pathlib
import random

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec, padding, rsa, utils
from cryptography.x509.oid import NameOID
from lxml import etree

HERE = pathlib.Path(__file__).parent
DS = "http://www.w3.org/2000/09/xmldsig#"
EXC = "http://www.w3.org/2001/10/xml-exc-c14n#"
SAMLP = "urn:oasis:names:tc:SAML:2.0:protocol"
SAML = "urn:oasis:names:tc:SAML:2.0:assertion"


def c14n(element, prefixes=()):
    return etree.tostring(
        element,
        method="c14n",
        exclusive=True,
        with_comments=False,
        inclusive_ns_prefixes=list(prefixes) or None,
    )


# Canonical forms of subtrees, each picked by its `ID`.
C14N_CASES = [
    ("ancestor namespaces", '<a xmlns:x="urn:x" xmlns:y="urn:y"><x:b ID="t" y:c="1"><x:d/></x:b></a>', []),
    ("unused namespaces dropped", '<a xmlns:x="urn:x" xmlns:z="urn:z"><b ID="t" xmlns:q="urn:q"><x:c/></b></a>', []),
    ("default namespace", '<a xmlns="urn:d"><b ID="t"><c/></b></a>', []),
    ("default undeclared under a default", '<a xmlns="urn:d"><b ID="t"><c xmlns=""><e/></c></b></a>', []),
    ("no default at the apex", '<a xmlns="urn:d"><b xmlns="" ID="t"><c/></b></a>', []),
    ("attributes sorted", '<a xmlns:z="urn:a" xmlns:b="urn:b"><e ID="t" z:k="1" b:k="2" y="3" x="4" z:a="5"/></a>', []),
    ("escaping", '<a><e ID="t" v="&amp;&lt;&gt;&quot;&#9;&#10;&#13;\'">&amp;&lt;&gt;"\'&#13;&#9;</e></a>', []),
    ("cdata", '<a><e ID="t"><![CDATA[<x> & y]]>z</e></a>', []),
    ("whitespace kept", '<a><e ID="t">\n  <f> a </f>\n\t<g/>\n</e></a>', []),
    ("redeclared prefix", '<a xmlns:p="urn:one"><p:e ID="t"><p:f xmlns:p="urn:two"><p:g/></p:f></p:e></a>', []),
    ("same prefix again", '<a xmlns:p="urn:one"><p:e ID="t"><p:f xmlns:p="urn:one"/></p:e></a>', []),
    ("two prefixes one uri", '<a xmlns:p="urn:one" xmlns:q="urn:one"><p:e ID="t" q:k="1"/></a>', []),
    ("xml attributes", '<a xml:lang="en"><e ID="t" xml:space="preserve"> x </e></a>', []),
    ("prefix list", '<a xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><e ID="t"><v xsi:type="xs:string">x</v></e></a>', ["xs"]),
    ("prefix list unused", '<a xmlns:xs="urn:xs"><e ID="t"/></a>', ["xs", "nope"]),
    ("prefix list below", '<a><e ID="t"><f xmlns:xs="urn:xs"><g/></f></e></a>', ["xs"]),
    ("text and markup", '<a><e ID="t">one<b>two</b>three<c/>four</e></a>', []),
    ("unicode", '<a><e ID="t" n="é😀">ünï ✓ &#x1F600;</e></a>', []),
    ("namespaced attribute only", '<a xmlns:x="urn:x"><e ID="t" x:k="v"/></a>', []),
    ("default and prefixed", '<a xmlns="urn:d" xmlns:p="urn:d"><p:e ID="t"><f/></p:e></a>', []),
    ("literal whitespace in attributes", '<a><e ID="t" v="a\tb\nc\r\nd"/></a>', []),
    ("line ends in text", '<a><e ID="t">one\r\ntwo\rthree\n</e></a>', []),
    ("entities in names' values", '<a><e ID="t" v="&#x41;&#66;">&#x43;&apos;&quot;</e></a>', []),
]


def random_cases(count, seed=1305):
    """Small documents with namespaces declared, redeclared and undeclared
    at random, prefixed attributes, and text that needs escaping: canonical
    forms from libxml2 that a hand-picked case might miss."""
    rng = random.Random(seed)
    uris = ["urn:one", "urn:two", "urn:three", "http://www.w3.org/2001/XMLSchema"]
    prefixes = ["a", "b", "xs"]
    names = ["e", "f", "g", "k"]
    chars = ["x", "y", " ", "&", "<", ">", '"', "'", "\t", "\n", "\r", "é", "😀"]

    def text(attribute):
        value = "".join(rng.choice(chars) for _ in range(rng.randint(0, 6)))
        escapes = {"&": "&amp;", "<": "&lt;", ">": "&gt;", "\r": "&#13;"}
        if attribute:
            escapes.update({'"': "&quot;", "\t": "&#9;", "\n": "&#10;"})
        return "".join(escapes.get(c, c) for c in value)

    def element(scope, depth, counter):
        declarations = {}
        if rng.random() < 0.3:
            declarations[""] = rng.choice(uris + [""])
        prefix = rng.choice(["", ""] + prefixes)
        for p in [prefix] + [rng.choice(prefixes) for _ in range(rng.randint(0, 2))]:
            if p and (p not in scope or rng.random() < 0.2):
                declarations[p] = rng.choice(uris)
        inner = {**scope, **declarations}
        attributes, seen = [], set()
        for _ in range(rng.randint(0, 3)):
            p = rng.choice(["", ""] + [p for p in prefixes if p in inner])
            name = rng.choice(names)
            key = (inner.get(p, "") if p else "", name)
            if key in seen:
                continue
            seen.add(key)
            attributes.append(f'{p + ":" if p else ""}{name}="{text(True)}"')
        counter[0] += 1
        attributes.append(f'n="{counter[0]}"')
        tag = f"{prefix + ':' if prefix else ''}{rng.choice(names)}"
        declared = [f'xmlns{":" + p if p else ""}="{u}"' for p, u in declarations.items()]
        children = []
        if depth < 3:
            for _ in range(rng.randint(0, 3)):
                if rng.random() < 0.5:
                    children.append(text(False))
                else:
                    children.append(element(inner, depth + 1, counter))
        return f"<{tag} {' '.join(declared + attributes)}>{''.join(children)}</{tag}>"

    cases = []
    for index in range(count):
        counter = [0]
        xml = element({}, 0, counter)
        apex = rng.randint(1, counter[0])
        listed = rng.sample(prefixes, rng.randint(0, 2)) if rng.random() < 0.4 else []
        cases.append((f"random {index}", xml.replace(f'n="{apex}"', 'ID="t"', 1), listed))
    return cases


def c14n_vectors():
    vectors = []
    for name, xml, prefixes in C14N_CASES + random_cases(150):
        root = etree.fromstring(xml.encode())
        (element,) = root.xpath("//*[@ID='t']")
        vectors.append({
            "name": name,
            "xml": xml,
            "prefixes": prefixes,
            "c14n": c14n(element, prefixes).decode(),
        })
    return vectors


def certificate(key, name):
    now = datetime.datetime(2026, 12, 1, tzinfo=datetime.timezone.utc)
    subject = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, name)])
    return (
        x509.CertificateBuilder()
        .subject_name(subject)
        .issuer_name(subject)
        .public_key(key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(now)
        .not_valid_after(now + datetime.timedelta(days=3650))
        .sign(key, hashes.SHA256())
    )


def response(assertion_id="_a1", response_id="_r1"):
    xml = f"""<samlp:Response xmlns:samlp="{SAMLP}" xmlns:saml="{SAML}" ID="{response_id}" Version="2.0"
    IssueInstant="2026-12-05T10:00:00Z" Destination="https://app.example/auth/callback/sso-org" InResponseTo="_req1">
  <saml:Issuer>https://idp.example/metadata</saml:Issuer>
  <samlp:Status><samlp:StatusCode Value="urn:oasis:names:tc:SAML:2.0:status:Success"/></samlp:Status>
  <saml:Assertion xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
      ID="{assertion_id}" Version="2.0" IssueInstant="2026-12-05T10:00:00Z">
    <saml:Issuer>https://idp.example/metadata</saml:Issuer>
    <saml:Subject>
      <saml:NameID Format="urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress">ada@acme.example</saml:NameID>
      <saml:SubjectConfirmation Method="urn:oasis:names:tc:SAML:2.0:cm:bearer">
        <saml:SubjectConfirmationData InResponseTo="_req1" NotOnOrAfter="2026-12-05T10:05:00Z"
            Recipient="https://app.example/auth/callback/sso-org"/>
      </saml:SubjectConfirmation>
    </saml:Subject>
    <saml:Conditions NotBefore="2026-12-05T09:59:00Z" NotOnOrAfter="2026-12-05T10:05:00Z">
      <saml:AudienceRestriction><saml:Audience>https://app.example/auth/sso/org/metadata</saml:Audience></saml:AudienceRestriction>
    </saml:Conditions>
    <saml:AuthnStatement AuthnInstant="2026-12-05T09:59:30Z" SessionIndex="_s1">
      <saml:AuthnContext><saml:AuthnContextClassRef>urn:oasis:names:tc:SAML:2.0:ac:classes:PasswordProtectedTransport</saml:AuthnContextClassRef></saml:AuthnContext>
    </saml:AuthnStatement>
    <saml:AttributeStatement>
      <saml:Attribute Name="email"><saml:AttributeValue xsi:type="xs:string">ada@acme.example</saml:AttributeValue></saml:Attribute>
    </saml:AttributeStatement>
  </saml:Assertion>
</samlp:Response>"""
    return etree.fromstring(xml.encode())


SIGNATURE_METHODS = {
    "rsa-sha256": ("http://www.w3.org/2001/04/xmldsig-more#rsa-sha256", hashes.SHA256()),
    "rsa-sha1": ("http://www.w3.org/2000/09/xmldsig#rsa-sha1", hashes.SHA1()),
    "ecdsa-sha256": ("http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha256", hashes.SHA256()),
}
DIGESTS = {
    "sha256": ("http://www.w3.org/2001/04/xmlenc#sha256", hashlib.sha256),
    "sha1": ("http://www.w3.org/2000/09/xmldsig#sha1", hashlib.sha1),
}


def sign(element, key, cert, method="rsa-sha256", digest="sha256", prefixes=(), after=None):
    """Signs `element` with an enveloped signature, placed after its child
    `after` (its Issuer), as SAML puts it."""
    method_uri, method_hash = SIGNATURE_METHODS[method]
    digest_uri, digest_fn = DIGESTS[digest]
    E = lambda tag, **attrs: etree.Element(f"{{{DS}}}{tag}", nsmap={"ds": DS}, **attrs)

    signature = E("Signature")
    signed_info = etree.SubElement(signature, f"{{{DS}}}SignedInfo")
    method_el = etree.SubElement(signed_info, f"{{{DS}}}CanonicalizationMethod", Algorithm=EXC)
    if prefixes:
        etree.SubElement(method_el, f"{{{EXC}}}InclusiveNamespaces", nsmap={"ec": EXC}, PrefixList=" ".join(prefixes))
    etree.SubElement(signed_info, f"{{{DS}}}SignatureMethod", Algorithm=method_uri)
    reference = etree.SubElement(signed_info, f"{{{DS}}}Reference", URI="#" + element.get("ID"))
    transforms = etree.SubElement(reference, f"{{{DS}}}Transforms")
    etree.SubElement(transforms, f"{{{DS}}}Transform", Algorithm=DS + "enveloped-signature")
    transform = etree.SubElement(transforms, f"{{{DS}}}Transform", Algorithm=EXC)
    if prefixes:
        etree.SubElement(transform, f"{{{EXC}}}InclusiveNamespaces", nsmap={"ec": EXC}, PrefixList=" ".join(prefixes))
    etree.SubElement(reference, f"{{{DS}}}DigestMethod", Algorithm=digest_uri)
    digest_value = etree.SubElement(reference, f"{{{DS}}}DigestValue")
    signature_value = etree.SubElement(signature, f"{{{DS}}}SignatureValue")
    key_info = etree.SubElement(signature, f"{{{DS}}}KeyInfo")
    data = etree.SubElement(key_info, f"{{{DS}}}X509Data")
    etree.SubElement(data, f"{{{DS}}}X509Certificate").text = base64.b64encode(
        cert.public_bytes(serialization.Encoding.DER)
    ).decode()

    # The enveloped-signature transform leaves the signature out of the
    # digest, so it's hashed before the signature goes in.
    digest_value.text = base64.b64encode(digest_fn(c14n(element, prefixes)).digest()).decode()
    index = list(element).index(element.find(after)) + 1 if after else 0
    element.insert(index, signature)

    signed = c14n(signed_info, prefixes)
    if isinstance(key, rsa.RSAPrivateKey):
        raw = key.sign(signed, padding.PKCS1v15(), method_hash)
    else:
        # XML signatures carry ECDSA's r and s side by side (RFC 4051).
        r, s = utils.decode_dss_signature(key.sign(signed, ec.ECDSA(method_hash)))
        size = (key.curve.key_size + 7) // 8
        raw = r.to_bytes(size, "big") + s.to_bytes(size, "big")
    signature_value.text = base64.b64encode(raw).decode()


def main():
    (HERE / "c14n.json").write_text(json.dumps(c14n_vectors(), indent="\t", ensure_ascii=False) + "\n")

    rsa_key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    rsa_cert = certificate(rsa_key, "idp.example RSA")
    ec_key = ec.generate_private_key(ec.SECP256R1())
    ec_cert = certificate(ec_key, "idp.example EC")
    other_key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    other_cert = certificate(other_key, "elsewhere.example")
    for name, cert in [("idp-rsa.pem", rsa_cert), ("idp-ec.pem", ec_cert), ("other-rsa.pem", other_cert)]:
        (HERE / name).write_bytes(cert.public_bytes(serialization.Encoding.PEM))
    (HERE / "test-only-idp-rsa-key.pem").write_bytes(
        rsa_key.private_bytes(
            serialization.Encoding.PEM,
            serialization.PrivateFormat.PKCS8,
            serialization.NoEncryption(),
        )
    )

    issuer = f"{{{SAML}}}Issuer"

    def write(name, root):
        (HERE / name).write_bytes(etree.tostring(root, xml_declaration=True, encoding="UTF-8"))

    root = response()
    sign(root.find(f"{{{SAML}}}Assertion"), rsa_key, rsa_cert, after=issuer)
    write("assertion-signed.xml", root)

    root = response()
    sign(root, rsa_key, rsa_cert, after=issuer)
    write("response-signed.xml", root)

    root = response()
    sign(root.find(f"{{{SAML}}}Assertion"), rsa_key, rsa_cert, after=issuer)
    sign(root, rsa_key, rsa_cert, after=issuer)
    write("both-signed.xml", root)

    root = response()
    sign(root.find(f"{{{SAML}}}Assertion"), ec_key, ec_cert, method="ecdsa-sha256", after=issuer)
    write("ec-signed.xml", root)

    root = response()
    sign(root.find(f"{{{SAML}}}Assertion"), rsa_key, rsa_cert, after=issuer, prefixes=["xs"])
    write("prefix-list-signed.xml", root)

    root = response()
    sign(root.find(f"{{{SAML}}}Assertion"), rsa_key, rsa_cert, method="rsa-sha1", digest="sha1", after=issuer)
    write("sha1-signed.xml", root)

    root = response()
    sign(root.find(f"{{{SAML}}}Assertion"), other_key, other_cert, after=issuer)
    write("other-key-signed.xml", root)

    write("unsigned.xml", response())


if __name__ == "__main__":
    main()
