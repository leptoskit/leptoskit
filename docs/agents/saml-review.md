# SAML single sign-on: a packet for an outside review

`leptoskit_auth`'s SAML support is a service provider written in Rust for this project, with no XML security library under it. It stays out of the stable API until three gates pass: a corpus of real identity providers' responses, fuzzing, and a review by someone outside the project. The first two have passed. This page is for the third. It says what to read, what the code claims, where each claim is enforced and tested, and what's still open.

## What it does

It's the service provider's side of SAML 2.0's [Web Browser SSO profile](https://docs.oasis-open.org/security/saml/v2.0/saml-profiles-2.0-os.pdf), started by the app, for an organization's single sign-on.

1. The app makes an `AuthnRequest` and sends the browser to the identity provider with it, by HTTP redirect. An identity provider whose metadata offers only HTTP POST gets it posted, from a page on the app's own site (`GET /auth/sso/request`).
2. The identity provider posts a `Response` back to the app's assertion consumer service, `/auth/callback/sso-{organization}`.
3. The app checks the response, then signs the person in as the address it vouches for, if that address is at a domain the organization proved by DNS.

What it refuses on purpose:

- **SHA-1**, as a digest or in a signature method. Only SHA-256, SHA-384, and SHA-512 are taken, with RSA PKCS#1 v1.5 (2048 to 8192 bits) or ECDSA on P-256 or P-384.
- **Any canonicalisation but exclusive C14N**, without comments, and a reference that isn't `#` and the signed element's own `ID`.
- **Encrypted assertions.** The refusal tells the admin to turn encryption off at the identity provider.
- **Sign-ins the identity provider started**, because the app must know which sign-in a response answers.
- **DTDs, comments, and processing instructions** anywhere in a response.
- **Signing its requests.** The app doesn't sign its `AuthnRequest`. Metadata that asks for signed requests is still read, since Keycloak's asks for them of every realm, whatever its clients need; an identity provider that does insist on them shows its own error at the test sign-in.
- **The artifact binding, single logout, and ECP.**

## What to read

About 2,200 lines of code, and 2,000 of unit tests, all in `crates/leptoskit_auth`:

| File                       | What it holds                                                                                                                                                                                                               |
| -------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src/xmldsig.rs`           | The parser options, `verify` (one enveloped signature on the element about to be read), and `canonicalize` (exclusive C14N over a `roxmltree` node). Start here.                                                            |
| `src/saml.rs`              | `check_response` and the assertion checks under it; `authn_request`, `redirect_url` and `post_request` (the two bindings); `read_metadata`; and the hidden `fuzzing` module.                                                |
| `src/oauth/saml.rs`        | The flow: `begin_saml` (the request's ID comes from the flow's sealed nonce; the POST binding's sealed page address), `saml_profile` (decoding, then the checks), and `saml_post` (opening that address).                   |
| `src/oauth.rs`             | The flows SAML shares with OpenID Connect: single-use ceremony state bound to the browser by an `HttpOnly` cookie, or to a native app by a token only it holds; `native_relay`, which keeps a native app's response sealed. |
| `src/organizations/sso.rs` | Saving a connection (`saml_settings`: metadata, certificates, the binding), and `sso_checks`: the address must be at one of the organization's verified domains.                                                            |
| `src/http.rs`              | The routes: `saml_metadata`, `saml_request` (the POST binding's page, through `auto_post`), and the callback's `repost` for a cross-site post.                                                                              |

## What the code claims, and where

The rules follow GitHub's account of [ruby-saml's parser differentials](https://github.blog/security/vulnerability-research/sign-in-as-anyone-bypassing-saml-sso-authentication-with-parser-differentials/) (CVE-2025-25291 and CVE-2025-25292), and the bugs Duo found in 2018 (CVE-2017-11427 and others).

| Claim                                                                                                                                                                                                                                         | Where                                                                    |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------ |
| One parser reads the document, once. Signature checks and claims come from the same parsed tree.                                                                                                                                              | `xmldsig::parse`, used only by `check_response` and `read_metadata`      |
| No DTD, so no entities beyond XML's own. No comments or processing instructions, so a comment can't split a signed name. At most 20,000 nodes, 64 deep. A response is at most 256 KiB.                                                        | `xmldsig::parse`; `MAX_RESPONSE` in `oauth/saml.rs`                      |
| No two elements share an `ID`, `Id`, or `id`, so a reference names one element.                                                                                                                                                               | `xmldsig::parse`                                                         |
| A signature counts only as the single `ds:Signature` child of the element about to be read, referencing that element's own `ID`, with exactly the enveloped and exclusive C14N transforms.                                                    | `xmldsig::verify`                                                        |
| The digest and the signature come from the same `SignedInfo`, and the signature is checked over its canonical form.                                                                                                                           | `xmldsig::verify`                                                        |
| Keys come only from the certificates the organization set up. `KeyInfo` in the document is ignored.                                                                                                                                           | `xmldsig::verify`; `SsoConnection::certificates`                         |
| Exactly one assertion, and it's read from the node whose signature (or whose response's signature) was checked, never by searching the document.                                                                                              | `check_response`, `read_assertion`                                       |
| The issuer is the organization's identity provider; the audience is this app; the subject is confirmed as a bearer for this app's ACS URL and this sign-in's request ID; the times hold, with 60 seconds' skew.                               | `check_issuer`, `check_conditions`, `confirm`, `not_before`, `not_after` |
| The response answers this browser's sign-in, once: the request's ID is `_` and the flow's nonce, which never leaves the server, and the flow's state is used up when the response comes back.                                                 | `begin_saml`, `request_id`; the ceremony store in `oauth.rs`             |
| A cross-site post of the response can't finish another browser's sign-in: it's posted again from the app's own page, where the binding cookie goes along. A native app's response is kept sealed until the app finishes with its own binding. | `provider_callback_post`, `repost`, `native_relay`                       |
| The POST binding's page posts only a request this server made, to the identity provider it was made for, until the flow expires: its address carries them sealed with AES-256-GCM-SIV under their own context.                                | `saml_post_url`, `saml_post`                                             |
| A fresh sign-in asks for `ForceAuthn` and refuses an `AuthnInstant` older than the sign-in's `max_age`.                                                                                                                                       | `begin_saml`, `read_authn`                                               |

## The evidence

- **Canonicalisation.** 173 vectors made with libxml2 (through `lxml`), 150 of them random documents from a fixed seed, in `tests/data/saml/c14n.json`; `make_fixtures.py` makes them. `xmldsig/tests.rs` has 17 tests, `saml/tests.rs` 21.
- **Real identity providers** (`tests/data/saml/corpus`, see its `README.md`). 34 responses that Google Workspace, Entra ID, ADFS, Okta, PingFederate, Auth0, Oracle Access Manager, OneLogin, Secureworks and Okta's SAML test tool sent, as two open-source service providers published them. The nine signed with SHA-256 by the first five are accepted and say what `cases.json` lists; the rest are refused for the reasons it gives. 47 attacks are made from the accepted ones by cutting and pasting their exact bytes: each signature wrapping permutation the signatures allow (XSW1 to XSW8, as [SAML Raider](https://github.com/CompassSecurity/SAMLRaider) names them), a comment inside the signed name, and a malformed attribute. All are refused. Three identity providers' metadata is read as the manifest says.
- **Mutations** (`saml/corpus/mutations.rs`). Each accepted response is mutated with a fixed seed: bytes flipped, ranges cut, copied and moved, whole elements copied, XML and SAML pieces put in, text swapped for the attacker's address. The checks must not panic, and a mutant they accept must say exactly what the original says. The library's tests run 2,000 mutants a response. Three deeper runs of 100,000 a response (seeds 1, 2 and 3, 2.7 million mutants) found nothing; about 85,000 were accepted, all saying the same as their originals.
- **Fuzzing** (`crates/leptoskit_auth/fuzz`). Two `cargo fuzz` targets: `saml_response` (the same two properties, with libFuzzer's coverage guidance, from the corpus and a dictionary) and `saml_metadata` (never panics). A 30-minute run of `saml_response` (two workers, 41.5 million inputs) and a 10-minute run of `saml_metadata` (8.5 million) found no panic, timeout, or out-of-memory, and no accepted response that said anything else.
- **The flow** (`tests/organization_sso.rs`, module `saml`). Signing in through a test identity provider over SQLite and Postgres: set up from metadata, each way a response is posted back, a test sign-in before the connection is on, a native app, the POST binding's page, and switching protocols.
- **A running identity provider** (`saml::keycloak_signs_its_people_in`, with `tests/support/keycloak.rs`; `.github/workflows/saml-interop.yml` runs it on pushes to `main` and pull requests that touch auth). Keycloak 26.8.2 in a container, over `https`. The test sets up a realm, a person and the app's client through Keycloak's admin API, reads the realm's metadata, runs the test sign-in, then signs in through Keycloak's own login form: by redirect, with the response signed and the address as the `NameID`, then by HTTP POST, with only the assertion signed, a persistent `NameID` and the address as an attribute. Writing it found that Keycloak's metadata says every realm wants signed requests, which setup refused, so no Keycloak realm could be set up from its metadata until #1347.

To run them:

```sh
cargo test -p leptoskit_auth --features saml,sqlite --lib -- saml:: xmldsig::
cargo test -p leptoskit_auth --features postgres,sqlite,axum,oauth,organizations,saml --test organization_sso -- saml
SAML_MUTATIONS=100000 SAML_MUTATION_SEED=7 cargo test -p leptoskit_auth --features saml,sqlite --lib \
  -- saml::corpus::mutations --nocapture
```

`crates/leptoskit_auth/fuzz/README.md` says how to run the fuzz targets. The Keycloak test needs `LEPTOSKIT_KEYCLOAK_URL` and `LEPTOSKIT_KEYCLOAK_CA` (the PEM file of the CA its certificate is from), and does nothing without them; `.github/workflows/saml-interop.yml` shows how to start Keycloak for it.

## What's open

- **One running identity provider.** Keycloak is signed in through on every change to auth; Okta, Entra ID, and Google Workspace only by the responses they sent once, which another project published. Running them takes tenants and accounts the project doesn't have.
- **Metadata isn't verified.** Its signature, if any, isn't checked: whoever sets the connection up vouches for it, as for values typed in. It's fetched over `https` only.
- **Expired certificates still count.** Their keys' signatures are accepted after the certificate expires; the settings page warns 30 days before. Identity providers often keep signing with an expired certificate, and refusing would lock an organization out.
- **The response's own `Destination` and `InResponseTo` are optional**, as SAML allows, and checked when present. The assertion's `SubjectConfirmationData` must have both `Recipient` and `InResponseTo`.
- **The POST binding's page is a script.** It sends the form at once; without scripts, it shows a Continue button. Its policy allows only its own script by hash and sets no `form-action`, because Chrome applies `form-action` to the identity provider's own redirects after the post.

Questions for the reviewer:

1. Can any input make `canonicalize` produce the same bytes for two documents the claims read differently? `roxmltree` drops namespace prefixes, so element and attribute names are read back from the source by their ranges (`element_name`, `attribute_name`).
2. Is anything read from outside the verified node? `read_assertion` and everything under it take the assertion node and nothing else.
3. Is the ceremony state, with the request ID made from its nonce, enough to stop replay and login CSRF across browsers and devices, including the native app's flow?
4. Are any of the policy refusals above wrong for an identity provider you know?
