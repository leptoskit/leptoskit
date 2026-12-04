//! The client in the browser. The session lives in the `HttpOnly` cookie,
//! which scripts can't read, so the client holds nothing: each request is a
//! same-origin `fetch` the browser attaches the cookie to.
//!
//! `leptoskit_plugin_http`'s browser backend isn't used here: it omits
//! credentials, so it could never carry the cookie.

use leptoskit_query::BoxFuture;

use super::protocol::Credentials;
use super::protocol::Endpoint;
use super::protocol::Http;
use crate::ErrorResponse;
use crate::Tokens;
use crate::Transport;

/// The browser's credentials: the cookie, which only the browser touches.
pub(crate) struct Cookie;

impl Credentials for Cookie {
	const TRANSPORT: Transport = Transport::Cookie;

	fn authorization<'a, H: Http>(
		&'a self,
		_server: &'a Endpoint<H>,
	) -> BoxFuture<'a, Result<Option<String>, ErrorResponse>> {
		Box::pin(std::future::ready(Ok(None)))
	}

	fn refused<'a, H: Http>(
		&'a self,
		_server: &'a Endpoint<H>,
		_sent: Option<String>,
	) -> BoxFuture<'a, Result<bool, ErrorResponse>> {
		Box::pin(std::future::ready(Ok(false)))
	}

	// The cookie changed with the answer that signed in or out; the live
	// connection reconnects to carry the new one.
	fn keep(&self, _tokens: Option<Tokens>) -> BoxFuture<'_, Result<(), ErrorResponse>> {
		super::session_changed();
		Box::pin(std::future::ready(Ok(())))
	}

	fn forget(&self) -> BoxFuture<'_, ()> {
		super::session_changed();
		Box::pin(std::future::ready(()))
	}

	// The second step's token is in an `HttpOnly` cookie, too.
	fn hold_second_factor(&self, _token: Option<String>) {}

	fn second_factor(&self) -> Option<String> {
		None
	}
}

/// Sends requests with the browser's `fetch`.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
pub(crate) struct Fetch;

#[cfg(all(feature = "web", target_arch = "wasm32"))]
impl Http for Fetch {
	fn send(
		&self,
		request: super::protocol::HttpRequest,
	) -> BoxFuture<'static, Result<super::protocol::HttpResponse, ErrorResponse>> {
		// The browser runs one thread, so its futures needn't be `Send`.
		Box::pin(send_wrapper::SendWrapper::new(fetch(request)))
	}
}

#[cfg(all(feature = "web", target_arch = "wasm32"))]
async fn fetch(
	request: super::protocol::HttpRequest,
) -> Result<super::protocol::HttpResponse, ErrorResponse> {
	use wasm_bindgen::JsCast;
	use wasm_bindgen::JsValue;
	use wasm_bindgen_futures::JsFuture;

	let offline =
		|_: JsValue| super::protocol::error("network", "couldn't reach the server; try again");
	let init = web_sys::RequestInit::new();
	init.set_method(request.method.as_str());
	// The cookie goes along, and never leaves the page's origin.
	init.set_credentials(web_sys::RequestCredentials::SameOrigin);
	init.set_mode(web_sys::RequestMode::SameOrigin);
	let headers = web_sys::Headers::new().map_err(offline)?;

	for (name, value) in request.headers() {
		headers.set(name, value).map_err(offline)?;
	}

	init.set_headers(&headers);

	if let Some(body) = &request.body {
		init.set_body(&JsValue::from_str(body));
	}

	let window = web_sys::window().ok_or_else(|| {
		super::protocol::error("config", "the browser client needs a window to fetch from")
	})?;
	let response: web_sys::Response =
		JsFuture::from(window.fetch_with_str_and_init(&request.url, &init))
			.await
			.map_err(offline)?
			.dyn_into()
			.map_err(offline)?;
	let text = JsFuture::from(response.text().map_err(offline)?)
		.await
		.map_err(offline)?;

	Ok(super::protocol::HttpResponse {
		status: response.status(),
		body: text.as_string().unwrap_or_default().into_bytes(),
	})
}

/// The browser's passkeys and page: `navigator.credentials`, and
/// `location`.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
pub(crate) struct Browser;

#[cfg(all(feature = "web", target_arch = "wasm32"))]
thread_local! {
	/// Stops the passkey request that's waiting, if any. The browser allows
	/// one at a time, so starting another stops this one first.
	static WAITING: std::cell::RefCell<Option<web_sys::AbortController>> =
		const { std::cell::RefCell::new(None) };
}

#[cfg(all(feature = "web", target_arch = "wasm32"))]
impl Browser {
	/// A signal for a new passkey request, after stopping the one waiting.
	fn signal() -> Result<web_sys::AbortSignal, ErrorResponse> {
		let controller = web_sys::AbortController::new().map_err(|_| unavailable())?;
		let signal = controller.signal();
		WAITING.with(|waiting| {
			if let Some(previous) = waiting.borrow_mut().replace(controller) {
				previous.abort();
			}
		});
		Ok(signal)
	}

	fn credentials() -> Result<web_sys::CredentialsContainer, ErrorResponse> {
		let window = web_sys::window().ok_or_else(unavailable)?;
		Ok(window.navigator().credentials())
	}
}

#[cfg(all(feature = "web", target_arch = "wasm32"))]
fn unavailable() -> ErrorResponse {
	super::protocol::error("unsupported", "this browser can't use passkeys")
}

/// What a refused WebAuthn request means: the person said no, or the
/// browser can't.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
fn refused(error: &wasm_bindgen::JsValue) -> ErrorResponse {
	let name = js_sys::Reflect::get(error, &"name".into())
		.ok()
		.and_then(|name| name.as_string())
		.unwrap_or_default();

	match name.as_str() {
		"NotAllowedError" | "AbortError" => {
			super::protocol::error("cancelled", "the passkey request was cancelled")
		}
		"NotSupportedError" | "SecurityError" => unavailable(),
		_ => super::protocol::error("passkey_failed", "that passkey didn't work; try again"),
	}
}

/// Where the browser keeps how it signed in last, for the "Last used"
/// badge. It never leaves the device.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
const LAST_SIGN_IN: &str = "leptoskit.auth.last_sign_in";

/// Where the browser keeps the provider a sign-in left the page for, until
/// the page comes back.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
const LEAVING_FOR: &str = "leptoskit.auth.leaving_for";

/// The page's local storage, when the browser lets it have one.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
fn local_storage() -> Option<web_sys::Storage> {
	web_sys::window()?.local_storage().ok()?
}

#[cfg(all(feature = "web", target_arch = "wasm32"))]
fn stored(key: &str) -> Option<String> {
	local_storage()?.get_item(key).ok()?
}

/// Keeps `value` under `key`, or forgets it. A browser that refuses
/// storage, such as in some private windows, just doesn't remember.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
fn store(key: &str, value: Option<&str>) {
	if let Some(storage) = local_storage() {
		let _ = match value {
			Some(value) => storage.set_item(key, value),
			None => storage.remove_item(key),
		};
	}
}

#[cfg(all(feature = "web", target_arch = "wasm32"))]
impl super::protocol::Platform for Browser {
	fn create(
		&self,
		options: crate::CreationChallengeResponse,
	) -> BoxFuture<'static, Result<crate::RegisterPublicKeyCredential, ErrorResponse>> {
		Box::pin(send_wrapper::SendWrapper::new(async move {
			use wasm_bindgen::JsCast;

			let credentials = Self::credentials()?;
			let options = web_sys::CredentialCreationOptions::from(options);
			let signal: wasm_bindgen::JsValue = Self::signal()?.into();
			js_sys::Reflect::set(&options, &"signal".into(), &signal).map_err(|_| unavailable())?;
			let promise = credentials
				.create_with_options(&options)
				.map_err(|error| refused(&error))?;
			let credential = wasm_bindgen_futures::JsFuture::from(promise)
				.await
				.map_err(|error| refused(&error))?
				.dyn_into::<web_sys::PublicKeyCredential>()
				.map_err(|_| unavailable())?;
			Ok(crate::RegisterPublicKeyCredential::from(credential))
		}))
	}

	fn get(
		&self,
		options: crate::RequestChallengeResponse,
		autofill: bool,
	) -> BoxFuture<'static, Result<crate::PublicKeyCredential, ErrorResponse>> {
		Box::pin(send_wrapper::SendWrapper::new(async move {
			use wasm_bindgen::JsCast;

			if autofill && !conditional_mediation().await {
				return Err(unavailable());
			}

			let credentials = Self::credentials()?;
			let options = web_sys::CredentialRequestOptions::from(options);
			let signal: wasm_bindgen::JsValue = Self::signal()?.into();
			js_sys::Reflect::set(&options, &"signal".into(), &signal).map_err(|_| unavailable())?;
			let promise = credentials
				.get_with_options(&options)
				.map_err(|error| refused(&error))?;
			let credential = wasm_bindgen_futures::JsFuture::from(promise)
				.await
				.map_err(|error| refused(&error))?
				.dyn_into::<web_sys::PublicKeyCredential>()
				.map_err(|_| unavailable())?;
			Ok(crate::PublicKeyCredential::from(credential))
		}))
	}

	fn cancel(&self) {
		WAITING.with(|waiting| {
			if let Some(controller) = waiting.borrow_mut().take() {
				controller.abort();
			}
		});
	}

	fn open(&self, url: &str) -> Result<(), ErrorResponse> {
		web_sys::window()
			.ok_or_else(unavailable)?
			.location()
			.assign(url)
			.map_err(|_| super::protocol::error("network", "couldn't open the sign-in page"))
	}

	fn query(&self) -> Option<String> {
		web_sys::window()?.location().search().ok()
	}

	fn path(&self) -> Option<String> {
		web_sys::window()?.location().pathname().ok()
	}

	fn last_sign_in(&self) -> BoxFuture<'static, Option<String>> {
		Box::pin(std::future::ready(stored(LAST_SIGN_IN)))
	}

	fn remember_sign_in(&self, method: String) -> BoxFuture<'static, ()> {
		store(LAST_SIGN_IN, Some(&method));
		Box::pin(std::future::ready(()))
	}

	fn hold_sign_in(&self, provider: Option<&str>) {
		store(LEAVING_FOR, provider);
	}

	fn held_sign_in(&self) -> Option<String> {
		stored(LEAVING_FOR)
	}

	fn wallet_apps(&self) -> BoxFuture<'static, Result<Vec<super::WalletApp>, ErrorResponse>> {
		Box::pin(std::future::ready(super::wallet_standard::apps()))
	}

	fn sign_with_wallet(
		&self,
		wallet: String,
		input: crate::SiwsInput,
	) -> BoxFuture<'static, Result<crate::WalletProof, ErrorResponse>> {
		Box::pin(send_wrapper::SendWrapper::new(async move {
			super::wallet_standard::sign(&wallet, &input).await
		}))
	}

	fn signal_passkeys(&self, url: String) {
		// A browser without the Signal API isn't asked anything, and costs
		// the server nothing.
		if signal_method("signalAllAcceptedCredentials").is_none() {
			return;
		}

		wasm_bindgen_futures::spawn_local(async move {
			let request = super::protocol::HttpRequest {
				method: super::protocol::Method::Get,
				url,
				authorization: None,
				device: None,
				human: None,
				native: false,
				body: None,
			};
			let Ok(response) = fetch(request).await else {
				return;
			};
			let Ok(signals) = super::protocol::decode::<crate::PasskeySignals>(&response) else {
				return;
			};
			let accepted = signals
				.credential_ids
				.iter()
				.map(|id| wasm_bindgen::JsValue::from_str(id))
				.collect::<js_sys::Array>();

			for user_id in &signals.user_ids {
				signal(
					"signalAllAcceptedCredentials",
					&[
						("rpId", signals.rp_id.as_str().into()),
						("userId", user_id.as_str().into()),
						("allAcceptedCredentialIds", accepted.clone().into()),
					],
				);
				signal(
					"signalCurrentUserDetails",
					&[
						("rpId", signals.rp_id.as_str().into()),
						("userId", user_id.as_str().into()),
						("name", signals.name.as_str().into()),
						("displayName", signals.name.as_str().into()),
					],
				);
			}
		});
	}

	fn forget_passkey(&self, rp_id: &str, credential_id: &str) {
		signal(
			"signalUnknownCredential",
			&[
				("rpId", rp_id.into()),
				("credentialId", credential_id.into()),
			],
		);
	}

	fn prove_human(
		&self,
		challenge: crate::HumanChallenge,
		action: crate::HumanAction,
	) -> BoxFuture<'static, Option<String>> {
		Box::pin(send_wrapper::SendWrapper::new(async move {
			if challenge.kind != "turnstile" {
				return None;
			}

			super::turnstile::run(&challenge.site_key, action.as_str()).await
		}))
	}

	fn upgrade_to_passkey(&self, options_url: String, finish_url: String) {
		wasm_bindgen_futures::spawn_local(async move {
			use super::protocol::HttpRequest;
			use super::protocol::Method;

			// A browser that can't save one on its own isn't asked anything.
			if !capable("conditionalCreate").await {
				return;
			}

			let Ok(response) = fetch(HttpRequest {
				method: Method::Post,
				url: options_url,
				authorization: None,
				device: None,
				human: None,
				native: false,
				body: None,
			})
			.await
			else {
				return;
			};
			let Ok(options) =
				super::protocol::decode::<crate::CreationChallengeResponse>(&response)
			else {
				return;
			};
			let rp_id = options.public_key.rp.id.clone();
			// The email field's passkey suggestions may still be waiting,
			// and a browser makes one request at a time.
			Self.cancel();
			// The password manager declines quietly unless the person just
			// used a password it filled in: nothing to tell them.
			let Ok(credential) = conditional_create(options).await else {
				return;
			};
			let id = credential.id.clone();
			let body = super::protocol::json(&crate::AddPasskey {
				credential,
				name: None,
			});
			let kept = fetch(HttpRequest {
				method: Method::Post,
				url: finish_url,
				authorization: None,
				device: None,
				human: None,
				native: false,
				body: Some(body),
			})
			.await
			.and_then(|response| super::protocol::decode::<crate::PasskeyInfo>(&response));

			// The password manager has a passkey the server didn't keep, so
			// it shouldn't offer it.
			if kept.is_err() {
				signal(
					"signalUnknownCredential",
					&[
						("rpId", rp_id.as_str().into()),
						("credentialId", id.as_str().into()),
					],
				);
			}
		});
	}
}

/// Asks the password manager to save a passkey for `options` on its own:
/// `navigator.credentials.create` with `mediation: "conditional"`.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
async fn conditional_create(
	options: crate::CreationChallengeResponse,
) -> Result<crate::RegisterPublicKeyCredential, ErrorResponse> {
	use wasm_bindgen::JsCast;

	let credentials = Browser::credentials()?;
	let options = web_sys::CredentialCreationOptions::from(options);
	js_sys::Reflect::set(&options, &"mediation".into(), &"conditional".into())
		.map_err(|_| unavailable())?;
	let promise = credentials
		.create_with_options(&options)
		.map_err(|error| refused(&error))?;
	let credential = wasm_bindgen_futures::JsFuture::from(promise)
		.await
		.map_err(|error| refused(&error))?
		.dyn_into::<web_sys::PublicKeyCredential>()
		.map_err(|_| unavailable())?;
	Ok(crate::RegisterPublicKeyCredential::from(credential))
}

/// Whether the browser says it can do `capability`, from
/// `PublicKeyCredential.getClientCapabilities()`, which Chrome and Edge 133,
/// and Safari 17.4, answer.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
async fn capable(capability: &str) -> bool {
	let Some((class, method)) = signal_method("getClientCapabilities") else {
		return false;
	};
	let Ok(promise) = method.call0(&class) else {
		return false;
	};
	let Ok(promise) = wasm_bindgen::JsCast::dyn_into::<js_sys::Promise>(promise) else {
		return false;
	};
	wasm_bindgen_futures::JsFuture::from(promise)
		.await
		.ok()
		.and_then(|capabilities| js_sys::Reflect::get(&capabilities, &capability.into()).ok())
		.and_then(|capable| capable.as_bool())
		.unwrap_or(false)
}

/// `PublicKeyCredential`'s static method `name`, where the browser has it,
/// such as the Signal API's, which Chrome and Edge 132, and Safari 26, have.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
fn signal_method(name: &str) -> Option<(wasm_bindgen::JsValue, js_sys::Function)> {
	let window = web_sys::window()?;
	let class = js_sys::Reflect::get(&window, &"PublicKeyCredential".into()).ok()?;
	let method = js_sys::Reflect::get(&class, &name.into()).ok()?;
	let method = wasm_bindgen::JsCast::dyn_into::<js_sys::Function>(method).ok()?;
	Some((class, method))
}

/// Calls the Signal API method `name` with `fields`, without waiting: what
/// the passkey manager does with it is up to it, and a refusal changes
/// nothing here.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
fn signal(name: &str, fields: &[(&str, wasm_bindgen::JsValue)]) {
	let Some((class, method)) = signal_method(name) else {
		return;
	};
	let options = js_sys::Object::new();

	for (key, value) in fields {
		if js_sys::Reflect::set(&options, &(*key).into(), value).is_err() {
			return;
		}
	}

	if let Ok(promise) = method.call1(&class, &options)
		&& let Ok(promise) = wasm_bindgen::JsCast::dyn_into::<js_sys::Promise>(promise)
	{
		wasm_bindgen_futures::spawn_local(async move {
			drop(wasm_bindgen_futures::JsFuture::from(promise).await);
		});
	}
}

/// Whether the browser offers passkeys in autofill:
/// `PublicKeyCredential.isConditionalMediationAvailable()`.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
async fn conditional_mediation() -> bool {
	let Some(window) = web_sys::window() else {
		return false;
	};
	let Ok(class) = js_sys::Reflect::get(&window, &"PublicKeyCredential".into()) else {
		return false;
	};
	let Ok(check) = js_sys::Reflect::get(&class, &"isConditionalMediationAvailable".into()) else {
		return false;
	};
	let Ok(check) = wasm_bindgen::JsCast::dyn_into::<js_sys::Function>(check) else {
		return false;
	};
	let Ok(promise) = check.call0(&class) else {
		return false;
	};
	let Ok(promise) = wasm_bindgen::JsCast::dyn_into::<js_sys::Promise>(promise) else {
		return false;
	};
	wasm_bindgen_futures::JsFuture::from(promise)
		.await
		.ok()
		.and_then(|available| available.as_bool())
		.unwrap_or(false)
}
