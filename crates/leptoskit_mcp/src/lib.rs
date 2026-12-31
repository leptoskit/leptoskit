//! <!-- {=mcpSummary|trim|linePrefix:"//! ":true} -->
//!
//! First-class Model Context Protocol (MCP) server framework for leptoskit apps. Implements
//! MCP `2026-07-28` plus stateless legacy protocol compatibility over Streamable HTTP and
//! stdio, with cumulative `mcp::levels!`, single-source `Guide` instructions, stateless
//! MRTR confirmations, MCP Tasks, sandboxed `ui://` MCP Apps, opt-in Events, OAuth 2.1 via
//! `leptoskit_idp`, and scoped Personal Access Tokens.
//!
//! <!-- {/mcpSummary} -->
//!
//! First-class Model Context Protocol (MCP) support for LeptosKit apps.
//!
//! `leptoskit_mcp` owns a zero-`unsafe` MCP `2026-07-28` + stateless legacy
//! (`2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`) protocol layer
//! aligned with `modelcontextprotocol/rust-sdk` (`rmcp-v3.12.1`), integrated
//! directly with `leptoskit_rpc`, `leptoskit_idp`, `leptoskit_auth`, and
//! `leptoskit_db`.
//!
//! Feature-free builds compile cleanly everywhere (including
//! `wasm32-unknown-unknown`) and provide wire protocol types, [`levels!`],
//! [`Guide`], [`McpManifest`], and the `mcp` database schema markers. Enable
//! `server` (plus `sqlite` or `postgres` for RPC bridging, `leptoskit_idp`
//! OAuth 2.1, and scoped Personal Access Tokens) to serve `/mcp` and `stdio`.
//! On its own, `server` leaves out `leptoskit_idp` and the HTTP and TLS clients
//! those need.

#[cfg(feature = "agent-ui")]
pub mod agent_ui;
#[cfg(feature = "server")]
pub mod apps;
#[cfg(feature = "server")]
mod arguments;
#[cfg(feature = "server")]
pub mod audit;
#[cfg(feature = "server")]
pub mod auth;
#[cfg(feature = "server")]
pub mod context;
#[cfg(feature = "server")]
pub mod dispatch;
#[cfg(feature = "server")]
pub mod elicitation;
pub mod error;
#[cfg(feature = "server")]
pub mod events;
pub mod guide;
#[cfg(feature = "server")]
mod http;
pub mod levels;
pub mod manifest;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub mod pat;
pub mod protocol;
#[cfg(feature = "server")]
pub mod registry;
#[cfg(feature = "server")]
pub mod server;
#[cfg(feature = "server")]
mod stdio;
pub mod tables;
#[cfg(feature = "server")]
pub mod tasks;
pub mod test_harness;
#[cfg(feature = "server")]
pub mod testing;

#[cfg(feature = "agent-ui")]
pub use agent_ui::AgentUiViews;
#[cfg(feature = "server")]
pub use apps::AppDescriptor;
#[cfg(feature = "server")]
pub use apps::MCP_APP_MIME_TYPE;
#[cfg(feature = "server")]
pub use apps::McpApp;
#[cfg(feature = "server")]
pub use apps::McpAppCsp;
#[cfg(feature = "server")]
pub use audit::AuditEvent;
#[cfg(feature = "server")]
pub use audit::AuditOutcome;
#[cfg(feature = "server")]
pub use audit::AuditSink;
#[cfg(feature = "server")]
pub use audit::LogAuditSink;
#[cfg(feature = "server")]
pub use auth::AuthKind;
#[cfg(feature = "server")]
pub use auth::BearerVerifier;
#[cfg(feature = "server")]
pub use auth::Caller;
#[cfg(feature = "server")]
pub use auth::CallerExtensions;
#[cfg(feature = "server")]
pub use context::PromptCx;
#[cfg(feature = "server")]
pub use context::ResourceCx;
#[cfg(feature = "server")]
pub use context::ToolCx;
#[cfg(feature = "server")]
pub use dispatch::DispatchOutcome;
#[cfg(feature = "server")]
pub use dispatch::RequestMeta;
#[cfg(feature = "server")]
pub use elicitation::ElicitationAction;
#[cfg(feature = "server")]
pub use elicitation::ElicitationRequest;
#[cfg(feature = "server")]
pub use elicitation::ElicitationResponse;
#[cfg(feature = "server")]
pub use elicitation::ElicitationSealer;
#[cfg(feature = "server")]
pub use elicitation::META_ELICITATION_RESPONSE;
pub use error::McpError;
pub use error::Result;
#[cfg(feature = "server")]
pub use events::EventEnvelope;
#[cfg(feature = "server")]
pub use events::EventHub;
#[cfg(feature = "server")]
pub use events::McpEvent;
#[cfg(feature = "server")]
pub use events::SignedWebhookHeaders;
#[cfg(feature = "server")]
pub use events::WebhookSubscription;
#[cfg(feature = "server")]
pub use events::sign_standard_webhook;
#[cfg(feature = "server")]
pub use events::verify_standard_webhook;
pub use guide::DEFAULT_PROMPT_INJECTION_GUARD;
pub use guide::Guide;
pub use guide::GuidePromptSpec;
pub use guide::GuideResourceSpec;
pub use guide::GuideSection;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use http::McpLayer;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use http::McpService;
#[cfg(feature = "server")]
pub use leptoskit_auth::CreateTestAccountRequest;
#[cfg(feature = "server")]
pub use leptoskit_auth::CreatedTestAccount;
/// `[mcp]` settings that [`ServerBuilder`] takes, re-exported so a server
/// built in code needs no direct `leptoskit_config` dependency.
#[cfg(feature = "server")]
pub use leptoskit_config::McpAuthMode;
#[cfg(feature = "server")]
pub use leptoskit_config::McpExpose;
#[cfg(feature = "server")]
pub use leptoskit_config::McpScopeVisibility;
#[cfg(feature = "macros")]
pub use leptoskit_mcp_macros::app;
#[cfg(feature = "macros")]
pub use leptoskit_mcp_macros::event;
#[cfg(feature = "macros")]
pub use leptoskit_mcp_macros::fixture;
#[cfg(feature = "macros")]
pub use leptoskit_mcp_macros::hidden;
#[cfg(feature = "macros")]
pub use leptoskit_mcp_macros::prompt;
#[cfg(feature = "macros")]
pub use leptoskit_mcp_macros::resource;
#[cfg(feature = "macros")]
pub use leptoskit_mcp_macros::tool;
pub use levels::AccessLevels;
pub use levels::LevelDescriptor;
pub use levels::LevelInfo;
pub use levels::LevelSet;
pub use manifest::ConnectMetadata;
pub use manifest::MANIFEST_VERSION;
pub use manifest::ManifestPrompt;
pub use manifest::ManifestResource;
pub use manifest::ManifestResourceTemplate;
pub use manifest::ManifestTool;
pub use manifest::McpManifest;
pub use manifest::SPEC_OUT_ENV;
pub use manifest::ToolSource;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use pat::LAST_USED_PRECISION;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use pat::PAT_PREFIX;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use pat::PatService;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use pat::VerifiedPat;
pub use protocol::CacheHint;
pub use protocol::CacheScope;
pub use protocol::CallToolResult;
pub use protocol::Content;
pub use protocol::Icon;
pub use protocol::IntoToolResult;
pub use protocol::JsonRpcError;
pub use protocol::JsonRpcRequest;
pub use protocol::JsonRpcResponse;
pub use protocol::PROTOCOL_VERSION_LATEST;
pub use protocol::Prompt;
pub use protocol::PromptArgument;
pub use protocol::PromptMessage;
pub use protocol::PromptMessages;
pub use protocol::PromptRole;
pub use protocol::RequestId;
pub use protocol::Resource;
pub use protocol::ResourceContent;
pub use protocol::ResourceContents;
pub use protocol::ResourceTemplate;
pub use protocol::ResultType;
pub use protocol::ReviewClass;
pub use protocol::SKILLS_EXTENSION_ID;
pub use protocol::SUPPORTED_PROTOCOL_VERSIONS;
pub use protocol::SecurityScheme;
pub use protocol::ServerCapabilities;
pub use protocol::ServerInfo;
pub use protocol::SkillManifest;
pub use protocol::SkillResource;
pub use protocol::SkillsCapability;
pub use protocol::Structured;
pub use protocol::TASKS_EXTENSION_ID;
pub use protocol::Tool;
pub use protocol::ToolAnnotations;
pub use protocol::TraceContext;
pub use protocol::UI_EXTENSION_ID;
#[cfg(feature = "server")]
pub use registry::DynamicPrompt;
#[cfg(feature = "server")]
pub use registry::DynamicResource;
#[cfg(feature = "server")]
pub use registry::DynamicTool;
#[cfg(feature = "server")]
pub use registry::ToolVisibility;
#[cfg(feature = "server")]
pub use server::Server;
#[cfg(feature = "server")]
pub use server::ServerBuilder;
#[cfg(feature = "server")]
pub use server::spec;
#[cfg(feature = "server")]
#[doc(hidden)]
pub use tables::__LEPTOSKIT_PACK;
pub use tables::*;
#[cfg(feature = "server")]
pub use tasks::InMemoryTaskBackend;
#[cfg(feature = "server")]
pub use tasks::TaskBackend;
#[cfg(feature = "server")]
pub use tasks::TaskOutcome;
#[cfg(feature = "server")]
pub use tasks::TaskRecord;
#[cfg(feature = "server")]
pub use tasks::TaskStatus;
pub use test_harness::CallTestRpcRequest;
pub use test_harness::CallTestRpcResponse;
#[cfg(feature = "server")]
pub use test_harness::DynamicFixture;
#[cfg(feature = "server")]
pub use test_harness::FixtureCx;
pub use test_harness::FixtureInfo;
pub use test_harness::RunFixtureRequest;
pub use test_harness::RunFixtureResponse;
pub use test_harness::TEST_HARNESS_MANIFEST_VERSION;
pub use test_harness::TestCleanupResponse;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_harness::TestHarness;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_harness::TestHarnessBuilder;
pub use test_harness::TestHarnessManifest;
pub use test_harness::TestRpcOperationInfo;

/// Support items referenced by `leptoskit_mcp_macros` and [`levels!`]. Not public API.
#[doc(hidden)]
pub mod __private {
	pub use leptoskit_rpc;
	pub use schemars;
	pub use serde;

	#[cfg(feature = "server")]
	pub use crate::registry::PromptArgDescriptor;
	#[cfg(feature = "server")]
	pub use crate::registry::PromptDescriptor;
	#[cfg(feature = "server")]
	pub use crate::registry::ResourceDescriptor;
	#[cfg(feature = "server")]
	pub use crate::registry::RpcToolOverlay;
	#[cfg(feature = "server")]
	pub use crate::registry::StandaloneToolDescriptor;
	#[cfg(feature = "server")]
	pub use crate::registry::decode_args;
	#[cfg(feature = "server")]
	pub use crate::registry::parse_optional_prompt_arg;
	#[cfg(feature = "server")]
	pub use crate::registry::parse_required_prompt_arg;
	#[cfg(feature = "server")]
	pub use crate::registry::parse_uri_param;
	#[cfg(feature = "server")]
	pub use crate::registry::schema_for;
	#[cfg(feature = "server")]
	pub use crate::test_harness::FixtureDescriptor;
	#[cfg(feature = "server")]
	pub use crate::test_harness::encode_fixture_output;
	#[cfg(feature = "server")]
	pub use inventory;
}
