//! <!-- {=cliSummary|trim|linePrefix:"//! ":true} -->
//!
//! The `leptoskit` (`lk`) command-line interface and library driving every workflow:
//! project scaffolding (`lk new`), live development (`lk dev`), cross-platform builds (`lk
//! build`), file routing, database migrations, RPC codegen, app and developer MCP servers
//! (`lk mcp`), offline-embedded agent skills (`lk skill`), code push, store publishing,
//! LeptosKit Cloud (`lk cloud`), self-hosted `OpenTofu` + Kamal infrastructure (`lk infra`),
//! and reproducible backend verification (`lk verify build`, `reproduce`, `record`,
//! `check`).
//!
//! <!-- {/cliSummary} -->
//!
//! The binary is a thin wrapper over [`cli::run`]; everything lives here so
//! tests can drive the command surface directly.
#![doc(
	html_logo_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/icon.svg"
)]
#![doc(
	html_favicon_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg"
)]

pub mod admin;
pub mod app_cli;
pub mod auth_command;
pub mod auth_pages;
pub mod budgets;
pub mod build;
pub mod cache;
pub mod cargo_messages;

pub mod cli;
pub mod cloud;
pub mod cms;
pub mod codepush;
pub mod compress;

pub mod console;
pub mod crashes;
pub mod db;

pub mod debug;
pub mod deploy;
pub mod dev;
pub mod device;
pub mod devtools;
pub mod doctor;
pub mod extension;
mod fonts;
pub mod function_names;

pub mod game;
pub mod generate;
mod git;
mod github;

pub mod infra;

pub mod icons;
pub mod jobs;
pub mod l10n;
pub mod launch;
pub mod lint;
pub mod mcp;
pub mod migrate;
pub mod native;

pub mod new_project;

pub mod plugin_command;
pub mod publish;
pub mod release;
pub mod render;
pub mod report;
pub mod review;
pub mod routes;
pub mod rpc;

pub mod s3;
pub mod serve_cmd;
pub mod server;
pub mod services;
pub mod skill;
pub mod split;
pub mod tailwind;
#[cfg(test)]
mod test_process;
pub mod testing;
mod theme;
pub mod trace_store;
pub mod ui;
pub mod updater;
pub mod verify;
pub mod wasm;
mod web_head;
pub mod workspace;

mod secrets;
