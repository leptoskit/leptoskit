//! `leptoskit mcp doctor`: audits `[mcp]` and `[auth.idp]` readiness, security
//! hardening, provider compatibility, and generated plugin drift.

use std::path::Path;

use anyhow::Result;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::McpAuthMode;
use leptoskit_config::McpConfig;
use leptoskit_config::McpExpose;
use leptoskit_mcp::McpManifest;
use leptoskit_mcp_codegen::GenerateContext;
use leptoskit_mcp_codegen::ProviderRegistry;
use leptoskit_mcp_codegen::check_generated;

use crate::ui;
use crate::ui::Outcome;
use crate::ui::Summary;

/// One audit check produced by [`audit_config`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DoctorCheck {
	pub name: &'static str,
	pub outcome: Outcome,
	pub detail: String,
}

/// Runs `leptoskit mcp doctor` and returns an error if any required check fails.
pub(super) fn run_doctor(
	config: &LeptoskitConfig,
	root: &Path,
	release: bool,
	manifest: Option<&McpManifest>,
) -> Result<()> {
	ui::heading("mcp doctor", &config.app.name);
	let checks = audit_config(config, root, release, manifest);

	let mut summary = Summary::default();

	for check in checks {
		summary.row(check.outcome, check.name, check.detail, None);
	}

	summary.print();

	if summary.failed() {
		anyhow::bail!("MCP doctor found one or more failing checks");
	}

	Ok(())
}

/// Evaluates every MCP configuration, OAuth 2.1, provider, and plugin check.
pub(super) fn audit_config(
	config: &LeptoskitConfig,
	root: &Path,
	release: bool,
	manifest: Option<&McpManifest>,
) -> Vec<DoctorCheck> {
	let Some(mcp) = &config.mcp else {
		return vec![DoctorCheck {
			name: "[mcp]",
			outcome: Outcome::Failed,
			detail: "missing `[mcp]` table in leptoskit.toml; run `leptoskit mcp enable`"
				.to_owned(),
		}];
	};

	let mut checks = Vec::new();
	checks.push(check_enabled(mcp));
	checks.push(check_exposure(mcp, release));
	checks.extend(check_auth_and_idp(config, mcp, release));
	checks.push(check_origins(config, mcp));
	checks.push(check_limits(mcp));
	checks.push(check_google_compat(mcp));
	checks.push(check_openai_challenge(mcp, release));

	if let Some(manifest) = manifest {
		checks.push(check_plugin_drift(config, mcp, root, manifest));
	}

	checks
}

fn check_enabled(mcp: &McpConfig) -> DoctorCheck {
	if mcp.enabled {
		DoctorCheck {
			name: "mcp.enabled",
			outcome: Outcome::Passed,
			detail: format!("enabled at `{}` (protocol 2026-07-28 + legacy)", mcp.path),
		}
	} else {
		DoctorCheck {
			name: "mcp.enabled",
			outcome: Outcome::Warned,
			detail: "`mcp.enabled = false`; MCP routes will not mount".to_owned(),
		}
	}
}

fn check_exposure(mcp: &McpConfig, release: bool) -> DoctorCheck {
	match mcp.expose {
		McpExpose::Annotated => DoctorCheck {
			name: "mcp.expose",
			outcome: Outcome::Passed,
			detail: "annotated (explicit #[mcp::tool] opt-in)".to_owned(),
		},
		McpExpose::Scoped => DoctorCheck {
			name: "mcp.expose",
			outcome: Outcome::Passed,
			detail: "scoped (exposes #[api(scope = ...)] operations)".to_owned(),
		},
		McpExpose::Public => DoctorCheck {
			name: "mcp.expose",

			outcome: if release {
				Outcome::Failed
			} else {
				Outcome::Warned
			},

			detail: "expose = \"public\" publishes every non-internal #[api] route; switch to \
			         \"annotated\" or \"scoped\" before production release"
				.to_owned(),
		},
	}
}

fn check_auth_and_idp(
	config: &LeptoskitConfig,
	mcp: &McpConfig,
	release: bool,
) -> Vec<DoctorCheck> {
	let mut checks = Vec::new();
	let auth = config.auth.as_ref();
	let idp = auth.and_then(|cfg| cfg.idp.as_ref());

	if mcp.auth == McpAuthMode::None {
		checks.push(DoctorCheck {
			name: "mcp.auth",
			outcome: if release {
				Outcome::Warned
			} else {
				Outcome::Passed
			},

			detail: "unauthenticated (`auth = \"none\"`); ensure only public read-only tools are \
			         exposed"
				.to_owned(),
		});

		return checks;
	}

	if mcp.auth.requires_idp() && idp.is_none() {
		checks.push(DoctorCheck {
			name: "auth.idp",
			outcome: Outcome::Failed,
			detail: format!(
				"`mcp.auth = {:?}` requires `[auth.idp]` in leptoskit.toml",
				mcp.auth
			),
		});

		return checks;
	}

	if let Some(idp) = idp {
		checks.push(check_idp_origin(
			auth.and_then(|a| a.origin.as_deref()),
			release,
		));
		checks.push(check_idp_registration(idp));
	} else {
		checks.push(DoctorCheck {
			name: "mcp.auth",
			outcome: Outcome::Passed,
			detail: format!("{:?} mode active", mcp.auth),
		});
	}

	checks
}

fn check_idp_origin(origin: Option<&str>, release: bool) -> DoctorCheck {
	match origin {
		Some(url) if url.starts_with("https://") => DoctorCheck {
			name: "auth.origin",
			outcome: Outcome::Passed,
			detail: format!("HTTPS issuer origin `{url}`"),
		},

		Some(url) if !release => DoctorCheck {
			name: "auth.origin",
			outcome: Outcome::Warned,
			detail: format!(
				"non-HTTPS origin `{url}` (acceptable locally, must be https:// in release)"
			),
		},

		Some(url) => DoctorCheck {
			name: "auth.origin",
			outcome: Outcome::Failed,
			detail: format!("origin `{url}` must use https:// for production OAuth 2.1"),
		},
		None => DoctorCheck {
			name: "auth.origin",

			outcome: if release {
				Outcome::Failed
			} else {
				Outcome::Warned
			},

			detail: "set `auth.origin = \"https://...\"` for OAuth 2.1 issuer & RFC 9728 metadata"
				.to_owned(),
		},
	}
}

fn check_idp_registration(idp: &leptoskit_config::AuthIdpConfig) -> DoctorCheck {
	match (idp.client_documents, idp.dynamic_registration) {
		(true, true) => DoctorCheck {
			name: "oauth.clients",
			outcome: Outcome::Passed,
			detail: "CIMD (client_documents) + DCR (dynamic_registration) enabled".to_owned(),
		},
		(true, false) => DoctorCheck {
			name: "oauth.clients",
			outcome: Outcome::Warned,
			detail: "CIMD enabled; enable `dynamic_registration = true` for legacy MCP clients"
				.to_owned(),
		},
		(false, true) => DoctorCheck {
			name: "oauth.clients",
			outcome: Outcome::Warned,
			detail:
				"DCR enabled; enable `client_documents = true` for MCP 2025-11-25+ / 2026-07-28 \
			         clients"
					.to_owned(),
		},
		(false, false) => DoctorCheck {
			name: "oauth.clients",
			outcome: Outcome::Warned,
			detail: "neither CIMD nor DCR enabled; only pre-registered OAuth clients can connect"
				.to_owned(),
		},
	}
}

fn check_origins(config: &LeptoskitConfig, mcp: &McpConfig) -> DoctorCheck {
	if !mcp.allowed_origins.is_empty() {
		DoctorCheck {
			name: "mcp.origins",
			outcome: Outcome::Passed,
			detail: format!(
				"{} explicit browser origin(s) allowlisted",
				mcp.allowed_origins.len()
			),
		}
	} else if let Some(origin) = config.auth.as_ref().and_then(|a| a.origin.as_deref()) {
		DoctorCheck {
			name: "mcp.origins",
			outcome: Outcome::Passed,
			detail: format!("browser Origin restricted to `{origin}` (CLI/desktop always allowed)"),
		}
	} else {
		DoctorCheck {
			name: "mcp.origins",
			outcome: Outcome::Passed,
			detail: "no browser Origin allowlisted (non-browser MCP clients allowed; browser CORS \
			         rejected)"
				.to_owned(),
		}
	}
}

fn check_limits(mcp: &McpConfig) -> DoctorCheck {
	DoctorCheck {
		name: "mcp.limits",
		outcome: Outcome::Passed,
		detail: format!(
			"pre-auth max_body_bytes = {} B, rate_limit = {}/min per caller",
			mcp.max_body_bytes, mcp.rate_limit_per_minute
		),
	}
}

fn check_google_compat(mcp: &McpConfig) -> DoctorCheck {
	if mcp.providers.google.non_rotating_refresh {
		DoctorCheck {
			name: "google.refresh",
			outcome: Outcome::Passed,
			detail: "Gemini confidential non-rotating refresh enabled (public & CIMD still rotate)"
				.to_owned(),
		}
	} else {
		DoctorCheck {
			name: "google.refresh",
			outcome: Outcome::Warned,
			detail: "non_rotating_refresh = false; Gemini Connected Apps persistent linking may \
			         require re-auth"
				.to_owned(),
		}
	}
}

fn check_openai_challenge(mcp: &McpConfig, release: bool) -> DoctorCheck {
	let Some(env_var) = mcp.providers.openai.domain_challenge_env.as_deref() else {
		return DoctorCheck {
			name: "openai.verify",
			outcome: Outcome::Skipped,
			detail: "optional: set `[mcp.providers.openai].domain_challenge_env` for ChatGPT \
			         domain verification"
				.to_owned(),
		};
	};

	if std::env::var(env_var).is_ok_and(|val| !val.trim().is_empty()) {
		DoctorCheck {
			name: "openai.verify",
			outcome: Outcome::Passed,
			detail: format!("`{env_var}` is set for `/.well-known/openai-apps-challenge`"),
		}
	} else {
		DoctorCheck {
			name: "openai.verify",

			outcome: if release {
				Outcome::Failed
			} else {
				Outcome::Warned
			},

			detail: format!("`{env_var}` is not set in the current environment"),
		}
	}
}

fn check_plugin_drift(
	config: &LeptoskitConfig,
	mcp: &McpConfig,
	root: &Path,
	manifest: &McpManifest,
) -> DoctorCheck {
	let endpoint = resolved_endpoint_url(config, mcp, None);
	let ctx = GenerateContext::new(manifest, &mcp.plugins, endpoint).with_project_root(root);
	let mut registry = ProviderRegistry::with_builtins();
	registry.register_from_config(&mcp.plugins);

	let files = match registry.generate(&ctx, &[]) {
		Ok(files) => files,
		Err(err) => {
			return DoctorCheck {
				name: "mcp.plugins",
				outcome: Outcome::Failed,
				detail: format!("plugin generation failed: {err}"),
			};
		}
	};

	let bundle_dir = root.join(&mcp.plugins.out).join(ctx.slug());

	match check_generated(root, &bundle_dir, &files) {
		Ok(report) if report.is_clean() => DoctorCheck {
			name: "mcp.plugins",
			outcome: Outcome::Passed,
			detail: format!("{} generated file(s) in sync", report.in_sync.len()),
		},

		Ok(report) => DoctorCheck {
			name: "mcp.plugins",
			outcome: Outcome::Failed,
			detail: format!(
				"{} missing, {} drifted; run `leptoskit mcp plugin generate`",
				report.missing.len(),
				report.drifted.len()
			),
		},
		Err(err) => DoctorCheck {
			name: "mcp.plugins",
			outcome: Outcome::Failed,
			detail: format!("drift check failed: {err}"),
		},
	}
}

/// Computes the MCP endpoint URL from an explicit override, `[auth].origin`,
/// `[mcp.plugins].homepage`, or local `serve` settings.
pub(super) fn resolved_endpoint_url(
	config: &LeptoskitConfig,
	mcp: &McpConfig,
	explicit: Option<&str>,
) -> String {
	if let Some(url) = explicit {
		return url.trim_end_matches('/').to_owned();
	}

	let origin = config
		.auth
		.as_ref()
		.and_then(|auth| auth.origin.as_deref())
		.or(mcp.plugins.homepage.as_deref())
		.map_or_else(
			|| format!("http://{}:{}", config.serve.address, config.serve.port),
			str::to_owned,
		);
	format!(
		"{}/{}",
		origin.trim_end_matches('/'),
		mcp.path.trim_start_matches('/')
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn doctor_flags_missing_mcp_table() {
		let config: LeptoskitConfig = toml::from_str("[app]\nname = \"demo\"\n").unwrap();
		let checks = audit_config(&config, Path::new("."), false, None);
		assert_eq!(checks.len(), 1);
		assert_eq!(checks[0].outcome, Outcome::Failed);
	}

	#[test]
	fn doctor_fails_public_exposure_and_http_origin_in_release_mode() {
		let config: LeptoskitConfig = toml::from_str(
			r#"
[app]
name = "demo"

[auth]
origin = "http://localhost:3000"

[auth.idp]
client_documents = true
dynamic_registration = true

[mcp]
expose = "public"
auth = "idp"
"#,
		)
		.unwrap();

		let dev_checks = audit_config(&config, Path::new("."), false, None);
		assert!(!dev_checks.iter().any(|c| c.outcome == Outcome::Failed));

		let release_checks = audit_config(&config, Path::new("."), true, None);
		assert!(
			release_checks
				.iter()
				.any(|c| c.name == "mcp.expose" && c.outcome == Outcome::Failed)
		);
		assert!(
			release_checks
				.iter()
				.any(|c| c.name == "auth.origin" && c.outcome == Outcome::Failed)
		);
	}
}
