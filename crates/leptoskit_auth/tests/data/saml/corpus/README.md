# Responses from real identity providers

The SAML checks (`src/saml.rs`, `src/xmldsig.rs`) were written against responses signed by the tests' own identity provider and by `make_fixtures.sh`. These responses come from other implementations: identity providers that teams have shipped, as two open-source service providers published them for their own tests. `src/saml/corpus.rs` checks each one against `cases.json`.

## What is here

| Responses                                                   | From                                                                                                                                                                                                                                                                      | Published by                                                                |
| ----------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------- |
| `google-workspace`                                          | Google Workspace, January 2016                                                                                                                                                                                                                                            | [crewjam/saml](https://github.com/crewjam/saml) v0.6.3                      |
| `entra-id-*`                                                | Microsoft Entra ID's wire format, for each of its signing options, with token encryption, and started at the identity provider. crewjam made these to match what Entra sends, and signed them with a test key, because the real ones broke its parser (crewjam/saml#605). | crewjam/saml v0.6.3                                                         |
| `secureworks-sha1`                                          | Secureworks, April 2017                                                                                                                                                                                                                                                   | crewjam/saml v0.6.3                                                         |
| `adfs`, `adfs-encrypted`                                    | ADFS, September 2017                                                                                                                                                                                                                                                      | [russellhaering/gosaml2](https://github.com/russellhaering/gosaml2) v0.12.0 |
| `okta`, `okta-encrypted`                                    | Okta, 2016 and 2017                                                                                                                                                                                                                                                       | gosaml2 v0.12.0                                                             |
| `pingfederate-*`                                            | PingFederate 11, signing the response or the assertion, with and without `KeyInfo` and `Destination`, and with encryption                                                                                                                                                 | gosaml2 v0.12.0                                                             |
| `auth0-sha1`, `oracle-access-manager-sha1`, `onelogin-sha1` | Auth0, Oracle Access Manager and OneLogin, 2016 and 2017                                                                                                                                                                                                                  | gosaml2 v0.12.0                                                             |
| `okta-saml-test-*`                                          | Okta's SAML security test tool (saml.oktadev.com): a valid response, then one broken in each way it tests                                                                                                                                                                 | gosaml2 v0.12.0                                                             |

Each response is the published one, base64-decoded where it was published encoded, and otherwise byte for byte. `.gitattributes` keeps git from changing line endings here, because a signature covers exact bytes. `keys/` holds the identity providers' certificates as published, and `metadata/` the metadata of the three that published it.

The two projects' licences are in `licenses/`: crewjam/saml is BSD-2-Clause, and gosaml2 is Apache-2.0.

## What they must come to

Every response from Google Workspace, Entra ID, ADFS, Okta and PingFederate that is signed with SHA-256 is accepted. Each says who signed in, with the address and attributes `cases.json` lists. The rest are refused, each for the reason `cases.json` gives. Those reasons are the app's policy:

- **SHA-1** signatures and digests are refused. Auth0, Oracle Access Manager, OneLogin and Secureworks signed these responses with RSA-SHA1. The same providers set to sign with SHA-256 are accepted.
- **Encrypted assertions** aren't supported. The refusal tells the admin to turn encryption off at the identity provider.
- **Responses nobody asked for** (started at the identity provider) are refused, because the app must know which sign-in a response answers.
- **Okta's test tool** signs with inclusive C14N 1.1 and a reference to the whole document. Okta itself signs with exclusive canonicalisation and a reference by ID, as the SAML profile asks, and that's all the app accepts. So every response from the tool is refused, most of them for that reason first.

`attacks` are made at test time from the accepted responses, by cutting and pasting their exact bytes:

- each of the eight signature wrapping permutations that the response's signatures allow, as [SAML Raider](https://github.com/CompassSecurity/SAMLRaider) names them, with the assertion's subject changed to `attacker@evil.example`;
- a comment inside the signed name, as in the bugs Duo found in 2018 (such as CVE-2017-11427);
- an attribute XML doesn't allow.

All of them must be refused.

`metadata` says how the app reads each identity provider's metadata: where it takes sign-in requests, and how. Entra ID lists HTTP redirect, which every identity provider must take, so the app sends requests that way. Google Workspace and Secureworks list only HTTP POST, so the app posts their requests from a page of its own.

## Adding a response

Put the response in `responses/`, decoded, and its certificates in `keys/` or its metadata in `metadata/`. Then add a case to `cases.json` with the settings that answer it: the issuer, the audience (the app's entity ID), the recipient (where it was posted), the request it answers, and the time to check it at. To see what every case and attack comes to now, run:

```sh
cargo test -p leptoskit_auth --features saml,sqlite --lib -- saml::corpus::record --ignored --nocapture
```

Check that each outcome is right before writing it into `cases.json`.
