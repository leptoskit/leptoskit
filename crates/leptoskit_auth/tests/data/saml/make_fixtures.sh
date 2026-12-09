#!/usr/bin/env bash
# Makes the SAML and XML signature fixtures that leptoskit_auth's tests read.
#
# They are made with libxml2's exclusive canonicalisation (compiled against
# `libxml-2.0`) and `openssl`, which share no code with the Rust checks, so a
# mistake in one shows up as a disagreement with the other.
#
#     bash make_fixtures.sh
#
# writes `c14n.json`, two IdP certificates, and signed responses beside this
# file, and the RSA certificate's private key, `test-only-idp-rsa-key.pem`,
# which the Rust tests sign responses of their own with. The keys are made
# afresh, so the files change on every run; only rerun it to add a case.
#
# Prerequisites: cc, pkg-config, libxml2 development headers (`libxml-2.0`),
# openssl, jq, and awk.

set -euo pipefail

HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
DS="http://www.w3.org/2000/09/xmldsig#"
EXC="http://www.w3.org/2001/10/xml-exc-c14n#"
SAMLP="urn:oasis:names:tc:SAML:2.0:protocol"
SAML="urn:oasis:names:tc:SAML:2.0:assertion"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/lk-saml-fixtures-XXXXXX")"
cleanup() {
	rm -rf -- "$TMP_DIR"
}
trap cleanup EXIT

for tool in cc pkg-config openssl jq awk; do
	if ! command -v "$tool" >/dev/null 2>&1; then
		echo "make_fixtures.sh requires ${tool}" >&2
		exit 1
	fi
done

if ! pkg-config --exists libxml-2.0; then
	echo "make_fixtures.sh requires libxml2 development files (pkg-config libxml-2.0)" >&2
	exit 1
fi

build_c14n_helper() {
	cat >"$TMP_DIR/exc_c14n.c" <<'EOF'
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <libxml/c14n.h>
#include <libxml/parser.h>
#include <libxml/xpath.h>

static int is_visible(void *user_data, xmlNodePtr node, xmlNodePtr parent) {
	xmlNodeSetPtr nodes = (xmlNodeSetPtr)user_data;
	(void)parent;
	if (!nodes || !node) return 0;
	for (int i = 0; i < nodes->nodeNr; i++) {
		if (nodes->nodeTab[i] == node) return 1;
	}
	return 0;
}

int main(int argc, char **argv) {
	if (argc < 3) {
		fprintf(stderr, "usage: exc_c14n <xml-file> <xpath> [prefix...]\n");
		return 2;
	}
	xmlInitParser();
	xmlDocPtr doc = xmlReadFile(argv[1], NULL, XML_PARSE_NONET);
	if (!doc) {
		fprintf(stderr, "failed to parse %s\n", argv[1]);
		return 1;
	}
	xmlXPathContextPtr ctx = xmlXPathNewContext(doc);
	xmlXPathObjectPtr obj = xmlXPathEvalExpression((const xmlChar *)argv[2], ctx);
	if (!obj || !obj->nodesetval || obj->nodesetval->nodeNr == 0) {
		fprintf(stderr, "xpath matched nothing: %s\n", argv[2]);
		return 1;
	}
	xmlChar **prefixes = NULL;
	if (argc > 3) {
		prefixes = (xmlChar **)calloc((size_t)(argc - 2), sizeof(xmlChar *));
		for (int i = 3; i < argc; i++) {
			prefixes[i - 3] = (xmlChar *)argv[i];
		}
	}
	xmlChar *out = NULL;
	int len = xmlC14NDocDumpMemory(doc, obj->nodesetval, XML_C14N_EXCLUSIVE_1_0, prefixes, 0, &out);
	if (len < 0 || !out) {
		fprintf(stderr, "c14n failed\n");
		return 1;
	}
	fwrite(out, 1, (size_t)len, stdout);
	xmlFree(out);
	free(prefixes);
	xmlXPathFreeObject(obj);
	xmlXPathFreeContext(ctx);
	xmlFreeDoc(doc);
	xmlCleanupParser();
	return 0;
}
EOF
	# shellcheck disable=SC2046
	cc -O2 "$TMP_DIR/exc_c14n.c" -o "$TMP_DIR/exc_c14n" $(pkg-config --cflags --libs libxml-2.0)
}

run_c14n() {
	local xml_file="$1"
	local xpath="$2"
	shift 2
	"$TMP_DIR/exc_c14n" "$xml_file" "$xpath" "$@"
}

make_cert() {
	local key_file="$1"
	local cert_file="$2"
	local cn="$3"
	openssl req -x509 -new -key "$key_file" -sha256 -days 3650 \
		-subj "/CN=${cn}" -out "$cert_file" >/dev/null 2>&1
}

cert_der_b64() {
	openssl x509 -in "$1" -outform DER | base64 | tr -d '\n'
}

sign_raw_b64() {
	local input_file="$1"
	local key_file="$2"
	local method="$3"
	case "$method" in
	rsa-sha256)
		openssl dgst -sha256 -sign "$key_file" "$input_file" | base64 | tr -d '\n'
		;;
	rsa-sha1)
		openssl dgst -sha1 -sign "$key_file" "$input_file" | base64 | tr -d '\n'
		;;
	ecdsa-sha256)
		# XML signatures carry ECDSA's r and s side by side (RFC 4051, 32 bytes each for P-256).
		local der="$TMP_DIR/ecdsa.der"
		openssl dgst -sha256 -sign "$key_file" -out "$der" "$input_file"
		local hex_pair
		hex_pair="$(openssl asn1parse -inform DER -in "$der" | awk -F: '/INTEGER/ { v = $NF; gsub(/[^0-9A-Fa-f]/, "", v); print v }')"
		local r_hex s_hex
		r_hex="$(printf '%s\n' "$hex_pair" | sed -n '1p')"
		s_hex="$(printf '%s\n' "$hex_pair" | sed -n '2p')"
		while [[ "${#r_hex}" -gt 64 ]]; do r_hex="${r_hex#00}"; done
		while [[ "${#s_hex}" -gt 64 ]]; do s_hex="${s_hex#00}"; done
		r_hex="$(printf '%064s' "$r_hex" | tr ' ' '0')"
		s_hex="$(printf '%064s' "$s_hex" | tr ' ' '0')"
		printf '%s%s' "$r_hex" "$s_hex" | xxd -r -p | base64 | tr -d '\n'
		;;
	*)
		echo "unsupported signature method: ${method}" >&2
		exit 1
		;;
	esac
}

digest_b64() {
	local input_file="$1"
	local digest="$2"
	case "$digest" in
	sha256) openssl dgst -sha256 -binary "$input_file" | base64 | tr -d '\n' ;;
	sha1) openssl dgst -sha1 -binary "$input_file" | base64 | tr -d '\n' ;;
	*)
		echo "unsupported digest: ${digest}" >&2
		exit 1
		;;
	esac
}

write_unsigned_response() {
	local out_file="$1"
	cat >"$out_file" <<EOF
<?xml version='1.0' encoding='UTF-8'?>
<samlp:Response xmlns:samlp="${SAMLP}" xmlns:saml="${SAML}" ID="_r1" Version="2.0" IssueInstant="2026-12-05T10:00:00Z" Destination="https://app.example/auth/callback/sso-org" InResponseTo="_req1">
  <saml:Issuer>https://idp.example/metadata</saml:Issuer>
  <samlp:Status><samlp:StatusCode Value="urn:oasis:names:tc:SAML:2.0:status:Success"/></samlp:Status>
  <saml:Assertion xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" ID="_a1" Version="2.0" IssueInstant="2026-12-05T10:00:00Z">
    <saml:Issuer>https://idp.example/metadata</saml:Issuer>
    <saml:Subject>
      <saml:NameID Format="urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress">ada@acme.example</saml:NameID>
      <saml:SubjectConfirmation Method="urn:oasis:names:tc:SAML:2.0:cm:bearer">
        <saml:SubjectConfirmationData InResponseTo="_req1" NotOnOrAfter="2026-12-05T10:05:00Z" Recipient="https://app.example/auth/callback/sso-org"/>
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
</samlp:Response>
EOF
}

sign_xml_target() {
	local xml_file="$1"
	local target_id="$2"
	local key_file="$3"
	local cert_file="$4"
	local method="${5:-rsa-sha256}"
	local digest="${6:-sha256}"
	local prefix_list="${7:-}"

	local method_uri digest_uri
	case "$method" in
	rsa-sha256) method_uri="http://www.w3.org/2001/04/xmldsig-more#rsa-sha256" ;;
	rsa-sha1) method_uri="http://www.w3.org/2000/09/xmldsig#rsa-sha1" ;;
	ecdsa-sha256) method_uri="http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha256" ;;
	esac
	case "$digest" in
	sha256) digest_uri="http://www.w3.org/2001/04/xmlenc#sha256" ;;
	sha1) digest_uri="http://www.w3.org/2000/09/xmldsig#sha1" ;;
	esac

	local xpath="(. | .//@* | .//node())[ancestor-or-self::*[@ID='${target_id}']]"
	local c14n_target="$TMP_DIR/target.c14n"
	if [[ -n "$prefix_list" ]]; then
		# shellcheck disable=SC2086
		run_c14n "$xml_file" "$xpath" $prefix_list >"$c14n_target"
	else
		run_c14n "$xml_file" "$xpath" >"$c14n_target"
	fi
	local digest_val cert_b64 inc_xml=""
	digest_val="$(digest_b64 "$c14n_target" "$digest")"
	cert_b64="$(cert_der_b64 "$cert_file")"
	if [[ -n "$prefix_list" ]]; then
		inc_xml="<ec:InclusiveNamespaces xmlns:ec=\"${EXC}\" PrefixList=\"${prefix_list}\"/>"
	fi

	local sig_placeholder="<ds:Signature xmlns:ds=\"${DS}\"><ds:SignedInfo><ds:CanonicalizationMethod Algorithm=\"${EXC}\">${inc_xml}</ds:CanonicalizationMethod><ds:SignatureMethod Algorithm=\"${method_uri}\"/><ds:Reference URI=\"#${target_id}\"><ds:Transforms><ds:Transform Algorithm=\"${DS}enveloped-signature\"/><ds:Transform Algorithm=\"${EXC}\">${inc_xml}</ds:Transform></ds:Transforms><ds:DigestMethod Algorithm=\"${digest_uri}\"/><ds:DigestValue>${digest_val}</ds:DigestValue></ds:Reference></ds:SignedInfo><ds:SignatureValue>__SIG__</ds:SignatureValue><ds:KeyInfo><ds:X509Data><ds:X509Certificate>${cert_b64}</ds:X509Certificate></ds:X509Data></ds:KeyInfo></ds:Signature>"

	# Insert Signature right after the target element's <saml:Issuer>...</saml:Issuer>.
	local staged="$TMP_DIR/staged.xml"
	TARGET_ID="$target_id" SIG="$sig_placeholder" awk '
		BEGIN { in_target = 0; done = 0 }
		{
			if (!done && index($0, "ID=\"" ENVIRON["TARGET_ID"] "\"") > 0) {
				in_target = 1
			}
			if (in_target && !done && index($0, "</saml:Issuer>") > 0) {
				idx = index($0, "</saml:Issuer>") + length("</saml:Issuer>") - 1
				print substr($0, 1, idx) ENVIRON["SIG"] substr($0, idx + 1)
				done = 1
				next
			}
			print
		}
		END { if (!done) exit 1 }
	' "$xml_file" >"$staged"

	local si_xpath="(. | .//@* | .//node())[ancestor-or-self::*[local-name()='SignedInfo' and ancestor::*[@ID='${target_id}']][1]]"
	local c14n_si="$TMP_DIR/signed_info.c14n"
	if [[ -n "$prefix_list" ]]; then
		# shellcheck disable=SC2086
		run_c14n "$staged" "$si_xpath" $prefix_list >"$c14n_si"
	else
		run_c14n "$staged" "$si_xpath" >"$c14n_si"
	fi
	local sig_val
	sig_val="$(sign_raw_b64 "$c14n_si" "$key_file" "$method")"
	SIG_VAL="$sig_val" awk '{ gsub(/__SIG__/, ENVIRON["SIG_VAL"]); print }' "$staged" >"$xml_file"
}

generate_c14n_json() {
	local out_ndjson="$TMP_DIR/c14n.ndjson"
	: >"$out_ndjson"

	local cases_json="$TMP_DIR/cases.json"
	jq -nc '[
		["ancestor namespaces", "<a xmlns:x=\"urn:x\" xmlns:y=\"urn:y\"><x:b ID=\"t\" y:c=\"1\"><x:d/></x:b></a>", []],
		["unused namespaces dropped", "<a xmlns:x=\"urn:x\" xmlns:z=\"urn:z\"><b ID=\"t\" xmlns:q=\"urn:q\"><x:c/></b></a>", []],
		["default namespace", "<a xmlns=\"urn:d\"><b ID=\"t\"><c/></b></a>", []],
		["default undeclared under a default", "<a xmlns=\"urn:d\"><b ID=\"t\"><c xmlns=\"\"><e/></c></b></a>", []],
		["no default at the apex", "<a xmlns=\"urn:d\"><b xmlns=\"\" ID=\"t\"><c/></b></a>", []],
		["attributes sorted", "<a xmlns:z=\"urn:a\" xmlns:b=\"urn:b\"><e ID=\"t\" z:k=\"1\" b:k=\"2\" y=\"3\" x=\"4\" z:a=\"5\"/></a>", []],
		["escaping", "<a><e ID=\"t\" v=\"&amp;&lt;&gt;&quot;&#9;&#10;&#13;\x27\">&amp;&lt;&gt;\"\x27&#13;&#9;</e></a>", []],
		["cdata", "<a><e ID=\"t\"><![CDATA[<x> & y]]>z</e></a>", []],
		["whitespace kept", "<a><e ID=\"t\">\n  <f> a </f>\n\t<g/>\n</e></a>", []],
		["redeclared prefix", "<a xmlns:p=\"urn:one\"><p:e ID=\"t\"><p:f xmlns:p=\"urn:two\"><p:g/></p:f></p:e></a>", []],
		["same prefix again", "<a xmlns:p=\"urn:one\"><p:e ID=\"t\"><p:f xmlns:p=\"urn:one\"/></p:e></a>", []],
		["two prefixes one uri", "<a xmlns:p=\"urn:one\" xmlns:q=\"urn:one\"><p:e ID=\"t\" q:k=\"1\"/></a>", []],
		["xml attributes", "<a xml:lang=\"en\"><e ID=\"t\" xml:space=\"preserve\"> x </e></a>", []],
		["prefix list", "<a xmlns:xs=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><e ID=\"t\"><v xsi:type=\"xs:string\">x</v></e></a>", ["xs"]],
		["prefix list unused", "<a xmlns:xs=\"urn:xs\"><e ID=\"t\"/></a>", ["xs", "nope"]],
		["prefix list below", "<a><e ID=\"t\"><f xmlns:xs=\"urn:xs\"><g/></f></e></a>", ["xs"]],
		["text and markup", "<a><e ID=\"t\">one<b>two</b>three<c/>four</e></a>", []],
		["unicode", "<a><e ID=\"t\" n=\"é😀\">ünï ✓ &#x1F600;</e></a>", []],
		["namespaced attribute only", "<a xmlns:x=\"urn:x\"><e ID=\"t\" x:k=\"v\"/></a>", []],
		["default and prefixed", "<a xmlns=\"urn:d\" xmlns:p=\"urn:d\"><p:e ID=\"t\"><f/></p:e></a>", []],
		["literal whitespace in attributes", "<a><e ID=\"t\" v=\"a\tb\nc\r\nd\"/></a>", []],
		["line ends in text", "<a><e ID=\"t\">one\r\ntwo\rthree\n</e></a>", []],
		["entities in names\u0027 values", "<a><e ID=\"t\" v=\"&#x41;&#66;\">&#x43;&apos;&quot;</e></a>", []]
	]' >"$cases_json"

	local count i name xml prefixes_json c14n_out
	count="$(jq 'length' "$cases_json")"
	for ((i = 0; i < count; i++)); do
		name="$(jq -r ".[$i][0]" "$cases_json")"
		jq -j ".[$i][1]" "$cases_json" >"$TMP_DIR/case.xml"
		prefixes_json="$(jq -c ".[$i][2]" "$cases_json")"
		local p_args=()
		while IFS= read -r p; do
			[[ -n "$p" ]] && p_args+=("$p")
		done < <(jq -r '.[]' <<<"$prefixes_json")
		c14n_out="$(run_c14n "$TMP_DIR/case.xml" "(. | .//@* | .//node())[ancestor-or-self::*[@ID='t']]" ${p_args[@]+"${p_args[@]}"})"
		xml="$(cat "$TMP_DIR/case.xml")"
		jq -nc --arg name "$name" --arg xml "$xml" --argjson prefixes "$prefixes_json" --arg c14n "$c14n_out" \
			'{name: $name, xml: $xml, prefixes: $prefixes, c14n: $c14n}' >>"$out_ndjson"
	done

	jq -s --tab '.' "$out_ndjson" >"$HERE/c14n.json"
}

main() {
	build_c14n_helper
	generate_c14n_json

	openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$HERE/test-only-idp-rsa-key.pem" >/dev/null 2>&1
	make_cert "$HERE/test-only-idp-rsa-key.pem" "$HERE/idp-rsa.pem" "idp.example RSA"

	openssl ecparam -name prime256v1 -genkey -noout -out "$TMP_DIR/ec.key" >/dev/null 2>&1
	make_cert "$TMP_DIR/ec.key" "$HERE/idp-ec.pem" "idp.example EC"

	openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$TMP_DIR/other.key" >/dev/null 2>&1
	make_cert "$TMP_DIR/other.key" "$HERE/other-rsa.pem" "elsewhere.example"

	write_unsigned_response "$HERE/unsigned.xml"

	cp "$HERE/unsigned.xml" "$HERE/assertion-signed.xml"
	sign_xml_target "$HERE/assertion-signed.xml" "_a1" "$HERE/test-only-idp-rsa-key.pem" "$HERE/idp-rsa.pem"

	cp "$HERE/unsigned.xml" "$HERE/response-signed.xml"
	sign_xml_target "$HERE/response-signed.xml" "_r1" "$HERE/test-only-idp-rsa-key.pem" "$HERE/idp-rsa.pem"

	cp "$HERE/unsigned.xml" "$HERE/both-signed.xml"
	sign_xml_target "$HERE/both-signed.xml" "_a1" "$HERE/test-only-idp-rsa-key.pem" "$HERE/idp-rsa.pem"
	sign_xml_target "$HERE/both-signed.xml" "_r1" "$HERE/test-only-idp-rsa-key.pem" "$HERE/idp-rsa.pem"

	cp "$HERE/unsigned.xml" "$HERE/ec-signed.xml"
	sign_xml_target "$HERE/ec-signed.xml" "_a1" "$TMP_DIR/ec.key" "$HERE/idp-ec.pem" "ecdsa-sha256" "sha256"

	cp "$HERE/unsigned.xml" "$HERE/prefix-list-signed.xml"
	sign_xml_target "$HERE/prefix-list-signed.xml" "_a1" "$HERE/test-only-idp-rsa-key.pem" "$HERE/idp-rsa.pem" "rsa-sha256" "sha256" "xs"

	cp "$HERE/unsigned.xml" "$HERE/sha1-signed.xml"
	sign_xml_target "$HERE/sha1-signed.xml" "_a1" "$HERE/test-only-idp-rsa-key.pem" "$HERE/idp-rsa.pem" "rsa-sha1" "sha1"

	cp "$HERE/unsigned.xml" "$HERE/other-key-signed.xml"
	sign_xml_target "$HERE/other-key-signed.xml" "_a1" "$TMP_DIR/other.key" "$HERE/other-rsa.pem"
}

main "$@"
