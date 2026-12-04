---
"leptoskit_idp": minor
"leptoskit_config": minor
"leptoskit_cloud": patch
"leptoskit_cli": patch
---

# Apps sign in by the URL of their own document

With `[auth.idp] client_documents = true`, or `IdpBuilder::client_documents`, an app can send the URL of a metadata document describing it as its `client_id`, as MCP clients such as Claude and VS Code do (Client ID Metadata Documents). Nobody registers it first. The provider fetches the document, checks it, and keeps it as an app of its own, so grants and pairwise subjects carry on. It fetches the document again after its `Cache-Control` says, between five minutes and a day. Discovery says `client_id_metadata_document_supported`. `client_document_hosts` limits which hosts documents may come from.

Such an app is public with PKCE or uses `private_key_jwt`, with keys in `jwks` or at `jwks_uri`. It can't act as itself or introspect tokens, and people always consent to it. A document that can't be fetched or used stops the sign-in on the provider's error page, which says why. The provider fetches only from public addresses, which it resolves itself and then connects to. It follows no redirects, uses no proxy, reads at most 5 KB, and gives up after five seconds. `ClientDocuments::fetch_with` swaps in a fetcher of your own.

`AppInfo.site` carries the document's host to consent, device and connected-app screens. `ConsentRequest.returns_to_device` flags such an app sending people back to their own device, where any app could be listening. The generated consent page shows both, and `leptoskit auth idp client list` marks these apps. The clients table's `client_id` now holds up to 2048 characters, and the new `document_refresh_at` column records when to fetch again. Both need a migration.
