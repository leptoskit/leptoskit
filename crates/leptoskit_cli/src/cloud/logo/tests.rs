//! Finding and drawing an app's icon as its project's logo. Every image is
//! made here, in code.

use super::*;

/// An app in a new directory, configured by `toml` after `[app]`'s name.
fn app(toml: &str) -> (tempfile::TempDir, LeptoskitConfig) {
	let directory = tempfile::tempdir().unwrap();
	std::fs::write(
		directory.path().join("leptoskit.toml"),
		format!("[app]\nname = \"notes\"\n{toml}"),
	)
	.unwrap();
	let config = LeptoskitConfig::load_from(directory.path()).unwrap();
	(directory, config)
}

/// Writes `bytes` to `name` in `root`, making its directories.
fn put(root: &Path, name: &str, bytes: &[u8]) {
	let path = root.join(name);
	std::fs::create_dir_all(path.parent().unwrap()).unwrap();
	std::fs::write(path, bytes).unwrap();
}

/// A PNG `width` by `height` of one colour.
fn png(width: u32, height: u32, colour: [u8; 4]) -> Vec<u8> {
	crate::icons::encode(&RgbaImage::from_pixel(width, height, image::Rgba(colour))).unwrap()
}

/// An SVG `width` by `height` filled with `colour`.
fn svg(width: u32, height: u32, colour: &str) -> Vec<u8> {
	format!(
		r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><rect width="{width}" height="{height}" fill="{colour}"/></svg>"#
	)
	.into_bytes()
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Whether `pixel` is `colour`, give or take what resizing rounds.
fn near(pixel: image::Rgba<u8>, colour: [u8; 4]) -> bool {
	pixel
		.0
		.iter()
		.zip(colour)
		.all(|(have, want)| have.abs_diff(want) <= 3)
}

/// The logo `found` drew, decoded.
fn drawn(found: &Found) -> RgbaImage {
	let logo = found.logo.as_ref().expect("a logo");
	assert!(pictures::check(&logo.png).is_ok());
	image::load_from_memory_with_format(&logo.png, image::ImageFormat::Png)
		.unwrap()
		.to_rgba8()
}

/// The file `found` drew the logo from.
fn source(found: &Found) -> String {
	found
		.logo
		.as_ref()
		.expect("a logo")
		.source
		.display()
		.to_string()
}

#[test]
fn the_configured_icon_comes_first_then_the_favicon_then_the_usual_files_in_order() {
	let (directory, config) =
		app("icon = \"brand/mark.svg\"\n[app.icons.web]\nfavicon = \"brand/favicon.png\"\n");
	let root = directory.path();
	put(root, "public/favicon.svg", &svg(64, 64, "red"));
	put(root, "assets/icon.png", &png(64, 64, RED));
	put(root, "icon.png", &png(64, 64, RED));
	put(root, "logo.svg", &svg(64, 64, "red"));
	put(root, "assets/icon.svg", &svg(64, 64, "red"));
	put(root, "brand/favicon.png", &png(64, 64, RED));
	put(root, "brand/mark.svg", &svg(64, 64, "red"));

	let order = [
		"brand/mark.svg",
		"brand/favicon.png",
		"assets/icon.svg",
		"logo.svg",
		"public/favicon.svg",
		"icon.png",
		"assets/icon.png",
	];

	for expected in order {
		let found = find(root, root, &config);
		assert_eq!(source(&found), expected);
		assert!(found.refused.is_empty(), "{:?}", found.refused);
		std::fs::remove_file(root.join(expected)).unwrap();
	}

	assert!(find(root, root, &config).logo.is_none());
	assert_eq!(CONVENTIONAL.len(), 7);
}

#[test]
fn the_icons_table_and_configured_directories_are_followed() {
	let (directory, config) = app(
		"[app.icons]\nimage = \"art/app.svg\"\n[build.inputs]\nassets = \"static\"\npublic = \"site\"\n",
	);
	let root = directory.path();
	put(root, "site/logo.png", &png(64, 64, RED));
	assert_eq!(source(&find(root, root, &config)), "site/logo.png");
	put(root, "static/logo.png", &png(64, 64, RED));
	assert_eq!(source(&find(root, root, &config)), "static/logo.png");
	put(root, "art/app.svg", &svg(64, 64, "red"));
	assert_eq!(source(&find(root, root, &config)), "art/app.svg");
}

#[test]
fn an_image_of_any_shape_is_fitted_whole_on_a_clear_square() {
	let (directory, config) = app("");
	let root = directory.path();

	// Wide: clear above and below, all of it across.
	put(root, "icon.png", &png(300, 100, BLUE));
	let image = drawn(&find(root, root, &config));
	assert_eq!(image.dimensions(), (256, 256));
	assert!(near(*image.get_pixel(128, 128), BLUE));
	assert!(near(*image.get_pixel(0, 128), BLUE));
	assert_eq!(image.get_pixel(128, 10)[3], 0);
	assert_eq!(image.get_pixel(128, 245)[3], 0);

	// Small, from 32 pixels: drawn larger.
	put(root, "icon.png", &png(32, 40, BLUE));
	let image = drawn(&find(root, root, &config));
	assert_eq!(image.dimensions(), (256, 256));
	assert!(near(*image.get_pixel(128, 0), BLUE));
	assert_eq!(image.get_pixel(5, 128)[3], 0);

	// A tall SVG, drawn at the size it's needed.
	std::fs::remove_file(root.join("icon.png")).unwrap();
	put(root, "logo.svg", &svg(10, 40, "blue"));
	let image = drawn(&find(root, root, &config));
	assert_eq!(image.dimensions(), (256, 256));
	assert!(near(*image.get_pixel(128, 128), BLUE));
	assert_eq!(image.get_pixel(20, 128)[3], 0);
}

#[test]
fn a_picture_over_the_clouds_limit_is_drawn_smaller() {
	// Noise doesn't compress: at 256 pixels it is over 256 KiB.
	let mut seed = 7_u32;
	let noise = RgbaImage::from_fn(256, 256, |_, _| {
		seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
		image::Rgba(seed.to_be_bytes())
	});
	let png = crate::icons::encode(&noise).unwrap();
	assert!(png.len() > pictures::MAX_BYTES);
	let (directory, config) = app("");
	put(directory.path(), "icon.png", &png);
	let image = drawn(&find(directory.path(), directory.path(), &config));
	assert_eq!(image.dimensions(), (128, 128));
}

#[test]
fn what_cant_be_a_logo_is_passed_over_and_only_a_configured_one_says_why() {
	let (directory, config) = app("icon = \"assets/app-icon.png\"\n");
	let root = directory.path();
	put(root, "assets/app-icon.png", &png(16, 16, RED));
	put(root, "icon.svg", b"<svg");
	put(root, "logo.svg", &svg(64, 64, "none"));
	put(root, "apple-touch-icon.png", b"not a png");
	put(root, "icon.png", &png(MAX_DECODED_SIDE + 1, 1, RED));
	put(root, "logo.png", &png(64, 64, BLUE));

	let found = find(root, root, &config);
	assert_eq!(source(&found), "logo.png");
	assert_eq!(
		found.refused,
		[
			"The app's icon assets/app-icon.png can't be the project's logo: it is 16×16 pixels, \
		  and a logo needs at least 32 a side."
		]
	);

	// A configured icon that isn't there says nothing.
	std::fs::remove_file(root.join("assets/app-icon.png")).unwrap();
	assert!(find(root, root, &config).refused.is_empty());
}

#[test]
fn a_file_over_ten_megabytes_is_not_read() {
	let (directory, config) = app("icon = \"icon.png\"\n");
	let mut heavy = png(64, 64, RED);
	heavy.resize(usize::try_from(MAX_SOURCE_BYTES).unwrap() + 1, 0);
	put(directory.path(), "icon.png", &heavy);
	let found = find(directory.path(), directory.path(), &config);
	assert!(found.logo.is_none());
	assert_eq!(
		found.refused,
		["The app's icon icon.png can't be the project's logo: it is larger than 10 MB."]
	);
}

#[test]
fn an_svg_never_draws_another_file_into_the_logo() {
	let (directory, config) = app("icon = \"icon.svg\"\n");
	let root = directory.path();
	// A file on the machine an SVG might name: absolute, so the default
	// reader would find it from anywhere.
	put(root, "secret.svg", &svg(64, 64, "red"));
	let secret = root.join("secret.svg").canonicalize().unwrap();
	let naming = |href: &str| {
		format!(
			r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="64" height="64"><rect width="8" height="8" fill="blue"/><image href="{href}" width="64" height="64"/><image xlink:href="{href}" width="64" height="64"/></svg>"#
		)
		.into_bytes()
	};
	let bytes = naming(&secret.display().to_string());

	// The default reader would draw the other file.
	let unsealed =
		crate::icons::draw_svg_with(&bytes, 64, &resvg::usvg::Options::default()).unwrap();
	assert!(unsealed.pixels().any(|pixel| near(*pixel, RED)));

	for href in [
		secret.display().to_string(),
		format!("file://{}", secret.display()),
		"secret.svg".to_owned(),
	] {
		put(root, "icon.svg", &naming(&href));
		let image = drawn(&find(root, root, &config));
		assert!(image.pixels().all(|pixel| !near(*pixel, RED)), "{href}");
		assert!(image.pixels().any(|pixel| near(*pixel, BLUE)), "{href}");
	}

	// An image carried inside the SVG itself is still drawn.
	let inside = format!(
		r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><image href="data:image/svg+xml;base64,{}" width="64" height="64"/></svg>"#,
		BASE64.encode(svg(64, 64, "blue"))
	);
	put(root, "icon.svg", inside.as_bytes());
	assert!(near(
		*drawn(&find(root, root, &config)).get_pixel(128, 128),
		BLUE
	));
}

#[cfg(unix)]
#[test]
fn a_symlink_out_of_the_project_is_refused() {
	let outside = tempfile::tempdir().unwrap();
	put(outside.path(), "icon.svg", &svg(64, 64, "red"));
	let (directory, config) = app("icon = \"assets/icon.svg\"\n");
	let root = directory.path();
	std::fs::create_dir(root.join("assets")).unwrap();
	std::os::unix::fs::symlink(
		outside.path().join("icon.svg"),
		root.join("assets/icon.svg"),
	)
	.unwrap();
	// And a directory that leads out.
	std::os::unix::fs::symlink(outside.path(), root.join("public")).unwrap();
	put(outside.path(), "favicon.svg", &svg(64, 64, "red"));

	let found = find(root, root, &config);
	assert!(found.logo.is_none(), "{:?}", found.logo);
	assert_eq!(
		found.refused,
		["The app's icon assets/icon.svg can't be the project's logo: it is outside the project."]
	);

	// A link that stays inside is followed.
	put(root, "brand/mark.svg", &svg(64, 64, "blue"));
	std::os::unix::fs::symlink(root.join("brand/mark.svg"), root.join("logo.svg")).unwrap();
	assert_eq!(source(&find(root, root, &config)), "logo.svg");
}

#[test]
fn an_icon_beside_the_app_in_its_workspace_is_inside_the_project() {
	let workspace = tempfile::tempdir().unwrap();
	let app_root = workspace.path().join("apps/notes");
	std::fs::create_dir_all(&app_root).unwrap();
	std::fs::write(
		app_root.join("leptoskit.toml"),
		"[app]\nname = \"notes\"\nicon = \"../../branding/icon.svg\"\n",
	)
	.unwrap();
	let config = LeptoskitConfig::load_from(&app_root).unwrap();
	put(workspace.path(), "branding/icon.svg", &svg(64, 64, "blue"));

	assert_eq!(
		source(&find(&app_root, workspace.path(), &config)),
		"../../branding/icon.svg"
	);
	// Shipped alone, the app's directory is the project.
	assert!(find(&app_root, &app_root, &config).logo.is_none());
}
