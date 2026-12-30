//! Apply native build settings and plugin declarations to app-owned XML.
pub mod components;
mod queries;
#[cfg(test)]
mod scheme_tests;
pub mod services;

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::ops::Range;

use anyhow::Context;
use anyhow::Result;

const ANDROID: &str = "http://schemas.android.com/apk/res/android";
type Edit = (Range<usize>, String);

/// Points the application's icon at the launcher icons leptoskit makes
/// from `app.icon`, unless the app-owned manifest names its own.
///
/// # Errors
///
/// When the manifest isn't valid XML.
pub fn with_icon(source: &str) -> Result<String> {
	with_application_attribute(source, "icon", "@mipmap/ic_launcher")
}

/// Sets an `android:` attribute of `<application>` the manifest does not have.
fn with_application_attribute(source: &str, name: &str, value: &str) -> Result<String> {
	let document = roxmltree::Document::parse(source).context("invalid AndroidManifest.xml")?;
	let root = document.root_element();
	let prefix = root
		.lookup_prefix(ANDROID)
		.context("Android manifest must declare the Android attribute namespace")?;
	let application = root
		.children()
		.find(|node| node.has_tag_name("application"))
		.context("Android manifest has no application element")?;

	if application.has_attribute((ANDROID, name)) {
		return Ok(source.to_owned());
	}

	let at = application.range().start + "<application".len();
	let mut output = source.to_owned();

	output.insert_str(at, &format!(" {prefix}:{name}=\"{value}\""));
	Ok(output)
}

/// Replaces or inserts `android:label` on `<application>`.
///
/// # Errors
///
/// When the manifest isn't valid XML, lacks the Android namespace, or has no
/// application element.
pub fn with_label(source: &str, label: &str) -> Result<String> {
	let document = roxmltree::Document::parse(source).context("invalid AndroidManifest.xml")?;
	let root = document.root_element();
	let prefix = root
		.lookup_prefix(ANDROID)
		.context("Android manifest must declare the Android attribute namespace")?;
	let application = root
		.children()
		.find(|node| node.has_tag_name("application"))
		.context("Android manifest has no application element")?;
	let escaped = label
		.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('>', "&gt;")
		.replace('"', "&quot;");
	let mut output = source.to_owned();

	if let Some(attr) = application
		.attributes()
		.find(|attr| attr.namespace() == Some(ANDROID) && attr.name() == "label")
	{
		output.replace_range(attr.range_value(), &escaped);
	} else {
		let at = application.range().start + "<application".len();
		output.insert_str(at, &format!(" {prefix}:label=\"{escaped}\""));
	}

	Ok(output)
}

/// Lets views lay out from right to left, unless the app-owned manifest says
/// otherwise: without `supportsRtl`, Android ignores the direction the app
/// gives each view, so a slider in an Arabic screen would fill from the left.
///
/// # Errors
///
/// When the manifest isn't valid XML.
pub fn with_rtl(source: &str) -> Result<String> {
	with_application_attribute(source, "supportsRtl", "true")
}

/// A `FileProvider` subclass a selected plugin ships.
#[derive(Clone, Copy)]
pub struct FileProvider<'a> {
	pub class: &'a str,
	pub authority_suffix: &'a str,
	pub paths: &'a str,
}

/// Declares each plugin `FileProvider` inside `<application>`: unexported,
/// granting URI permissions only through intents, with the authority
/// `${applicationId}.<suffix>`. A provider class the app-owned manifest
/// already declares is left as the app wrote it.
///
/// # Errors
///
/// When the manifest isn't valid XML or has no application element.
pub fn with_file_providers(source: &str, providers: &[FileProvider<'_>]) -> Result<String> {
	if providers.is_empty() {
		return Ok(source.to_owned());
	}

	let document = roxmltree::Document::parse(source).context("invalid AndroidManifest.xml")?;
	let root = document.root_element();
	let prefix = root
		.lookup_prefix(ANDROID)
		.context("Android manifest must declare the Android attribute namespace")?;
	let application = root
		.children()
		.find(|node| node.has_tag_name("application"))
		.context("Android manifest has no application element")?;
	let mut declared: BTreeSet<_> = application
		.children()
		.filter(|node| node.has_tag_name("provider"))
		.filter_map(|node| node.attribute((ANDROID, "name")))
		.collect();
	let mut additions = String::new();

	for provider in providers {
		if !declared.insert(provider.class) {
			continue;
		}

		writeln!(
			additions,
			"<provider {prefix}:name=\"{}\" {prefix}:authorities=\"${{applicationId}}.{}\" \
			 {prefix}:exported=\"false\" {prefix}:grantUriPermissions=\"true\"><meta-data \
			 {prefix}:name=\"android.support.FILE_PROVIDER_PATHS\" \
			 {prefix}:resource=\"@xml/{}\"/></provider>",
			provider.class, provider.authority_suffix, provider.paths
		)?;
	}

	if additions.is_empty() {
		return Ok(source.to_owned());
	}

	let range = application.range();
	let element = &source[range.clone()];
	let mut output = source.to_owned();

	if let Some(open) = element.strip_suffix("/>") {
		output.replace_range(range, &format!("{open}>{additions}</application>"));
	} else {
		let close = element
			.rfind("</")
			.context("Android application element has no closing tag")?;
		output.insert_str(range.start + close, &additions);
	}

	roxmltree::Document::parse(&output).context("generated Android manifest is invalid")?;
	Ok(output)
}

/// One `<meta-data>` entry of the application: a name, and its value as
/// either `android:value` (text) or `android:resource` (a resource
/// reference).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaData<'a> {
	pub name: &'a str,
	/// `value` or `resource`.
	pub attribute: &'a str,
	pub value: String,
}

/// Declares each `<meta-data>` entry inside `<application>`. An entry the
/// app-owned manifest already declares under the same name is left as the
/// app wrote it.
///
/// # Errors
///
/// When the manifest isn't valid XML or has no application element.
pub fn with_meta_data(source: &str, entries: &[MetaData<'_>]) -> Result<String> {
	if entries.is_empty() {
		return Ok(source.to_owned());
	}

	let document = roxmltree::Document::parse(source).context("invalid AndroidManifest.xml")?;
	let root = document.root_element();
	let prefix = root
		.lookup_prefix(ANDROID)
		.context("Android manifest must declare the Android attribute namespace")?;
	let application = root
		.children()
		.find(|node| node.has_tag_name("application"))
		.context("Android manifest has no application element")?;
	let mut declared: BTreeSet<_> = application
		.children()
		.filter(|node| node.has_tag_name("meta-data"))
		.filter_map(|node| node.attribute((ANDROID, "name")))
		.collect();
	let mut additions = String::new();

	for entry in entries {
		if !declared.insert(entry.name) {
			continue;
		}

		writeln!(
			additions,
			"<meta-data {prefix}:name=\"{}\" {prefix}:{}=\"{}\"/>",
			entry.name, entry.attribute, entry.value
		)?;
	}

	if additions.is_empty() {
		return Ok(source.to_owned());
	}

	let range = application.range();
	let element = &source[range.clone()];
	let mut output = source.to_owned();

	if let Some(open) = element.strip_suffix("/>") {
		output.replace_range(range, &format!("{open}>\n{additions}</application>"));
	} else {
		let close = element
			.rfind("</")
			.context("Android application element has no closing tag")?;
		output.insert_str(range.start + close, &additions);
	}

	roxmltree::Document::parse(&output).context("generated Android manifest is invalid")?;
	Ok(output)
}

/// The application's theme, as the manifest names it (`@style/…`), when it
/// names one.
///
/// # Errors
///
/// When the manifest isn't valid XML or has no application element.
pub fn application_theme(source: &str) -> Result<Option<String>> {
	let document = roxmltree::Document::parse(source).context("invalid AndroidManifest.xml")?;
	let application = document
		.root_element()
		.children()
		.find(|node| node.has_tag_name("application"))
		.context("Android manifest has no application element")?;
	Ok(application.attribute((ANDROID, "theme")).map(str::to_owned))
}

/// Gives the launcher activity the `theme` leptoskit makes from
/// `app.launch_screen`, unless the app-owned manifest gives it its own.
/// Returns the manifest, and whether the theme was set.
///
/// # Errors
///
/// When the manifest isn't valid XML.
pub fn with_launch_theme(source: &str, theme: &str) -> Result<(String, bool)> {
	let document = roxmltree::Document::parse(source).context("invalid AndroidManifest.xml")?;
	let root = document.root_element();
	let prefix = root
		.lookup_prefix(ANDROID)
		.context("Android manifest must declare the Android attribute namespace")?;
	let launcher = root
		.descendants()
		.filter(|node| node.has_tag_name("activity") || node.has_tag_name("activity-alias"))
		.find(|activity| {
			activity
				.children()
				.filter(|node| node.has_tag_name("intent-filter"))
				.any(|filter| {
					filter.children().any(|node| {
						node.has_tag_name("category")
							&& node.attribute((ANDROID, "name"))
								== Some("android.intent.category.LAUNCHER")
					})
				})
		});
	let Some(launcher) = launcher.filter(|activity| {
		activity.has_tag_name("activity") && !activity.has_attribute((ANDROID, "theme"))
	}) else {
		return Ok((source.to_owned(), false));
	};

	let at = launcher.range().start + "<activity".len();
	let mut output = source.to_owned();
	output.insert_str(at, &format!(" {prefix}:theme=\"@style/{theme}\""));
	roxmltree::Document::parse(&output).context("generated Android manifest is invalid")?;
	Ok((output, true))
}

/// Requests upright portrait for each launcher activity, including the
/// target activity behind a launcher alias.
///
/// # Errors
///
/// When the manifest is invalid, has no launcher, or has an unresolved alias.
pub(super) fn with_portrait_launcher(source: &str, package_id: &str) -> Result<String> {
	let document = roxmltree::Document::parse(source).context("invalid AndroidManifest.xml")?;
	let root = document.root_element();
	let package = root.attribute("package").unwrap_or(package_id);
	let application = root
		.children()
		.find(|node| node.has_tag_name("application"))
		.context("Android manifest has no application element")?;
	let activities: Vec<_> = application
		.children()
		.filter(|node| node.has_tag_name("activity"))
		.collect();
	let mut launchers: BTreeSet<_> = activities
		.iter()
		.copied()
		.filter(|activity| is_launcher(*activity))
		.map(|activity| activity.range().start)
		.collect();

	for alias in application
		.children()
		.filter(|node| node.has_tag_name("activity-alias") && is_launcher(*node))
	{
		let target = alias
			.attribute((ANDROID, "targetActivity"))
			.context("Android launcher alias has no android:targetActivity")?;
		let class = activity_class(package, target);
		let activity = activities
			.iter()
			.find(|activity| {
				activity
					.attribute((ANDROID, "name"))
					.is_some_and(|name| activity_class(package, name) == class)
			})
			.with_context(|| {
				format!("Android launcher alias targets undeclared activity {target}")
			})?;
		launchers.insert(activity.range().start);
	}

	anyhow::ensure!(
		!launchers.is_empty(),
		"Android manifest has no launcher activity"
	);
	let mut output = source.to_owned();

	for activity in activities
		.into_iter()
		.rev()
		.filter(|activity| launchers.contains(&activity.range().start))
	{
		if let Some(attribute) = activity.attribute_node((ANDROID, "screenOrientation")) {
			output.replace_range(attribute.range_value(), "portrait");
		} else {
			let prefix = activity
				.lookup_prefix(ANDROID)
				.context("Android launcher must declare the Android attribute namespace")?;
			let at = activity.range().start + "<activity".len();
			output.insert_str(at, &format!(" {prefix}:screenOrientation=\"portrait\""));
		}
	}

	Ok(output)
}

/// Finds the home-screen launch intent on an activity or alias.
fn is_launcher(activity: roxmltree::Node<'_, '_>) -> bool {
	activity
		.children()
		.filter(|node| node.has_tag_name("intent-filter"))
		.any(|filter| {
			filter.children().any(|node| {
				node.has_tag_name("action")
					&& node.attribute((ANDROID, "name")) == Some("android.intent.action.MAIN")
			}) && filter.children().any(|node| {
				node.has_tag_name("category")
					&& node.attribute((ANDROID, "name")) == Some("android.intent.category.LAUNCHER")
			})
		})
}

/// Resolves the class from both relative and fully qualified manifest names.
fn activity_class<'a>(package: &str, name: &'a str) -> Cow<'a, str> {
	if name.starts_with('.') {
		Cow::Owned(format!("{package}{name}"))
	} else if name.contains('.') {
		Cow::Borrowed(name)
	} else {
		Cow::Owned(format!("{package}.{name}"))
	}
}

pub fn merge(
	source: &str,
	permissions: &BTreeSet<&str>,
	actions: &BTreeSet<&str>,
	intents: &BTreeSet<(&str, &str)>,
) -> Result<String> {
	let document = roxmltree::Document::parse(source).context("invalid AndroidManifest.xml")?;
	let root = document.root_element();
	anyhow::ensure!(
		root.has_tag_name("manifest"),
		"Android XML root must be manifest"
	);
	let prefix = root
		.lookup_prefix(ANDROID)
		.context("Android manifest must declare the Android attribute namespace")?;
	let application = root
		.children()
		.find(|node| node.has_tag_name("application"))
		.context("Android manifest has no application element")?;
	let additions = missing_permissions(root, permissions, prefix)?;
	let queries: Vec<_> = root
		.children()
		.filter(|node| node.has_tag_name("queries"))
		.collect();
	anyhow::ensure!(
		queries.len() <= 1,
		"Android manifest must contain at most one queries element"
	);
	let mut edits: Vec<Edit> = Vec::new();
	let missing_actions = queries::missing(&queries, actions, intents, prefix)?;
	let insertion = application.range().start;

	if !additions.is_empty() {
		edits.push((insertion..insertion, additions));
	}

	if let Some(edit) =
		queries::insertion(source, queries.first().copied(), insertion, missing_actions)?
	{
		edits.push(edit);
	}

	edits.sort_by_key(|edit| std::cmp::Reverse(edit.0.start));
	let mut output = source.to_owned();

	for (range, replacement) in edits {
		output.replace_range(range, &replacement);
	}

	// Validated identifiers and namespace-aware insertion must preserve XML.
	roxmltree::Document::parse(&output).context("generated Android manifest is invalid")?;
	Ok(output)
}

fn missing_permissions(
	root: roxmltree::Node<'_, '_>,
	permissions: &BTreeSet<&str>,
	prefix: &str,
) -> Result<String> {
	let declared: BTreeSet<_> = root
		.children()
		.filter(|node| node.has_tag_name("uses-permission"))
		.filter_map(|node| node.attribute((ANDROID, "name")))
		.collect();
	let mut additions = String::new();

	for permission in permissions.difference(&declared) {
		writeln!(
			additions,
			"<uses-permission {prefix}:name=\"{permission}\"/>"
		)?;
	}

	Ok(additions)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_launcher_activity_starts_in_the_launch_theme() {
		let template = include_str!("templates/AndroidManifest.xml")
			.replace("__NAME__", "demo")
			.replace("__PACKAGE__", "com.example.demo");
		assert_eq!(
			application_theme(&template).unwrap().as_deref(),
			Some("@style/LeptosKitTheme")
		);
		let (output, set) = with_launch_theme(&template, "LeptosKitLaunchTheme").unwrap();
		assert!(set);
		assert!(
			output.contains(
				"<activity android:theme=\"@style/LeptosKitLaunchTheme\" \
				 android:name=\"com.example.demo.MainActivity\""
			),
			"{output}"
		);
		// The application keeps its own theme for every other activity.
		assert!(output.contains("android:theme=\"@style/LeptosKitTheme\""));

		// An activity with its own theme keeps it.
		let (again, set) = with_launch_theme(&output, "LeptosKitLaunchTheme").unwrap();
		assert!(!set);
		assert_eq!(again, output);

		let bare = r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android"><application><activity a:name=".Settings"/></application></manifest>"#;
		assert_eq!(application_theme(bare).unwrap(), None);
		assert_eq!(
			with_launch_theme(bare, "LeptosKitLaunchTheme").unwrap(),
			(bare.to_owned(), false)
		);
	}

	#[test]
	fn preserves_queries_comments_and_existing_permission_without_duplicates() {
		let source = r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android">
<!-- keep my comment -->
<uses-permission a:name="android.permission.CAMERA" a:maxSdkVersion="30"/>
<queries><package a:name="custom.app"/><intent><action a:name="custom.action"/></intent></queries>
<application a:label="App &amp; More"/>
</manifest>"#;
		let permissions =
			BTreeSet::from(["android.permission.CAMERA", "android.permission.INTERNET"]);
		let actions = BTreeSet::from(["custom.action", "android.intent.action.TTS_SERVICE"]);
		let output = merge(source, &permissions, &actions, &BTreeSet::new()).unwrap();
		assert!(output.contains("<!-- keep my comment -->"));
		assert!(output.contains("<package a:name=\"custom.app\"/>"));
		assert!(output.contains("a:maxSdkVersion=\"30\""));

		assert_eq!(output.matches("<queries>").count(), 1);
		assert_eq!(output.matches("android.permission.CAMERA").count(), 1);
		assert_eq!(output.matches("custom.action").count(), 1);
		assert_eq!(
			merge(&output, &permissions, &actions, &BTreeSet::new()).unwrap(),
			output
		);
	}

	#[test]
	fn merges_self_closing_queries_and_ignores_comments_as_markup() {
		let source = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><!-- <application fake="yes"/> --><queries /><application/></manifest>"#;
		let output = merge(
			source,
			&BTreeSet::new(),
			&BTreeSet::from(["android.intent.action.TTS_SERVICE"]),
			&BTreeSet::new(),
		)
		.unwrap();
		let document = roxmltree::Document::parse(&output).unwrap();
		assert_eq!(
			document
				.root_element()
				.children()
				.filter(|node| node.has_tag_name("queries"))
				.count(),
			1
		);
		assert_eq!(
			document
				.descendants()
				.filter(|node| node.has_tag_name("action"))
				.count(),
			1
		);
		assert!(output.contains("<!-- <application fake=\"yes\"/> -->"));
	}

	#[test]
	fn declares_file_providers_once_inside_the_application() {
		let provider = FileProvider {
			class: "dev.example.ShareProvider",
			authority_suffix: "example.share",
			paths: "example_paths",
		};

		for source in [
			r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android"><application a:label="x"/></manifest>"#,
			r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android"><application a:label="x"><activity a:name="Main"/><!-- </fake> --></application ></manifest>"#,
		] {
			let output = with_file_providers(source, &[provider, provider]).unwrap();
			let document = roxmltree::Document::parse(&output).unwrap();
			let providers: Vec<_> = document
				.descendants()
				.filter(|node| node.has_tag_name("provider"))
				.collect();
			assert_eq!(providers.len(), 1, "{output}");
			let declared = providers[0];
			assert_eq!(declared.parent().unwrap().tag_name().name(), "application");
			assert_eq!(
				declared.attribute((ANDROID, "name")),
				Some("dev.example.ShareProvider")
			);
			assert_eq!(
				declared.attribute((ANDROID, "authorities")),
				Some("${applicationId}.example.share")
			);
			assert_eq!(declared.attribute((ANDROID, "exported")), Some("false"));
			assert_eq!(
				declared.attribute((ANDROID, "grantUriPermissions")),
				Some("true")
			);
			let meta = declared.first_element_child().unwrap();
			assert_eq!(
				meta.attribute((ANDROID, "name")),
				Some("android.support.FILE_PROVIDER_PATHS")
			);
			assert_eq!(
				meta.attribute((ANDROID, "resource")),
				Some("@xml/example_paths")
			);
			assert_eq!(with_file_providers(&output, &[provider]).unwrap(), output);
		}
		let source = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application/></manifest>"#;
		assert_eq!(with_file_providers(source, &[]).unwrap(), source);
		assert!(with_file_providers("<manifest/>", &[provider]).is_err());
	}

	#[test]
	fn declares_application_meta_data_once_and_keeps_the_apps_own() {
		let entries = [
			MetaData {
				name: "com.example.channel",
				attribute: "value",
				value: "leptoskit.notifications.default".into(),
			},
			MetaData {
				name: "com.example.icon",
				attribute: "resource",
				value: "@drawable/ic_notification".into(),
			},
		];
		let source = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application android:label="Demo"><activity android:name=".Main"/></application></manifest>"#;
		let output = with_meta_data(source, &entries).unwrap();
		assert_eq!(
			output,
			"<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><application \
			 android:label=\"Demo\"><activity android:name=\".Main\"/><meta-data \
			 android:name=\"com.example.channel\" \
			 android:value=\"leptoskit.notifications.default\"/>\n<meta-data \
			 android:name=\"com.example.icon\" \
			 android:resource=\"@drawable/ic_notification\"/>\n</application></manifest>"
		);
		// Idempotent, and nothing to add leaves the source untouched.
		assert_eq!(with_meta_data(&output, &entries).unwrap(), output);
		assert_eq!(with_meta_data(source, &[]).unwrap(), source);

		// The app's own entry wins; only the missing one is added, and a
		// self-closing application under another prefix opens to take it.
		let owned = r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android"><application><meta-data a:name="com.example.channel" a:value="orders"/></application></manifest>"#;
		let output = with_meta_data(owned, &entries).unwrap();
		assert!(output.contains(r#"a:name="com.example.channel" a:value="orders""#));
		assert_eq!(output.matches("com.example.channel").count(), 1);
		assert!(output.contains(
			r#"<meta-data a:name="com.example.icon" a:resource="@drawable/ic_notification"/>"#
		));

		let empty = r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android"><application/></manifest>"#;
		let output = with_meta_data(empty, &entries[..1]).unwrap();
		assert_eq!(
			output,
			"<manifest xmlns:a=\"http://schemas.android.com/apk/res/android\"><application>\n<meta-data \
			 a:name=\"com.example.channel\" \
			 a:value=\"leptoskit.notifications.default\"/>\n</application></manifest>"
		);
		assert!(with_meta_data("<manifest><application/></manifest>", &entries).is_err());
	}

	#[test]
	fn rejects_multiple_query_roots_and_malformed_xml() {
		assert!(
			merge(
				"<manifest>",
				&BTreeSet::new(),
				&BTreeSet::new(),
				&BTreeSet::new()
			)
			.is_err()
		);
		let source = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><queries/><queries/><application/></manifest>"#;
		assert!(merge(source, &BTreeSet::new(), &BTreeSet::new(), &BTreeSet::new()).is_err());
	}

	#[test]
	fn with_label_replaces_and_inserts_escaped_label() {
		let source = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application android:label="Water"/></manifest>"#;
		assert_eq!(
			with_label(source, "Water & Staging").unwrap(),
			r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application android:label="Water &amp; Staging"/></manifest>"#
		);

		let without = r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android"><application/></manifest>"#;
		assert_eq!(
			with_label(without, "Water Staging").unwrap(),
			r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android"><application a:label="Water Staging"/></manifest>"#
		);
	}
}
