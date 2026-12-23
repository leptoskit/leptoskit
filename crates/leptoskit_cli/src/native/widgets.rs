//! The widgets `[[native.widgets]]` declares: a `WidgetKit` extension inside
//! the macOS and iOS apps, and App Widgets in the Android one. The
//! `home-widgets` plugin ships the code that draws them, and this generates
//! what names them to the system.

use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::widgets::PLUGIN;
use leptoskit_config::widgets::WidgetConfig;
use leptoskit_config::widgets::WidgetSize;

use super::registry::Registry;

pub mod android;
pub mod apple;

/// The plugin's crate, whose native sources draw the widgets.
fn plugin(registry: &Registry) -> Result<&Path> {
	registry
		.plugins
		.iter()
		.find(|plugin| plugin.name == PLUGIN)
		.map(|plugin| plugin.directory.as_path())
		.with_context(|| {
			format!(
				"[[native.widgets]] needs the `{PLUGIN}` plugin: add leptoskit_plugin_home_widgets \
				 to the app's dependencies"
			)
		})
}

/// Each widget with the sizes among `known`, leaving out one that has none.
fn sized<'a, T: Copy>(
	config: &'a LeptoskitConfig,
	known: &'a [(WidgetSize, T)],
) -> impl Iterator<Item = (&'a WidgetConfig, Vec<T>)> {
	config.native.widgets.iter().filter_map(|widget| {
		let sizes: Vec<_> = widget
			.sizes
			.iter()
			.filter_map(|size| known.iter().find(|(name, _)| name == size))
			.map(|(_, value)| *value)
			.collect();
		(!sizes.is_empty()).then_some((widget, sizes))
	})
}

/// The type generated for a widget: `DailyGoalWidget` for `daily-goal`.
fn type_name(widget: &WidgetConfig) -> String {
	let mut name = String::new();

	for word in widget.kind.split('-') {
		let mut letters = word.chars();
		name.extend(letters.next().map(|first| first.to_ascii_uppercase()));
		name.push_str(letters.as_str());
	}

	name.push_str("Widget");
	name
}

fn escape_xml(value: &str) -> String {
	value
		.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('>', "&gt;")
}

#[cfg(test)]
mod tests;
