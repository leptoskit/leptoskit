//! Packages the public website, or the complete hosted site, with the actual
//! documentation book.
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use clap::Parser;
use leptoskit_app::landing::Mode;

#[derive(Parser)]
#[command(about = "Build the LeptosKit website, console client, and documentation")]
struct Args {
	/// The deployment's public origin, for documentation canonical links.
	#[arg(long, default_value = "http://localhost:4701")]
	url: String,
	/// An already-built `LeptosKit` CLI executable. Defaults to
	/// `LEPTOSKIT_CLI` from a graph recipe, then lk on PATH.
	#[arg(long)]
	cli: Option<PathBuf>,
	/// Destination for the complete website artifact.
	#[arg(long, default_value = "dist")]
	out: PathBuf,
	/// Build an optimized browser client.
	#[arg(long)]
	release: bool,
	/// Package the public website only: landing page, live example, book, and
	/// schema aliases. No console entrypoint ships, so the artifact can be
	/// published to the public domain as plain static files.
	#[arg(long)]
	public_only: bool,
}

fn main() -> Result<()> {
	let args = Args::parse();
	let release = args.release
		|| std::env::var("LEPTOSKIT_BUILD_PROFILE").is_ok_and(|profile| profile == "release");
	let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
	let out = if args.out.is_absolute() {
		args.out
	} else {
		root.join(args.out)
	};

	let cli = args
		.cli
		.or_else(|| std::env::var_os("LEPTOSKIT_CLI").map(PathBuf::from))
		.unwrap_or_else(|| PathBuf::from("lk"));

	let cli = if cli.components().count() > 1 && !cli.is_absolute() {
		std::env::current_dir()?.join(cli)
	} else {
		cli
	};

	web_build(&cli, &root, &out, release, true).context("could not build the website")?;
	let mode = if args.public_only {
		Mode::Public
	} else {
		Mode::Hosted
	};

	let summary = assemble(&out, &args.url, mode)?;
	play_examples(&cli, &root.join("../.."), &out, &args.url, release)?;
	println!("{summary}: {}", out.display());
	Ok(())
}

/// Runs `leptoskit build --platform web` for the project in `project`,
/// writing the site into `out`.
///
/// The website's own client (`site`) is built with unstable compiler
/// options on the pinned stable toolchain: its `leptoskit.toml` passes
/// `-Z` rustflags that keep its first load under budget, and its release
/// build also builds the standard library for size from the toolchain's
/// Rust sources. `RUSTC_BOOTSTRAP` lets stable rustc and cargo accept both,
/// for this build only.
fn web_build(cli: &Path, project: &Path, out: &Path, release: bool, site: bool) -> Result<()> {
	let mut build = std::process::Command::new(cli);
	build
		.current_dir(project)
		.args(["build", "--platform", "web", "--out"])
		.arg(out);

	if site {
		build.env("RUSTC_BOOTSTRAP", "1");
	}

	if release {
		build.arg("--release");
		if site {
			build
				.env("CARGO_UNSTABLE_BUILD_STD", "std,panic_abort")
				.env("CARGO_UNSTABLE_BUILD_STD_FEATURES", "optimize_for_size");
		}
	}

	ensure!(
		build
			.status()
			.with_context(|| format!("run the LeptosKit web build in {}", project.display()))?
			.success(),
		"`leptoskit build --platform web` failed in {}",
		project.display()
	);
	Ok(())
}

/// Builds every example the book plays into `docs/play/<name>/`, after the
/// book, whose build replaces `docs/`. Each build's page is pointed at where
/// it is served under the site at `url` and loads the players' frame script.
fn play_examples(
	cli: &Path,
	repository: &Path,
	out: &Path,
	url: &str,
	release: bool,
) -> Result<()> {
	let site_path = url
		.split_once("://")
		.and_then(|(_, rest)| rest.find('/').map(|slash| &rest[slash..]))
		.unwrap_or("/")
		.trim_end_matches('/');

	for example in leptoskit_docs_site::play::EXAMPLES {
		let directory = out
			.join("docs")
			.join(leptoskit_docs_site::play::DIRECTORY)
			.join(example.name);
		web_build(
			cli,
			&repository.join(example.directory),
			&directory,
			release,
			false,
		)
		.with_context(|| format!("could not build the {} example to play", example.name))?;
		let page = directory.join("index.html");
		let index =
			std::fs::read_to_string(&page).with_context(|| format!("read {}", page.display()))?;
		let base = format!(
			"{site_path}/docs/{}/{}/",
			leptoskit_docs_site::play::DIRECTORY,
			example.name
		);
		let framed = leptoskit_docs_site::play::frame_document(&index, &base)
			.map_err(anyhow::Error::msg)
			.with_context(|| format!("prepare {}", page.display()))?;
		std::fs::write(&page, framed).with_context(|| format!("write {}", page.display()))?;
	}

	Ok(())
}

/// Copy the fetched unkernel assets when `LEPTOSKIT_PLAY_LINUX` is set.
/// Otherwise drop a vendor directory left in a reused output folder, so a
/// public package does not keep a GPL kernel from an earlier opt-in build.
fn stage_linux_guest(out: &Path) -> Result<()> {
	let staged = out.join("play/linux/vendor");
	if std::env::var_os("LEPTOSKIT_PLAY_LINUX").is_none() {
		return remove_dir_if_present(&staged);
	}
	let vendor = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web/linux-vendor");
	ensure!(
		vendor.join("dist/unkernel.wasm").is_file() && vendor.join("alpine.erofs").is_file(),
		"LEPTOSKIT_PLAY_LINUX is set, but {} has no kernel and Alpine image; run \
		 crates/leptoskit_app/scripts/fetch-unkernel-playground.sh",
		vendor.display()
	);
	remove_dir_if_present(&staged)?;
	copy_tree(&vendor, &staged)
}

fn remove_dir_if_present(path: &Path) -> Result<()> {
	match std::fs::remove_dir_all(path) {
		Ok(()) => Ok(()),
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
		Err(error) => Err(error.into()),
	}
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
	std::fs::create_dir_all(to)?;
	for entry in std::fs::read_dir(from)? {
		let entry = entry?;
		let dest = to.join(entry.file_name());
		let kind = entry.file_type()?;
		if kind.is_dir() {
			copy_tree(&entry.path(), &dest)?;
		} else if kind.is_file() {
			std::fs::copy(entry.path(), dest)?;
		}
	}
	Ok(())
}

/// Everything after the browser client builds: the pinned Rive runtime, the
/// book, the public schema aliases, and the artifact's HTML entrypoints.
/// Returns the finished artifact's summary line.
fn assemble(out: &Path, url: &str, mode: Mode) -> Result<&'static str> {
	std::fs::create_dir_all(out.join("play"))?;
	std::fs::write(
		out.join("play/index.html"),
		leptoskit_app::playground::html(url),
	)?;
	for (name, contents) in [
		("play/playground.mjs", include_str!("../web/playground.mjs")),
		("play/frame.html", include_str!("../web/play-frame.html")),
		("play/frame.mjs", include_str!("../web/play-frame.mjs")),
		("play/linux.mjs", include_str!("../web/play-linux.mjs")),
		("playground.css", include_str!("../web/playground.css")),
	] {
		std::fs::write(out.join(name), contents)?;
	}
	std::fs::create_dir_all(out.join("play/linux"))?;
	std::fs::write(
		out.join("play/linux/index.html"),
		include_str!("../web/play-linux.html"),
	)?;
	stage_linux_guest(out)?;
	// The web bundler intentionally omits precompressed source files.
	std::fs::create_dir_all(out.join("rive"))?;
	let mut runtime = flate2::read::GzDecoder::new(&include_bytes!("../web/rive/rive.js.gz")[..]);
	std::io::copy(
		&mut runtime,
		&mut std::fs::File::create(out.join("rive/rive.js"))?,
	)?;
	// The book lives under `/docs/`; its logo leads back to the landing page
	// at the artifact's root.
	leptoskit_docs_site::site(leptoskit_docs_site::book())
		.url(format!("{}/docs/", url.trim_end_matches('/')))
		.home("/")
		.build(out.join("docs"))?;

	if mode == Mode::Public {
		export_schema_aliases(out)?;

		// The public artifact must not keep a previous full packaging's
		// console entrypoint: this output directory may be reused.
		match std::fs::remove_dir_all(out.join("console")) {
			Ok(()) => {}

			Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
			Err(error) => return Err(error.into()),
		}

		std::fs::write(
			out.join("index.html"),
			leptoskit_app::site::landing_html(url, mode),
		)?;
		Ok("Public website and documentation")
	} else {
		std::fs::create_dir_all(out.join("console"))?;
		std::fs::copy(out.join("index.html"), out.join("console/index.html"))?;
		std::fs::write(
			out.join("index.html"),
			leptoskit_app::site::landing_html(url, mode),
		)?;
		Ok("Website, console and documentation")
	}
}

/// The schema and LLM text aliases keep their stable public paths
/// (`/schema.json`, `/schemas/`, `/llms.txt`, and `/llms-full.txt`) at the
/// artifact root, beside their copies inside the book at `/docs/`. The old
/// GitHub Pages host redirects to the public domain, so existing editor and
/// agent references keep resolving after this move.
fn export_schema_aliases(out: &Path) -> Result<()> {
	std::fs::copy(out.join("docs/schema.json"), out.join("schema.json"))
		.context("copy the configuration schema to the artifact root")?;
	for llm_file in ["llms.txt", "llms-full.txt"] {
		std::fs::copy(out.join("docs").join(llm_file), out.join(llm_file))
			.with_context(|| format!("copy {llm_file} to the artifact root"))?;
	}
	std::fs::create_dir_all(out.join("schemas"))?;

	for entry in std::fs::read_dir(out.join("docs/schemas"))? {
		let source = entry?.path();
		ensure!(
			source.is_file(),
			"{} is not a schema file",
			source.display()
		);
		std::fs::copy(
			&source,
			out.join("schemas").join(source.file_name().unwrap()),
		)?;
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The complete hosted artifact keeps its console entrypoint, and a
	/// reused output directory switches to the public artifact without
	/// leaving the old console entrypoint behind.
	#[test]
	fn repackaging_a_used_directory_replaces_the_console_with_the_public_site() -> Result<()> {
		let out = tempfile::tempdir()?;
		let out = out.path();
		// The web build leaves the client shell; it never clears the
		// destination, so a stale console entrypoint survives until the
		// packager removes it.
		std::fs::write(
			out.join("index.html"),
			"<!doctype html><title>client</title>",
		)?;
		std::fs::create_dir_all(out.join("console"))?;
		std::fs::write(out.join("console/index.html"), "stale console entrypoint")?;

		let hosted = assemble(out, "https://deploy.example.test", Mode::Hosted)?;
		assert_eq!(hosted, "Website, console and documentation");
		let console = std::fs::read_to_string(out.join("console/index.html"))?;
		assert_eq!(console, "<!doctype html><title>client</title>");
		let landing = std::fs::read_to_string(out.join("index.html"))?;
		assert!(landing.contains("href=\"/console/\""));
		assert!(out.join("docs/guide/01-installation.html").is_file());
		assert!(
			!out.join("schema.json").exists(),
			"the hosted artifact serves the book's schemas"
		);

		let public = assemble(out, "https://leptoskit.dev", Mode::Public)?;
		assert_eq!(public, "Public website and documentation");
		assert!(
			!out.join("console").exists(),
			"a reused output directory must not keep the console entrypoint"
		);
		let landing = std::fs::read_to_string(out.join("index.html"))?;
		assert!(
			!landing.contains("/console"),
			"the public page must not offer the console"
		);
		let book = std::fs::read_to_string(out.join("docs/guide/01-installation.html"))?;
		assert!(
			book.contains(r#"<a href="/" class="lk-brand">"#),
			"the book's logo must lead back to the landing page"
		);
		for book_page in [
			"docs/index.html",
			"docs/guide/01-installation.html",
			"docs/guide/29-hosted-deployments.html",
			"docs/llms.txt",
			"docs/llms-full.txt",
			"docs/platforms/ios.md",
			"docs/platforms/android.md",
			"docs/_leptoskit/search.json",
			"docs/assets/fonts/skribble/SkribbleNotoSketch-Regular.woff2",
			"docs/theme/skribble.css",
			"rive/rive.js",
		] {
			assert!(out.join(book_page).is_file(), "{book_page} must ship");
		}

		// The schema aliases exist at both public locations with the
		// generated bytes.
		for asset in ["schema.json", "schemas/leptoskit.v0.schema.json"] {
			let exported = std::fs::read(out.join(asset))?;
			let book = std::fs::read(out.join("docs").join(asset))?;
			let committed = std::fs::read(
				Path::new(env!("CARGO_MANIFEST_DIR"))
					.join("../../docs/src")
					.join(asset),
			)?;
			assert_eq!(exported, book, "{asset} must match inside the book");
			assert_eq!(exported, committed, "{asset} must be the generated bytes");
		}

		for llm_file in ["llms.txt", "llms-full.txt"] {
			let exported = std::fs::read(out.join(llm_file))?;
			let book = std::fs::read(out.join("docs").join(llm_file))?;
			assert_eq!(exported, book, "{llm_file} must match inside the book");
			assert!(
				String::from_utf8(exported)?.contains("https://leptoskit.dev/docs/"),
				"{llm_file} must reference the public docs URL"
			);
		}

		Ok(())
	}
}
