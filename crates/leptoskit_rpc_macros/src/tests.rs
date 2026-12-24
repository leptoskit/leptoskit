//! Expansion snapshots in both registration modes, and the diagnostics
//! `#[api]` gives for what no generated client could call.

use proc_macro2::TokenStream;
use quote::ToTokens;
use quote::quote;

use super::Build;
use super::argument_docs;
use super::expand;

/// A build of a crate that declares a `service` feature, as a service's own
/// crate does.
fn build(server: bool) -> Build {
	Build {
		server,
		declares_service: || true,
		server_feature: || Ok(None),
	}
}

/// A build of a crate without a `service` feature, as an app that only calls
/// a service is.
fn build_without_service(server: bool) -> Build {
	Build {
		server,
		declares_service: || false,
		server_feature: || Ok(None),
	}
}

/// A build of an app crate that keeps its own operations behind its
/// `server` feature, as `[package.metadata.leptoskit.rpc] server-feature`
/// names it.
fn build_with_server_feature(server: bool) -> Build {
	Build {
		server,
		declares_service: || false,
		server_feature: || Ok(Some("server".to_owned())),
	}
}

/// Pretty-prints an expansion. prettyplease leaves macro bodies as raw
/// tokens, so the registration — an `inventory::submit!` of one descriptor —
/// is unfolded into `static REGISTERED: ApiFnDescriptor = ...;` to read as
/// Rust.
fn pretty(tokens: TokenStream) -> String {
	let mut file = syn::parse2::<syn::File>(tokens).expect("valid Rust");

	for item in &mut file.items {
		let syn::Item::Macro(registration) = item else {
			continue;
		};
		let path = registration.mac.path.to_token_stream().to_string();

		if path.ends_with("__require_db") || path.ends_with("__require_streams") {
			continue;
		}

		assert!(
			path.ends_with("__private :: inventory :: submit"),
			"registrations go through the re-exported inventory: {path}"
		);

		let descriptor: syn::ExprStruct = registration.mac.parse_body().expect("one descriptor");
		let ty = &descriptor.path;
		*item = syn::parse_quote!(static REGISTERED: #ty = #descriptor;);
	}

	prettyplease::unparse(&file)
}

/// The server build's expansion: the rewritten function and its
/// registration. Also checks the client build expands to the same function
/// without the registration.
fn expansion(args: TokenStream, item: TokenStream) -> String {
	let server = expand(args.clone(), item.clone(), true).expect("the server build expands");
	let client =
		syn::parse2::<syn::File>(expand(args, item, false).expect("the client build expands"))
			.expect("valid Rust");
	assert_eq!(
		client.items.len(),
		1,
		"the client build only rewrites the function"
	);
	let server_function = syn::parse2::<syn::File>(server.clone())
		.expect("valid Rust")
		.items[0]
		.to_token_stream()
		.to_string();
	assert_eq!(
		client.items[0].to_token_stream().to_string(),
		server_function,
		"both builds rewrite the function the same way"
	);
	pretty(server)
}

/// The error `#[api(args)]` gives on `item`, both parsed from source so the
/// span points at real text: the message, and the text the span covers.
fn error(args: &str, item: &str) -> (String, String) {
	let args: TokenStream = args.parse().expect("argument tokens");
	let item: TokenStream = item.parse().expect("item tokens");
	let error = expand(args, item, true).expect_err("an error");
	let underlined = error.span().source_text().unwrap_or_default();
	(error.to_string(), underlined)
}

#[test]
fn bare_server_functions_get_the_function_name_as_endpoint() {
	insta::assert_snapshot!(expansion(
		TokenStream::new(),
		quote! {
			/// Lists todos.
			#[server]
			pub async fn list_todos(
				filter: TodoFilter,
				limit: Option<u32>,
			) -> Result<Vec<Todo>, ServerFnError> {
				Ok(Vec::new())
			}
		}
	));
}

#[test]
fn client_builds_register_nothing() {
	let output = pretty(
		expand(
			TokenStream::new(),
			quote! {
				#[server]
				pub async fn ping() -> Result<(), ServerFnError> {
					Ok(())
				}
			},
			false,
		)
		.expect("expands"),
	);
	insta::assert_snapshot!(output);
	assert!(!output.contains("inventory"), "{output}");
}

#[test]
fn a_prefix_keeps_its_place_and_gains_an_endpoint() {
	insta::assert_snapshot!(expansion(
		TokenStream::new(),
		quote! {
			#[server(prefix = "/v1", input = GetUrl)]
			pub async fn get_todo(id: u64) -> Result<Option<Todo>, ServerFnError> {
				Ok(None)
			}
		}
	));
}

#[test]
fn a_trailing_comma_does_not_double_up() {
	let output = expansion(
		TokenStream::new(),
		quote! {
			#[server(prefix = "/v1",)]
			pub async fn ping() -> Result<(), ServerFnError> {
				Ok(())
			}
		},
	);
	assert!(
		output.contains(r#"#[server(prefix = "/v1", endpoint = "ping")]"#),
		"{output}"
	);
	insta::assert_snapshot!(output);
}

#[test]
fn explicit_endpoints_are_kept() {
	insta::assert_snapshot!(expansion(
		TokenStream::new(),
		quote! {
			#[leptos::server(prefix = "/v1", endpoint = "events", protocol = Http<PostUrl, Json>)]
			pub async fn old_events(since: u64) -> Result<Vec<Event>, ServerFnError> {
				Ok(Vec::new())
			}
		}
	));
}

#[test]
fn positional_attributes_with_an_endpoint_are_left_alone() {
	insta::assert_snapshot!(expansion(
		TokenStream::new(),
		quote! {
			#[server(LegacyPing, "/legacy", "GetJson", "ping")]
			pub async fn legacy_ping() -> Result<u8, ServerFnError> {
				Ok(1)
			}
		}
	));
}

#[test]
fn options_name_tag_and_crate() {
	let output = expansion(
		quote!(
			name = "events_since",
			tag = "events",
			tag = "legacy",
			crate = "leptoskit::rpc"
		),
		quote! {
			#[server]
			pub async fn old_events(since: u64) -> Result<Vec<Event>, ServerFnError> {
				Ok(Vec::new())
			}
		},
	);
	assert!(
		output.contains(r#"#[server(endpoint = "events_since")]"#),
		"`name` sets the route: {output}"
	);
	insta::assert_snapshot!(output);
}

#[test]
fn scopes_are_registered_as_names() {
	let output = expansion(
		quote!(scope = Scope::PostsRead, scope = "posts:write"),
		quote! {
			#[server]
			pub async fn edit_post(id: u64) -> Result<(), ServerFnError> {
				Ok(())
			}
		},
	);
	assert!(
		output.contains(r#"scopes: &[(Scope::PostsRead).as_str(), "posts:write"]"#),
		"{output}"
	);
}

#[test]
fn scope_literals_must_be_scope_names() {
	let (message, underlined) = error(
		r#"scope = "posts read""#,
		"#[server] pub async fn ping() -> Result<(), ServerFnError> {}",
	);
	assert!(message.contains("printable ASCII"), "{message}");
	assert_eq!(underlined, r#""posts read""#);
}

#[test]
fn internal_functions_say_so() {
	let output = expansion(
		quote!(internal),
		quote! {
			#[server]
			pub async fn flush_caches() -> Result<(), ServerFnError> {
				Ok(())
			}
		},
	);
	assert!(output.contains("internal: true"), "{output}");
}

#[test]
fn the_arguments_section_moves_onto_the_arguments() {
	insta::assert_snapshot!(expansion(
		TokenStream::new(),
		quote! {
			/// Lists todos.
			///
			/// Newest first.
			///
			/// # Arguments
			///
			/// * `filter` - Which todos to list.
			/// * `limit` - How many to return; the server caps it
			///   at a hundred.
			/// * `type` - Loses to the doc comment on the argument.
			///
			/// # Errors
			///
			/// When the database is down.
			#[server]
			pub async fn list_todos(
				filter: TodoFilter,
				limit: Option<u32>,
				/// Overrides the section.
				r#type: Option<String>,
			) -> Result<Vec<Todo>, ServerFnError> {
				Ok(Vec::new())
			}
		}
	));
}

#[test]
fn argument_attributes_default_rename_and_skip() {
	let output = expansion(
		TokenStream::new(),
		quote! {
			#[server(input = Json)]
			pub async fn create_todo(
				title: String,
				#[server(default)] tags: Vec<String>,
				#[server(default = "Vec::new")] notes: Vec<String>,
				#[server(rename = "dueAt")] due_at: Option<u64>,
				#[server(skip)] trace: Option<String>,
			) -> Result<Todo, ServerFnError> {
				unimplemented!()
			}
		},
	);
	assert!(
		!output.contains(r#"name: "trace""#),
		"skipped arguments are not published: {output}"
	);
	insta::assert_snapshot!(output);
}

#[test]
fn deprecated_functions_say_so() {
	let output = expansion(
		TokenStream::new(),
		quote! {
			#[deprecated = "use the events stream"]
			#[server]
			pub async fn old_events() -> Result<(), ServerFnError> {
				Ok(())
			}
		},
	);
	assert!(output.contains("deprecated: true"), "{output}");
	insta::assert_snapshot!(output);
}

#[test]
fn raw_argument_names_are_unraw_on_the_wire() {
	let output = expansion(
		TokenStream::new(),
		quote! {
			#[server]
			pub async fn find(r#match: String) -> Result<(), ServerFnError> {
				Ok(())
			}
		},
	);
	assert!(output.contains(r#"name: "match""#), "{output}");
	assert!(!output.contains("r#match\""), "{output}");
}

#[test]
fn custom_wrappers_register_the_wrapped_struct() {
	let output = expansion(
		TokenStream::new(),
		quote! {
			#[server(custom = Traced)]
			pub async fn ping() -> Result<(), ServerFnError> {
				Ok(())
			}
		},
	);
	assert!(
		output.contains("<Traced<Ping> as ::leptoskit_rpc::__private::ServerFn>::PATH"),
		"{output}"
	);
	insta::assert_snapshot!(output);
}

#[test]
fn http_protocols_are_published() {
	assert!(
		expand(
			TokenStream::new(),
			quote! {
				#[server(protocol = server_fn::Http<server_fn::codec::GetUrl, server_fn::codec::Json>)]
				pub async fn ping() -> Result<(), ServerFnError> {
					Ok(())
				}
			},
			true,
		)
		.is_ok()
	);
}

#[test]
fn wrapped_argument_entries_keep_every_line() {
	let docs = "Lists.\n\n# Arguments\n\n* `limit` - How many to return; the server\n  caps it at \
	            a hundred.\n* `filter` - Which ones.\n`raw` - Without a bullet.\n\nTrailing \
	            prose.\n\n# Examples\n\n* `limit` - Not an argument.";
	let arguments = argument_docs(docs);
	assert_eq!(
		arguments["limit"],
		"How many to return; the server caps it at a hundred."
	);
	assert_eq!(arguments["filter"], "Which ones.");
	assert_eq!(arguments["raw"], "Without a bullet.");
	assert_eq!(arguments.len(), 3, "{arguments:?}");
}

// ---- diagnostics
// -------------------------------------------------------------
#[test]
fn a_missing_server_attribute_points_at_the_function() {
	let (message, underlined) = error("", "pub async fn ping() -> Result<(), ServerFnError> {}");
	assert!(
		message.contains("must be placed above #[server]"),
		"{message}"
	);
	assert_eq!(underlined, "ping");
}

#[test]
fn raw_function_names_are_rejected_with_the_way_out() {
	let (message, underlined) = error(
		"",
		"#[server] pub async fn r#type() -> Result<(), ServerFnError> {}",
	);
	assert!(
		message.contains(r#"publish it as `type` with #[api(name = "type")]"#),
		"{message}"
	);
	assert_eq!(underlined, "r#type");
}

#[test]
fn unknown_options_are_rejected() {
	let (message, underlined) = error(
		"internal, public",
		"#[server] pub async fn ping() -> Result<(), ServerFnError> {}",
	);
	assert!(message.contains("unknown #[api] option"), "{message}");
	assert_eq!(underlined, "public");
}

#[test]
fn names_must_be_strings_and_route_segments() {
	let (message, underlined) = error(
		"name = 1",
		"#[server] pub async fn ping() -> Result<(), ServerFnError> {}",
	);
	assert_eq!(message, "`name` expects a string literal");
	assert_eq!(underlined, "1");

	let (message, underlined) = error(
		r#"name = "todos/list""#,
		"#[server] pub async fn ping() -> Result<(), ServerFnError> {}",
	);
	assert!(message.contains("becomes the route"), "{message}");
	assert_eq!(underlined, r#""todos/list""#);

	let (message, underlined) = error(
		r#"name = "a", name = "b""#,
		"#[server] pub async fn ping() -> Result<(), ServerFnError> {}",
	);
	assert_eq!(message, "`name` is given twice");
	assert_eq!(underlined, r#"name = "b""#);
}

#[test]
fn a_bad_crate_path_is_rejected() {
	let (message, underlined) = error(
		r#"crate = "leptoskit::""#,
		"#[server] pub async fn ping() -> Result<(), ServerFnError> {}",
	);
	assert!(message.contains("the path to `leptoskit_rpc`"), "{message}");
	assert_eq!(underlined, r#""leptoskit::""#);
}

#[test]
fn receivers_and_patterns_are_rejected() {
	let (message, underlined) = error(
		"",
		"#[server] pub async fn ping(&self) -> Result<(), ServerFnError> {}",
	);
	assert_eq!(message, "server functions cannot take `self`");
	assert_eq!(underlined, "&self");

	let (message, underlined) = error(
		"",
		"#[server] pub async fn ping((a, b): (u8, u8)) -> Result<(), ServerFnError> {}",
	);
	assert!(message.contains("destructuring patterns"), "{message}");
	assert_eq!(underlined, "(a, b)");

	let (message, underlined) = error(
		"",
		"#[server] pub async fn ping(_: u8) -> Result<(), ServerFnError> {}",
	);
	assert!(
		message.contains("needs a name for every argument"),
		"{message}"
	);
	assert_eq!(underlined, "_");
}

#[test]
fn websocket_protocols_are_rejected_at_the_codec() {
	let (message, underlined) = error(
		"",
		"#[server(protocol = Websocket<JsonEncoding, JsonEncoding>)] pub async fn chat(input: \
		 BoxedStream<String, ServerFnError>) -> Result<BoxedStream<String, ServerFnError>, \
		 ServerFnError> {}",
	);
	assert!(
		message.contains("cannot publish a `Websocket` server function"),
		"{message}"
	);
	assert_eq!(underlined, "Websocket");
}

#[test]
fn streaming_encodings_are_rejected_wherever_they_appear() {
	let (message, underlined) = error(
		"",
		"#[server(output = StreamingText)] pub async fn tail() -> Result<TextStream, \
		 ServerFnError> {}",
	);
	assert!(message.contains("streaming encodings"), "{message}");
	assert_eq!(underlined, "StreamingText");

	let (message, underlined) = error(
		"",
		"#[server(protocol = Http<codec::Streaming, Json>)] pub async fn upload(data: ByteStream) \
		 -> Result<(), ServerFnError> {}",
	);
	assert!(message.contains("`Streaming`"), "{message}");
	assert_eq!(underlined, "Streaming");

	let (message, underlined) = error(
		"",
		"#[server(input = MultipartFormData)] pub async fn upload(data: MultipartData) -> \
		 Result<(), ServerFnError> {}",
	);
	assert!(message.contains("multipart forms"), "{message}");
	assert_eq!(underlined, "MultipartFormData");
}

#[test]
fn name_value_server_attributes_are_rejected() {
	let (message, underlined) = error(
		"",
		r#"#[server = "x"] pub async fn ping() -> Result<(), ServerFnError> {}"#,
	);
	assert_eq!(message, "expected #[server] or #[server(...)]");
	assert_eq!(underlined, r#"server = "x""#);
}

#[test]
fn positional_attributes_need_an_endpoint() {
	let (message, underlined) = error(
		"",
		r#"#[server(Ping, "/api")] pub async fn ping() -> Result<(), ServerFnError> {}"#,
	);
	assert!(message.contains("needs its fourth argument"), "{message}");
	assert_eq!(underlined, r#"#[server(Ping, "/api")]"#);
}

#[test]
fn flattened_arguments_are_rejected() {
	let (message, underlined) = error(
		"",
		"#[server] pub async fn search(#[server(flatten)] query: Query) -> Result<(), \
		 ServerFnError> {}",
	);
	assert!(message.contains("`#[server(flatten)]`"), "{message}");
	assert_eq!(underlined, "flatten");
}

#[test]
fn malformed_server_arguments_are_reported() {
	let (message, _) = error(
		"",
		"#[server(prefix = 1)] pub async fn ping() -> Result<(), ServerFnError> {}",
	);
	assert!(message.contains("expected string literal"), "{message}");
	let (message, underlined) = error(
		"",
		"#[server(+)] pub async fn ping() -> Result<(), ServerFnError> {}",
	);
	assert_eq!(message, "unexpected token in #[server] arguments");
	assert_eq!(underlined, "+");
}

mod operations {
	use proc_macro2::TokenStream;
	use quote::quote;

	use super::build;
	use super::build_with_server_feature;
	use super::build_without_service;
	use super::pretty;
	use crate::expand as api;
	use crate::expand_in as api_in;
	use crate::operation::OperationKind;
	use crate::operation::expand;

	fn query(args: TokenStream, item: TokenStream, server: bool) -> String {
		pretty(expand(OperationKind::Query, args, item, build(server)).expect("expands"))
	}

	fn mutation(args: TokenStream, item: TokenStream, server: bool) -> String {
		pretty(expand(OperationKind::Mutation, args, item, build(server)).expect("expands"))
	}

	/// The error an operation macro gives, with the text its span covers.
	fn error(kind: OperationKind, args: &str, item: &str) -> (String, String) {
		let args: TokenStream = args.parse().expect("argument tokens");
		let item: TokenStream = item.parse().expect("item tokens");
		let error = expand(kind, args, item, build(true)).expect_err("an error");
		let underlined = error.span().source_text().unwrap_or_default();
		(error.to_string(), underlined)
	}

	/// The error `#[api]` gives above an operation.
	fn api_error(args: &str, item: &str) -> (String, String) {
		let args: TokenStream = args.parse().expect("argument tokens");
		let item: TokenStream = item.parse().expect("item tokens");
		let error = api(args, item, true).expect_err("an error");
		let underlined = error.span().source_text().unwrap_or_default();
		(error.to_string(), underlined)
	}

	fn messages() -> TokenStream {
		quote! {
			/// The latest messages in a channel.
			pub async fn messages(
				cx: &rpc::QueryCx,
				/// Which channel.
				channel: Id<Channel>,
				#[serde(default)]
				limit: Option<u32>,
			) -> rpc::Result<Vec<PublicMessage>> {
				Ok(Vec::new())
			}
		}
	}

	#[test]
	fn a_query_is_a_struct_everywhere_and_a_body_on_the_server() {
		let client = query(TokenStream::new(), messages(), false);
		assert!(!client.contains("async fn messages"), "{client}");
		assert!(!client.contains("inventory"), "{client}");
		insta::assert_snapshot!("query_client", client);

		let server = query(TokenStream::new(), messages(), true);
		assert!(server.contains("async fn messages"), "{server}");
		insta::assert_snapshot!("query_server", server);
	}

	#[test]
	fn limits_become_the_registrations_limits() {
		let server = query(
			quote!(rate_limit = 10 / 1m, timeout = 5s, max_body = 64KiB),
			messages(),
			true,
		);
		let compact: String = server.split_whitespace().collect();
		assert!(
			compact.contains(
				"limits:::leptoskit_rpc::server::OperationLimits::NONE.\
				 with_rate(::leptoskit_rpc::server::Rate::new(10,\
				 ::core::time::Duration::from_millis(60000u64))).\
				 with_timeout(::core::time::Duration::from_millis(5000u64)).with_max_body(65536)"
			),
			"{server}"
		);

		let action = pretty(
			expand(
				OperationKind::Action,
				quote!(max_body = 2MiB),
				quote! {
					pub async fn upload(cx: &rpc::ActionCx) -> rpc::Result<()> {
						Ok(())
					}
				},
				build(true),
			)
			.expect("an action"),
		);
		let compact: String = action.split_whitespace().collect();
		assert!(compact.contains("with_max_body(2097152)"), "{action}");

		let job = pretty(
			expand(
				OperationKind::Job,
				quote!(timeout = 30s),
				quote! {
					pub async fn send(cx: &rpc::JobCx) -> rpc::Result<()> {
						Ok(())
					}
				},
				build(true),
			)
			.expect("a job"),
		);
		// A job's timeout is the job's own, not a client call's.
		assert!(!job.contains("OperationLimits"), "{job}");
	}

	#[test]
	fn a_service_operation_keeps_its_body_only_in_the_service_build() {
		let client = query(quote!(service = "analytics"), messages(), false);
		assert!(
			client.contains("const SERVICE") && client.contains("\"analytics\""),
			"{client}"
		);
		assert!(!client.contains("async fn messages"), "{client}");
		insta::assert_snapshot!("service_query_client", client);

		let server = query(quote!(service = "analytics"), messages(), true);
		assert!(
			server.contains(
				"#[cfg(feature = \"service\")]\n/// The latest messages in a \
				 channel.\n#[allow(clippy::unused_async)]\npub async fn messages"
			),
			"{server}"
		);
		assert!(
			server.contains("#[cfg(not(feature = \"service\"))]"),
			"{server}"
		);
		assert!(server.contains("RemoteCx"), "{server}");
		insta::assert_snapshot!("service_query_server", server);

		let mutation = mutation(
			quote!(service = "event-store", retries = 2),
			quote! {
				pub async fn capture(cx: &rpc::MutationCx, event: String) -> rpc::Result<()> {
					Ok(())
				}
			},
			true,
		);
		assert!(mutation.contains("\"event-store\""), "{mutation}");
		assert!(mutation.contains("const RETRIES: u32 = 2;"), "{mutation}");
		// The service's own build registers it as the service's.
		let compact: String = mutation.split_whitespace().collect();
		assert!(
			compact.contains("service:<Captureas::leptoskit_rpc::Operation>::SERVICE"),
			"{mutation}"
		);

		let action = pretty(
			expand(
				OperationKind::Action,
				quote!(service = "analytics"),
				quote! {
					pub async fn export(cx: &rpc::ActionCx) -> rpc::Result<()> { Ok(()) }
				},
				build(true),
			)
			.expect("expands"),
		);
		assert!(action.contains("Kind::Action"), "{action}");
		assert!(action.contains("RemoteCx"), "{action}");
	}

	#[test]
	fn a_crate_without_a_service_feature_gets_the_stub_without_a_cfg() {
		// An app that only calls a service declares no `service` feature, so
		// a `cfg` naming one would only draw check-cfg's warning. Its server
		// build gets what that `cfg` would have picked: the stub.
		let expanded = |kind, item| {
			pretty(
				expand(
					kind,
					quote!(service = "analytics"),
					item,
					build_without_service(true),
				)
				.expect("expands"),
			)
		};
		let job = quote! {
			pub async fn roll_up(cx: &rpc::JobCx) -> rpc::Result<u32> {
				Ok(0)
			}
		};
		let stream = quote! {
			pub async fn tail(cx: &rpc::QueryCx) -> rpc::Result<impl Stream<Item = u32>> {
				Ok(futures::stream::empty())
			}
		};

		for (kind, item, stub) in [
			(OperationKind::Query, messages(), "remote_error"),
			(OperationKind::Job, job, "__remote_job_run!()"),
			(OperationKind::Stream, stream, "__remote_stream_pump!()"),
		] {
			let server = expanded(kind, item);
			assert!(!server.contains("feature = \"service\""), "{server}");
			assert!(!server.contains("inventory"), "{server}");
			assert!(!server.contains("pub async fn"), "{server}");
			assert!(server.contains(stub), "{server}");
		}

		// The client build never had the `cfg`.
		let client = pretty(
			expand(
				OperationKind::Query,
				quote!(service = "analytics"),
				messages(),
				build_without_service(false),
			)
			.expect("expands"),
		);
		assert_eq!(
			client,
			query(quote!(service = "analytics"), messages(), false)
		);
		// Nor does an operation of the crate's own.
		assert_eq!(
			pretty(
				expand(
					OperationKind::Query,
					TokenStream::new(),
					messages(),
					build_without_service(true),
				)
				.expect("expands"),
			),
			query(TokenStream::new(), messages(), true)
		);
	}

	#[test]
	fn api_publishes_a_service_operation_under_its_prefix() {
		let published = pretty(
			api(
				TokenStream::new(),
				quote! {
					#[rpc::query(service = "analytics")]
					pub async fn summary(cx: &rpc::QueryCx, days: u32) -> rpc::Result<u32> {
						Ok(days)
					}
				},
				true,
			)
			.expect("expands"),
		);
		// The descriptor is printed token by token: compare without spaces.
		let compact: String = published.split_whitespace().collect();
		assert!(
			compact.contains(r#"path:"/_leptoskit/services/analytics/rpc/summary""#),
			"{published}"
		);
		assert!(
			compact.contains(r#"service:::core::option::Option::Some("analytics")"#),
			"{published}"
		);
		assert!(
			published.contains(r#"#[rpc::query(service = "analytics")]"#),
			"{published}"
		);
	}

	#[test]
	fn an_app_operation_keeps_its_body_behind_the_crates_server_feature() {
		// A crate that names a server feature keeps its own operations'
		// bodies and registrations behind it, so a build that links it for
		// the client only, with `leptoskit_rpc/server` on for another
		// crate's sake, neither compiles nor serves them.
		let server = pretty(
			expand(
				OperationKind::Query,
				TokenStream::new(),
				messages(),
				build_with_server_feature(true),
			)
			.expect("expands"),
		);
		assert!(
			server.contains(
				"#[cfg(feature = \"server\")]\n/// The latest messages in a \
				 channel.\n#[allow(clippy::unused_async)]\npub async fn messages"
			),
			"{server}"
		);
		assert!(
			server.contains("#[cfg(not(feature = \"server\"))]"),
			"{server}"
		);
		assert!(!server.contains("remote_error"), "{server}");
		insta::assert_snapshot!("app_query_behind_server_feature", server);

		// Every registration is behind the feature.
		let file: syn::File = syn::parse_str(&server).expect("valid Rust");

		for item in &file.items {
			let text = quote::ToTokens::to_token_stream(item).to_string();

			if text.contains("inventory") {
				assert!(text.starts_with("# [cfg (feature = \"server\")]"), "{text}");
			}
		}

		// The client build has no `cfg` to add.
		let client = pretty(
			expand(
				OperationKind::Query,
				TokenStream::new(),
				messages(),
				build_with_server_feature(false),
			)
			.expect("expands"),
		);
		assert_eq!(client, query(TokenStream::new(), messages(), false));

		// A service's operation still follows the `service` feature.
		let service = pretty(
			expand(
				OperationKind::Query,
				quote!(service = "analytics"),
				messages(),
				build_with_server_feature(true),
			)
			.expect("expands"),
		);
		assert!(!service.contains("feature = \"server\""), "{service}");
	}

	#[test]
	fn a_server_feature_the_manifest_does_not_declare_is_an_error() {
		let error = expand(
			OperationKind::Query,
			TokenStream::new(),
			messages(),
			super::Build {
				server: true,
				declares_service: || false,
				server_feature: || Err("names `sever`".to_owned()),
			},
		)
		.expect_err("an error");
		assert!(error.to_string().contains("`sever`"), "{error}");
	}

	#[test]
	fn api_describes_an_app_operation_only_behind_the_server_feature() {
		let item = quote! {
			#[rpc::query]
			pub async fn summary(cx: &rpc::QueryCx, days: u32) -> rpc::Result<u32> {
				Ok(days)
			}
		};
		let gated = pretty(
			api_in(TokenStream::new(), item.clone(), true, || {
				Ok(Some("server".to_owned()))
			})
			.expect("expands"),
		);
		assert!(
			gated.contains("#[cfg(feature = \"server\")]\n#[allow(deprecated)]\nconst _"),
			"{gated}"
		);

		let ungated = pretty(api_in(TokenStream::new(), item, true, || Ok(None)).expect("expands"));
		assert!(!ungated.contains("cfg(feature"), "{ungated}");
	}

	#[test]
	fn api_keeps_an_operations_scopes() {
		// A third party's access token reaches only routes that name a
		// scope, so an operation's scopes must reach its description.
		let published = pretty(
			api(
				quote!(scope = Scope::CloudRead, scope = "cloud:write"),
				quote! {
					#[rpc::query]
					pub async fn summary(cx: &rpc::QueryCx) -> rpc::Result<u32> {
						Ok(0)
					}
				},
				true,
			)
			.expect("expands"),
		);
		let compact: String = published.split_whitespace().collect();
		assert!(
			compact.contains(r#"scopes:&[(Scope::CloudRead).as_str(),"cloud:write"]"#),
			"{published}"
		);
	}

	#[test]
	fn a_service_is_named_like_a_services_table_entry() {
		let item = "pub async fn a(cx: &rpc::QueryCx) -> rpc::Result<()> { Ok(()) }";
		let (message, underlined) = error(OperationKind::Query, "service = \"Analytics\"", item);
		assert!(message.contains("a lowercase letter"), "{message}");
		assert_eq!(underlined, "\"Analytics\"");

		let (message, _) = error(
			OperationKind::Query,
			"service = \"a\", service = \"b\"",
			item,
		);
		assert!(message.contains("given twice"), "{message}");

		// The toolkit's own `rpc.*` names are served by every service, so a
		// service's operation can't take one.
		let (message, underlined) = error(
			OperationKind::Query,
			"service = \"a\", name = \"rpc.inbox\"",
			item,
		);
		assert!(message.contains("toolkit's own operations"), "{message}");
		assert_eq!(underlined, "\"rpc.inbox\"");
	}

	#[test]
	fn a_service_job_runs_only_in_the_service_build() {
		let job = quote! {
			/// Rolls up a day of events.
			pub async fn roll_up(cx: &rpc::JobCx, day: String) -> rpc::Result<u32> {
				Ok(0)
			}
		};
		let client = pretty(
			expand(
				OperationKind::Job,
				quote!(service = "analytics"),
				job.clone(),
				build(false),
			)
			.expect("expands"),
		);
		let compact: String = client.split_whitespace().collect();
		assert!(
			compact.contains("impl::leptoskit_rpc::JobforRollUp")
				&& compact.contains(
					r#"constSERVICE:::core::option::Option<&'staticstr>=::core::option::Option::Some("analytics""#
				),
			"{client}"
		);

		let server = pretty(
			expand(
				OperationKind::Job,
				quote!(service = "analytics"),
				job,
				build(true),
			)
			.expect("expands"),
		);
		let compact: String = server.split_whitespace().collect();
		// The service's build: the body, and a registration for its workers.
		assert!(
			compact.contains("service:<RollUpas::leptoskit_rpc::Job>::SERVICE"),
			"{server}"
		);
		// Every other build, such as the app's server: a stub that never
		// runs, and no registration.
		assert!(
			compact.contains("#[cfg(not(feature=\"service\"))]")
				&& compact.contains("::leptoskit_rpc::__remote_job_run!();"),
			"{server}"
		);
		insta::assert_snapshot!("service_job_server", server);
	}

	#[test]
	fn a_service_stream_is_served_only_by_the_service() {
		let stream = quote! {
			pub async fn tail(
				cx: &rpc::QueryCx,
			) -> rpc::Result<impl Stream<Item = u32>> {
				Ok(futures::stream::empty())
			}
		};
		let client = pretty(
			expand(
				OperationKind::Stream,
				quote!(service = "analytics"),
				stream.clone(),
				build(false),
			)
			.expect("expands"),
		);
		assert!(
			client.contains("StreamOperation for Tail") && client.contains("\"analytics\""),
			"{client}"
		);

		let server = pretty(
			expand(
				OperationKind::Stream,
				quote!(service = "analytics"),
				stream,
				build(true),
			)
			.expect("expands"),
		);
		let compact: String = server.split_whitespace().collect();
		assert!(
			compact.contains("service:<Tailas::leptoskit_rpc::StreamOperation>::SERVICE"),
			"{server}"
		);
		assert!(
			compact.contains("::leptoskit_rpc::__remote_stream_pump!();"),
			"{server}"
		);
		assert!(compact.contains("#[cfg(feature=\"service\")]"), "{server}");
	}

	#[test]
	fn a_mutation_takes_a_name_retries_and_a_crate() {
		let server = mutation(
			quote!(name = "chat-send", retries = 0, crate = "leptoskit::rpc"),
			quote! {
				#[deprecated]
				async fn send_message(cx: &MutationCx, r#type: String) -> Result<(), rpc::Error> {
					Ok(())
				}
			},
			true,
		);
		assert!(
			server.contains(r#"const NAME: &'static str = "chat-send";"#),
			"{server}"
		);
		assert!(server.contains("const RETRIES: u32 = 0;"), "{server}");
		assert!(server.contains("leptoskit::rpc::MutationCx"), "{server}");
		insta::assert_snapshot!("mutation_server", server);
	}

	#[test]
	fn a_name_may_be_namespaced_with_dots() {
		let server = query(
			quote!(name = "chat.messages"),
			quote! {
				async fn messages(cx: &QueryCx) -> rpc::Result<()> {
					Ok(())
				}
			},
			true,
		);
		assert!(
			server.contains(r#"const NAME: &'static str = "chat.messages";"#),
			"{server}"
		);
		let published = pretty(
			api(
				TokenStream::new(),
				quote! {
					#[rpc::query(name = "chat.messages")]
					async fn messages(cx: &rpc::QueryCx) -> rpc::Result<()> {
						Ok(())
					}
				},
				true,
			)
			.expect("a dotted operation name publishes"),
		);
		assert!(published.contains("chat.messages"), "{published}");
	}

	#[test]
	fn api_publishes_an_operation_and_hands_on_its_name() {
		let published = pretty(
			api(
				quote!(name = "recent", tag = "chat", crate = "leptoskit::rpc", internal),
				quote! {
					/// The latest messages.
					///
					/// # Arguments
					///
					/// * `limit` - How many.
					#[rpc::query]
					pub async fn messages(cx: &rpc::QueryCx, limit: u32, #[serde(rename = "from")] start: u32) -> rpc::Result<Vec<u32>> {
						Ok(Vec::new())
					}
				},
				true,
			)
			.expect("expands"),
		);
		assert!(
			published.contains(r#"#[rpc::query(name = "recent", crate = "leptoskit :: rpc")]"#),
			"{published}"
		);
		insta::assert_snapshot!("api_query", published);

		// Without the `ssr` feature `#[api]` only hands its options on.
		let client = pretty(
			api(
				TokenStream::new(),
				quote! {
					#[rpc::mutation(retries = 1)]
					pub async fn save(cx: &rpc::MutationCx) -> rpc::Result<()> { Ok(()) }
				},
				false,
			)
			.expect("expands"),
		);
		assert!(client.contains("#[rpc::mutation(retries = 1)]"), "{client}");
		assert!(!client.contains("ApiFnDescriptor"), "{client}");
	}

	#[test]
	fn misshapen_operations_say_how_to_fix_them() {
		use OperationKind::Mutation;
		use OperationKind::Query;

		let cases: &[(OperationKind, &str, &str, &str, &str)] = &[
			(
				Query,
				"",
				"async fn f<T>(cx: &QueryCx) -> rpc::Result<()> {}",
				"can't be generic",
				"<T>",
			),
			(
				Query,
				"",
				"async fn f(cx: &QueryCx, (a, b): (u8, u8)) -> rpc::Result<()> {}",
				"plain name",
				"(a, b)",
			),
			(
				Query,
				"",
				"async fn f(cx: &QueryCx, a: impl Into<String>) -> rpc::Result<()> {}",
				"concrete type",
				"impl Into<String>",
			),
			(
				Query,
				"",
				"async fn f(cx: &QueryCx, #[allow(unused)] a: u8) -> rpc::Result<()> {}",
				"nowhere to go",
				"#[allow(unused)]",
			),
			(
				Query,
				"",
				"async fn f(cx: QueryCx) -> rpc::Result<()> {}",
				"by reference",
				"QueryCx",
			),
			(
				Query,
				"",
				"async fn f(cx: &mut QueryCx) -> rpc::Result<()> {}",
				"by shared reference",
				"&mut QueryCx",
			),
			(
				Query,
				"",
				"async fn f(cx: &Db) -> rpc::Result<()> {}",
				"they are owned",
				"&Db",
			),
			(
				Mutation,
				"",
				"async fn f(cx: &rpc::QueryCx) -> rpc::Result<()> {}",
				"belongs to #[rpc::query]",
				"rpc::QueryCx",
			),
			(
				Query,
				"",
				"async fn f(cx: &QueryCx) {}",
				"returns `rpc::Result<T>`",
				"",
			),
			(
				Query,
				"",
				"async fn f(cx: &QueryCx) -> Result {}",
				"returns `rpc::Result<T>`",
				"Result",
			),
			(
				Query,
				"",
				"async fn r#match(cx: &QueryCx) -> rpc::Result<()> {}",
				"raw identifier",
				"r#match",
			),
			(
				Query,
				"",
				"#[server] async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"not both",
				"#[server]",
			),
			(
				Query,
				"name = \"a b\"",
				"async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"route",
				"\"a b\"",
			),
			(
				Query,
				"name = \"a\", name = \"b\"",
				"async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"given twice",
				"name = \"b\"",
			),
			(
				Mutation,
				"retries = \"5\"",
				"async fn f(cx: &MutationCx) -> rpc::Result<()> {}",
				"whole number",
				"\"5\"",
			),
			(
				Mutation,
				"crate = \"a b\"",
				"async fn f(cx: &MutationCx) -> rpc::Result<()> {}",
				"path to `leptoskit_rpc`",
				"\"a b\"",
			),
			(
				Mutation,
				"crate = \"a\", crate = \"b\"",
				"async fn f(cx: &MutationCx) -> rpc::Result<()> {}",
				"given twice",
				"crate = \"b\"",
			),
			(
				Mutation,
				"queue = \"mail\"",
				"async fn f(cx: &MutationCx) -> rpc::Result<()> {}",
				"`retries = N`",
				"queue = \"mail\"",
			),
			(
				Query,
				"queue = \"mail\"",
				"async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"expected `name",
				"queue = \"mail\"",
			),
		];

		for (kind, args, item, message, underlined) in cases {
			let (found, span) = error(*kind, args, item);
			assert!(found.contains(message), "{item}: {found}");
			assert_eq!(&span, underlined, "{item}: {found}");
		}
	}

	#[test]
	fn misshapen_limits_say_how_to_fix_them() {
		use OperationKind::Mutation;
		use OperationKind::Query;

		let cases: &[(OperationKind, &str, &str, &str, &str)] = &[
			(
				Mutation,
				"timeout = 3",
				"async fn f(cx: &MutationCx) -> rpc::Result<()> {}",
				"expects a duration",
				"3",
			),
			(
				Query,
				"timeout = 5s, timeout = 6s",
				"async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"given twice",
				"timeout = 6s",
			),
			(
				Query,
				"rate_limit = 10",
				"async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"calls per duration",
				"10",
			),
			(
				Query,
				"rate_limit = 0 / 1m",
				"async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"above zero",
				"0",
			),
			(
				Query,
				"rate_limit = 10 / 0s",
				"async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"calls per duration",
				"0s",
			),
			(
				Query,
				"rate_limit = 10u8 / 1m",
				"async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"calls per duration",
				"10u8",
			),
			(
				Query,
				"rate_limit = n / 1m",
				"async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"calls per duration",
				"n",
			),
			(
				Query,
				"rate_limit = 10 / minute",
				"async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"expects a duration",
				"minute",
			),
			(
				Mutation,
				"max_body = 64",
				"async fn f(cx: &MutationCx) -> rpc::Result<()> {}",
				"`KiB`",
				"64",
			),
			(
				Mutation,
				"max_body = 0KiB",
				"async fn f(cx: &MutationCx) -> rpc::Result<()> {}",
				"expects a size",
				"0KiB",
			),
			(
				Mutation,
				"max_body = \"64KiB\"",
				"async fn f(cx: &MutationCx) -> rpc::Result<()> {}",
				"expects a size",
				"\"64KiB\"",
			),
		];

		for (kind, args, item, message, underlined) in cases {
			let (found, span) = error(*kind, args, item);
			assert!(found.contains(message), "{args}: {found}");
			assert_eq!(&span, underlined, "{args}: {found}");
		}
	}

	#[test]
	fn api_refuses_what_doesnt_apply_to_an_operation() {
		let (message, span) = api_error(
			"crate = \"leptoskit::rpc\"",
			"#[rpc::mutation(crate = \"x\")] async fn f(cx: &MutationCx) -> rpc::Result<()> {}",
		);
		assert!(message.contains("crate path is given twice"), "{message}");
		assert_eq!(span, "crate = \"leptoskit::rpc\"".replace("crate = ", ""));
		let (message, _) = api_error(
			"",
			"#[rpc::query = \"x\"] async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
		);
		assert!(message.contains("expected #[rpc::query]"), "{message}");
		let (message, _) = api_error(
			"",
			"#[rpc::query] async fn f(cx: &MutationCx) -> rpc::Result<()> {}",
		);
		assert!(message.contains("belongs to #[rpc::mutation]"), "{message}");
		assert_eq!(OperationKind::Query.attribute(), "query");
	}
}

mod jobs {
	use proc_macro2::TokenStream;
	use quote::quote;

	use super::build;
	use super::pretty;
	use crate::expand as api;
	use crate::operation::OperationKind;
	use crate::operation::expand;

	fn expanded(kind: OperationKind, args: TokenStream, item: TokenStream, server: bool) -> String {
		pretty(expand(kind, args, item, build(server)).expect("expands"))
	}

	fn error(kind: OperationKind, args: &str, item: &str) -> (String, String) {
		let args: TokenStream = args.parse().expect("argument tokens");
		let item: TokenStream = item.parse().expect("item tokens");
		let error = expand(kind, args, item, build(true)).expect_err("an error");
		let underlined = error.span().source_text().unwrap_or_default();
		(error.to_string(), underlined)
	}

	fn cron_error(args: &str, item: &str) -> String {
		let args: TokenStream = args.parse().expect("argument tokens");
		let item: TokenStream = item.parse().expect("item tokens");
		crate::cron::expand(args, item, true)
			.expect_err("an error")
			.to_string()
	}

	fn settle() -> TokenStream {
		quote! {
			/// Settles a payment.
			pub async fn settle_payment(
				cx: &rpc::JobCx,
				payment: Id<Payment>,
				recipient: Id<User>,
			) -> rpc::Result<()> {
				Ok(())
			}
		}
	}

	#[test]
	fn a_job_carries_its_options_everywhere() {
		let args = quote!(
			queue = "chain",
			serialize_by = payment,
			retries = 20,
			backoff = exponential(2s, 5m),
			deadline = 15m,
			timeout = 500ms,
			visible_to = recipient,
			on_failure = crate::pay::payment_gave_up
		);
		let client = expanded(OperationKind::Job, args.clone(), settle(), false);
		assert!(client.contains("const OPTIONS"), "{client}");
		assert!(!client.contains("inventory"), "{client}");
		insta::assert_snapshot!("job_client", client);

		let server = expanded(OperationKind::Job, args, settle(), true);
		assert!(server.contains("pay::PaymentGaveUp"), "{server}");
		assert!(server.contains("from_millis(900000u64)"), "{server}");
		assert!(!server.contains("const RETRIES"), "{server}");
		insta::assert_snapshot!("job_server", server);

		for (visible_to, variant) in [
			("owner", "Visibility::Owner"),
			("signed_in", "Visibility::SignedIn"),
			("everyone", "Visibility::Everyone"),
		] {
			let args: TokenStream = format!("visible_to = {visible_to}").parse().unwrap();
			let output = expanded(OperationKind::Job, args, settle(), false);
			assert!(output.contains(variant), "{output}");
		}

		for unit in ["1d", "2h", "3s"] {
			let args: TokenStream = format!("timeout = {unit}").parse().unwrap();
			expanded(OperationKind::Job, args, settle(), false);
		}
	}

	#[test]
	fn an_on_failure_mutation_converts_from_the_failure() {
		let output = expanded(
			OperationKind::Mutation,
			TokenStream::new(),
			quote! {
				async fn gave_up(cx: &rpc::MutationCx, job: rpc::Failed<SettlePayment>) -> rpc::Result<()> {
					Ok(())
				}
			},
			false,
		);
		assert!(
			output.contains("From<rpc::Failed<SettlePayment>> for GaveUp"),
			"{output}"
		);
	}

	#[test]
	fn an_action_registers_like_a_query() {
		let item = quote! {
			/// Summarizes a channel.
			pub async fn summarize(cx: &rpc::ActionCx, channel: String) -> rpc::Result<String> {
				Ok(channel)
			}
		};
		let server = expanded(
			OperationKind::Action,
			TokenStream::new(),
			item.clone(),
			true,
		);
		assert!(server.contains("Kind::Action"), "{server}");
		assert!(server.contains("::leptoskit_rpc::ActionCx"), "{server}");
		insta::assert_snapshot!("action_server", server);

		let published = pretty(
			api(
				quote!(tag = "chat"),
				quote! {
					#[rpc::action]
					#item
				},
				true,
			)
			.expect("expands"),
		);
		assert!(published.contains("ApiKind::Action"), "{published}");
	}

	#[test]
	fn a_stream_takes_the_caller_alone_or_no_context() {
		// The caller alone: no database is asked for, and none is read.
		let caller = expanded(
			OperationKind::Stream,
			TokenStream::new(),
			quote! {
				pub async fn progress(cx: &rpc::StreamCx, id: String) -> rpc::Result<impl Stream<Item = Step>> {
					Ok(steps(cx, id))
				}
			},
			true,
		);
		assert!(caller.contains("cx.stream_cx()"), "{caller}");
		assert!(!caller.contains("query_cx"), "{caller}");
		assert!(!caller.contains("pub cx"), "{caller}");
		insta::assert_snapshot!("stream_caller_server", caller);

		// No context: `rpc::cx()` works where the server has a database.
		let ambient = expanded(
			OperationKind::Stream,
			TokenStream::new(),
			quote! {
				pub async fn ticks() -> rpc::Result<impl Stream<Item = u32>> {
					Ok(count())
				}
			},
			true,
		);
		assert!(ambient.contains("stream_scope"), "{ambient}");

		// Neither asks the build for a database; a stream that takes
		// `QueryCx` does.
		let needs = |item: TokenStream| {
			let tokens = expand(OperationKind::Stream, TokenStream::new(), item, build(true))
				.expect("expands")
				.to_string();
			(
				tokens.contains("__require_streams"),
				tokens.contains("__require_db"),
			)
		};
		assert_eq!(
			needs(quote! {
				pub async fn a(cx: &rpc::StreamCx) -> rpc::Result<impl Stream<Item = u32>> { Ok(x()) }
			}),
			(true, false)
		);
		assert_eq!(
			needs(quote! {
				pub async fn b() -> rpc::Result<impl Stream<Item = u32>> { Ok(x()) }
			}),
			(true, false)
		);
		assert_eq!(
			needs(quote! {
				pub async fn c(cx: &rpc::QueryCx) -> rpc::Result<impl Stream<Item = u32>> { Ok(x()) }
			}),
			(false, true)
		);

		// Only a stream takes it.
		let (message, underlined) = error(
			OperationKind::Query,
			"",
			"async fn f(cx: &rpc::StreamCx) -> rpc::Result<()> {}",
		);
		assert!(message.contains("belongs to #[rpc::stream]"), "{message}");
		assert_eq!(underlined, "rpc::StreamCx");

		let (message, _) = error(
			OperationKind::Stream,
			"",
			"async fn f(cx: rpc::StreamCx) -> rpc::Result<impl Stream<Item = u32>> {}",
		);
		assert!(message.contains("by reference"), "{message}");
	}

	#[test]
	fn a_stream_names_its_item_and_registers_its_pump() {
		let item = quote! {
			/// A model's tokens.
			pub async fn answer(cx: &rpc::QueryCx, prompt: String) -> rpc::Result<impl Stream<Item = rpc::Result<String>>> {
				Ok(tokens(prompt))
			}
		};
		let client = expanded(
			OperationKind::Stream,
			TokenStream::new(),
			item.clone(),
			false,
		);
		assert!(client.contains("StreamOperation for Answer"), "{client}");
		assert!(client.contains("type Item = String"), "{client}");
		assert!(!client.contains("fn pump"), "{client}");
		assert!(
			!client.contains("impl ::leptoskit_rpc::Operation"),
			"{client}"
		);

		let server = expanded(
			OperationKind::Stream,
			TokenStream::new(),
			item.clone(),
			true,
		);
		assert!(server.contains("stream_fallible"), "{server}");
		assert!(server.contains("StreamRegistration"), "{server}");
		insta::assert_snapshot!("stream_server", server);

		let resumable = expanded(
			OperationKind::Stream,
			quote!(resumable),
			quote! {
				pub async fn tail(cx: &rpc::QueryCx, file: String, cursor: Option<u64>) -> rpc::Result<impl Stream<Item = Line>> {
					Ok(lines(file, cursor))
				}
			},
			true,
		);
		assert!(
			resumable.contains("stream_resumable::<Line>"),
			"{resumable}"
		);
		assert!(
			resumable.contains("assert_cursor::<Line, Option<u64>>"),
			"{resumable}"
		);
		assert!(resumable.contains("RESUMABLE: bool = true"), "{resumable}");

		let published = pretty(
			api(
				quote!(tag = "ai"),
				quote! {
					#[rpc::stream]
					#item
				},
				true,
			)
			.expect("expands"),
		);
		assert!(published.contains("ApiKind::Stream"), "{published}");
		assert!(
			published.contains("StreamOperation > ::Item"),
			"{published}"
		);
	}

	#[test]
	fn a_query_over_pages_is_paginated() {
		let output = expanded(
			OperationKind::Query,
			TokenStream::new(),
			quote! {
				pub async fn history(cx: &rpc::QueryCx, channel: String, page: rpc::PageArgs) -> rpc::Result<rpc::Page<Message>> {
					todo!()
				}
			},
			false,
		);
		assert!(output.contains("Paginated for History"), "{output}");
		assert!(output.contains("type Item = Message"), "{output}");
		assert!(output.contains("self.page = page"), "{output}");

		let plain = expanded(
			OperationKind::Query,
			TokenStream::new(),
			quote! {
				pub async fn latest(cx: &rpc::QueryCx) -> rpc::Result<Vec<Message>> {
					todo!()
				}
			},
			false,
		);
		assert!(!plain.contains("Paginated"), "{plain}");
	}

	#[test]
	fn misused_stream_options_say_how_to_fix_them() {
		use OperationKind::Query;
		use OperationKind::Stream;

		let cases: &[(OperationKind, &str, &str, &str)] = &[
			(
				Stream,
				"",
				"async fn f(cx: &QueryCx) -> rpc::Result<Vec<u8>> {}",
				"impl Stream<Item = T>",
			),
			(
				Stream,
				"",
				"async fn f(cx: &QueryCx) -> rpc::Result<impl Iterator<Item = u8>> {}",
				"impl Stream<Item = T>",
			),
			(
				Stream,
				"resumable",
				"async fn f(cx: &QueryCx) -> rpc::Result<impl Stream<Item = u8>> {}",
				"takes a `cursor: Option<…>` argument",
			),
			(
				Stream,
				"resumable, resumable",
				"async fn f(cx: &QueryCx, cursor: Option<u8>) -> rpc::Result<impl Stream<Item = \
				 u8>> {}",
				"given twice",
			),
			(
				Stream,
				"retries = 1",
				"async fn f(cx: &QueryCx) -> rpc::Result<impl Stream<Item = u8>> {}",
				"mark it `resumable`",
			),
			(
				Query,
				"resumable",
				"async fn f(cx: &QueryCx) -> rpc::Result<u8> {}",
				"only applies to #[rpc::stream]",
			),
			(
				Stream,
				"",
				"async fn f(cx: &MutationCx) -> rpc::Result<impl Stream<Item = u8>> {}",
				"belongs to #[rpc::mutation]",
			),
		];

		for (kind, args, item, message) in cases {
			let (found, _) = error(*kind, args, item);
			assert!(found.contains(message), "{args} {item}: {found}");
		}
	}

	#[test]
	fn a_cron_registers_its_schedule_on_the_server() {
		let item = quote! {
			#[rpc::job]
			pub async fn tidy(cx: &rpc::JobCx) -> rpc::Result<()> {
				Ok(())
			}
		};
		let server =
			pretty(crate::cron::expand(quote!("*/15 * * * *"), item.clone(), true).unwrap());
		assert!(server.contains("CronRegistration"), "{server}");
		assert!(server.contains("Tidy {}"), "{server}");
		insta::assert_snapshot!("cron_server", server);

		let client = pretty(crate::cron::expand(quote!("@daily"), item.clone(), false).unwrap());
		assert!(!client.contains("CronRegistration"), "{client}");
		// The schedule belongs to whichever service the job does.
		let compact: String = server.split_whitespace().collect();
		assert!(
			compact.contains("service:<Tidyas::leptoskit_rpc::Job>::SERVICE"),
			"{server}"
		);
		let named = pretty(
			crate::cron::expand(quote!("@daily", crate = "leptoskit::rpc"), item, true).unwrap(),
		);
		assert!(
			named.contains("leptoskit::rpc::server::jobs::cron"),
			"{named}"
		);
	}

	#[test]
	fn misused_job_options_say_how_to_fix_them() {
		use OperationKind::Action;
		use OperationKind::Job;
		use OperationKind::Mutation;
		use OperationKind::Stream;

		let job = "async fn f(cx: &JobCx, wallet: u64) -> rpc::Result<()> {}";
		let cases: &[(OperationKind, &str, &str, &str)] = &[
			(Job, "queue = 1", job, "string"),
			(Job, "queue = \"\"", job, "needs a name"),
			(Job, "queue = \"a\", queue = \"b\"", job, "given twice"),
			(
				Job,
				"backoff = linear(1s, 2s)",
				job,
				"exponential(min, max)",
			),
			(
				Job,
				"backoff = exponential(1s)",
				job,
				"exponential(min, max)",
			),
			(Job, "backoff = 3s", job, "exponential(min, max)"),
			(Job, "deadline = 15", job, "a whole number and a unit"),
			(Job, "deadline = 15y", job, "a whole number and a unit"),
			(Job, "timeout = \"1s\"", job, "a whole number and a unit"),
			(
				Job,
				"timeout = 99999999999999999999d",
				job,
				"a whole number and a unit",
			),
			(Job, "serialize_by = \"wallet\"", job, "expects a name"),
			(Job, "serialize_by = a::b", job, "expects a name"),
			(Job, "visible_to = someone", job, "`someone` isn't one"),
			(Job, "on_failure = \"x\"", job, "names a #[rpc::mutation]"),
			(Job, "retries = x", job, "whole number"),
			(Job, "priority = 1", job, "`serialize_by`"),
			(
				Mutation,
				"deadline = 1s",
				"async fn f(cx: &MutationCx) -> rpc::Result<()> {}",
				"only applies to #[rpc::job]",
			),
			(
				Action,
				"retries = 1",
				"async fn f(cx: &ActionCx) -> rpc::Result<()> {}",
				"never runs again",
			),
			(
				Action,
				"queue = \"x\"",
				"async fn f(cx: &ActionCx) -> rpc::Result<()> {}",
				"only applies",
			),
			(
				Job,
				"rate_limit = 1 / 1m",
				job,
				"only applies to #[rpc::query], #[rpc::mutation], and #[rpc::action]",
			),
			(Job, "max_body = 1KiB", job, "only applies to #[rpc::query]"),
			(
				Stream,
				"timeout = 5s",
				"async fn f(cx: &QueryCx) -> rpc::Result<impl Stream<Item = u8>> {}",
				"only applies to #[rpc::query]",
			),
			(
				Action,
				"",
				"async fn f(cx: &QueryCx) -> rpc::Result<()> {}",
				"belongs to #[rpc::query]",
			),
			(
				Action,
				"",
				"async fn f() -> rpc::Result<()> {}",
				"calls queries and mutations",
			),
			(
				Job,
				"",
				"async fn f(cx: &ActionCx) -> rpc::Result<()> {}",
				"belongs to #[rpc::action]",
			),
		];

		for (kind, args, item, message) in cases {
			let (found, _) = error(*kind, args, item);
			assert!(found.contains(message), "{args} {item}: {found}");
		}

		for (args, item, message) in [
			(
				"",
				"#[rpc::job] async fn f(cx: &JobCx) {}",
				"takes a cron expression",
			),
			(
				"1",
				"#[rpc::job] async fn f(cx: &JobCx) {}",
				"takes a cron expression",
			),
			(
				"\"@daily\", name = \"x\"",
				"#[rpc::job] async fn f(cx: &JobCx) {}",
				"unknown #[rpc::cron] option",
			),
			(
				"\"@daily\", crate = \"a b\"",
				"#[rpc::job] async fn f(cx: &JobCx) {}",
				"path to `leptoskit_rpc`",
			),
			(
				"\"* * *\"",
				"#[rpc::job] async fn f(cx: &JobCx) {}",
				"five fields",
			),
		] {
			let found = cron_error(args, item);
			assert!(found.contains(message), "{args} {item}: {found}");
		}
	}
}

mod channels {
	use proc_macro2::TokenStream;
	use quote::quote;

	use super::build;
	use super::build_without_service;
	use super::pretty;
	use crate::channel::expand;

	/// The server build's expansion, after checking the client build leaves
	/// the registration out.
	fn expansion(args: TokenStream, item: TokenStream) -> String {
		let server =
			pretty(expand(args.clone(), item.clone(), build(true)).expect("the server build"));
		let client = pretty(expand(args, item, build(false)).expect("the client build"));
		assert!(
			server.contains("ChannelRegistration"),
			"the server build registers"
		);
		assert!(
			!client.contains("ChannelRegistration"),
			"the client build registers nothing"
		);

		server
	}

	/// A channel's join arguments, as written on a struct.
	fn chat() -> TokenStream {
		quote! {
			/// Who is typing.
			#[rpc::channel(message = Typing, presence = Present, authorize = may_join)]
			pub struct Chat {
				/// Which room.
				pub channel: String,
			}
		}
	}

	/// The error the channel macro gives, both parsed from source so the
	/// span points at real text.
	fn error(args: &str, item: &str) -> String {
		let args: TokenStream = args.parse().expect("argument tokens");
		let item: TokenStream = item.parse().expect("item tokens");
		expand(args, item, build(true))
			.expect_err("an error")
			.to_string()
	}

	#[test]
	fn a_service_channel_is_hosted_only_by_the_service() {
		let expanded = expansion(
			quote!(
				message = Typing,
				authorize = may_join,
				service = "analytics"
			),
			chat(),
		);
		let compact: String = expanded.split_whitespace().collect();
		assert!(
			compact.contains(
				r#"constSERVICE:::core::option::Option<&'staticstr>=::core::option::Option::Some("analytics""#
			),
			"{expanded}"
		);
		let gated = compact
			.split("#[cfg(feature=\"service\")]")
			.nth(1)
			.unwrap_or_default();
		assert!(
			gated.contains("ChannelRegistration"),
			"the registration is kept only in the service's build: {expanded}"
		);
		assert!(
			compact.contains("service:<Chatas::leptoskit_rpc::Channel>::SERVICE"),
			"{expanded}"
		);

		let message = error(
			"message = Typing, authorize = may_join, service = \"Analytics\"",
			"pub struct Chat { pub channel: String }",
		);
		assert!(message.contains("a lowercase letter"), "{message}");
	}

	#[test]
	fn a_crate_without_a_service_feature_hosts_none_of_its_channels() {
		let args = quote!(
			message = Typing,
			authorize = may_join,
			service = "analytics"
		);
		let server = pretty(
			expand(args.clone(), chat(), build_without_service(true)).expect("the server build"),
		);
		assert!(!server.contains("feature = \"service\""), "{server}");
		assert!(!server.contains("ChannelRegistration"), "{server}");
		assert!(server.contains("\"analytics\""), "{server}");
		assert_eq!(
			server,
			pretty(expand(args, chat(), build(false)).expect("the client build"))
		);

		// Its own channels still register.
		let own = pretty(
			expand(
				quote!(message = Typing, authorize = may_join),
				chat(),
				build_without_service(true),
			)
			.expect("the server build"),
		);
		assert!(own.contains("ChannelRegistration"), "{own}");
	}

	#[test]
	fn a_channel_names_itself_after_its_struct_and_defaults_its_presence() {
		let expanded = expansion(quote!(message = Typing, authorize = may_join), chat());

		assert!(
			expanded.contains("const NAME: &'static str = \"chat\";"),
			"{expanded}"
		);
		assert!(expanded.contains("type Presence = ();"), "{expanded}");
		assert!(expanded.contains("serde_json"), "{expanded}");
	}

	#[test]
	fn options_replace_the_defaults() {
		let expanded = expansion(
			quote!(
				message = Typing,
				presence = Present,
				authorize = may_join,
				name = "rooms.typing",
				crate = "crate::rpc"
			),
			chat(),
		);

		assert!(
			expanded.contains("const NAME: &'static str = \"rooms.typing\";"),
			"{expanded}"
		);
		assert!(expanded.contains("type Presence = Present;"), "{expanded}");
		assert!(expanded.contains("crate::rpc"), "{expanded}");
	}

	#[test]
	fn the_message_and_the_authorize_path_are_required() {
		let missing_message = error("authorize = may_join", "pub struct Chat;");
		assert!(
			missing_message.contains("needs its message type"),
			"{missing_message}"
		);

		let missing_authorize = error("message = Typing", "pub struct Chat;");
		assert!(
			missing_authorize.contains("needs `authorize = path`"),
			"{missing_authorize}"
		);
	}

	#[test]
	fn unknown_options_are_rejected() {
		let message = error("presense = Present", "pub struct Chat;");
		assert!(message.contains("a channel takes"), "{message}");
	}

	#[test]
	fn a_generic_channel_is_rejected() {
		let message = error(
			"message = Typing, authorize = may_join",
			"pub struct Chat<T> { pub channel: T }",
		);
		assert!(message.contains("can't be generic"), "{message}");
	}
}

#[test]
fn agent_requires_scopes_docs_and_a_supported_approval_path() {
	let query = "/// List notes.\n#[rpc::query] async fn list() -> rpc::Result<()> { Ok(()) }";
	let write = "/// Remove note.\n#[rpc::mutation] async fn remove(cx: &MutationCx) -> rpc::Result<()> { Ok(()) }";
	for (options, item, expected) in [
		("agent", query, "scope"),
		("agent, scope = \"read\", internal", query, "public RPC"),
		("group = \"notes\"", query, "require #[api(agent"),
		(
			"agent, scope = \"read\"",
			"#[server] fn call() {}",
			"public RPC",
		),
		(
			"agent, scope = \"read\"",
			"#[rpc::stream] fn stream() {}",
			"public RPC",
		),
		(
			"agent, scope = \"read\"",
			"#[rpc::query] fn query() {}",
			"doc comment",
		),
		(
			"agent, scope = \"write\", destructive",
			write,
			"confirm prompt",
		),
		(
			"agent, scope = \"write\", confirm = \"Remove?\", cli = true",
			query,
			"mutation or action",
		),
		(
			"agent, scope = \"read\", cli = false, mcp = false",
			query,
			"one surface",
		),
	] {
		let (message, _) = error(options, item);
		assert!(message.contains(expected), "{message}");
	}
}
