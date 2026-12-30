//! Widgets the system draws on a home screen, desktop, or Lock Screen, under
//! `[[native.widgets]]`.

use std::collections::BTreeSet;

use serde::Deserialize;
use serde::Serialize;

use crate::ConfigError;
use crate::NativeConfig;

/// The plugin that carries what an app publishes to its widgets.
pub const PLUGIN: &str = "home-widgets";
/// The most widgets one Apple extension can offer.
const MAX_WIDGETS: usize = 10;

/// One widget people can add. The app publishes what it shows with
/// `leptoskit_plugin_home_widgets`, and the build generates the `WidgetKit`
/// extension and the Android App Widget that draw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct WidgetConfig {
	/// The name the app publishes the widget under: lowercase letters,
	/// digits, and single hyphens, starting with a letter. A widget someone
	/// has placed is tied to it, so renaming it removes theirs.
	#[cfg_attr(
		feature = "schema",
		schemars(length(max = 48), regex(pattern = r"^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$"))
	)]
	pub kind: String,
	/// What the system calls it where people pick a widget.
	pub name: String,
	/// One sentence on what it shows, beside the name.
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub description: String,
	/// The sizes it can be placed in: `small` and `medium` unless this says
	/// otherwise. A platform leaves out the sizes it doesn't have.
	#[serde(default = "WidgetConfig::default_sizes")]
	pub sizes: Vec<WidgetSize>,
}

/// A size a widget can be placed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum WidgetSize {
	/// A square, about 2 by 2 cells on Android.
	Small,
	/// Twice as wide, about 4 by 2 cells.
	Medium,
	/// Twice as wide and tall, about 4 by 4 cells.
	Large,
	/// Twice as wide as `large`, on iPad and Mac.
	ExtraLarge,
	/// One line above the iPhone's Lock Screen clock.
	LockInline,
	/// A circle on the iPhone's Lock Screen.
	LockCircular,
	/// A short block on the iPhone's Lock Screen.
	LockRectangular,
}

impl WidgetConfig {
	fn default_sizes() -> Vec<WidgetSize> {
		vec![WidgetSize::Small, WidgetSize::Medium]
	}

	/// What is wrong with this widget on its own.
	fn problem(&self) -> Option<String> {
		let words = || self.kind.split('-');

		if self.kind.len() > 48
			|| !self
				.kind
				.starts_with(|first: char| first.is_ascii_lowercase())
			|| words().any(str::is_empty)
			|| !words()
				.flat_map(str::bytes)
				.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
		{
			return Some(format!(
				"`{}` isn't a kind: use up to 48 lowercase ASCII letters, digits, and single \
				 hyphens, starting with a letter",
				self.kind
			));
		}

		for (field, value) in [("name", &self.name), ("description", &self.description)] {
			if value.chars().any(char::is_control) {
				return Some(format!("`{}` has a line break in its {field}", self.kind));
			}
		}

		if self.name.trim().is_empty() {
			return Some(format!("`{}` needs a name", self.kind));
		}

		let sizes: BTreeSet<_> = self.sizes.iter().collect();

		if sizes.is_empty() || sizes.len() != self.sizes.len() {
			return Some(format!(
				"`{}` must list at least one size, and each only once",
				self.kind
			));
		}

		None
	}
}

/// Checks `[[native.widgets]]` and what it relies on.
pub(crate) fn validate(native: &NativeConfig) -> Result<(), ConfigError> {
	let widgets = &native.widgets;
	let mut kinds = BTreeSet::new();
	let problem = if widgets.len() > MAX_WIDGETS {
		Some(format!("an app can offer {MAX_WIDGETS} widgets at most"))
	} else if !widgets.is_empty() && !native.plugins.iter().any(|plugin| plugin == PLUGIN) {
		Some(format!(
			"grant the `{PLUGIN}` plugin in native.plugins, which carries what the app shows"
		))
	} else {
		widgets.iter().find_map(|widget| {
			widget.problem().or_else(|| {
				(!kinds.insert(widget.kind.as_str()))
					.then(|| format!("`{}` is listed more than once", widget.kind))
			})
		})
	};

	if let Some(problem) = problem {
		return Err(ConfigError::InvalidWidgets(problem));
	}

	match &native.ios.app_group {
		Some(group) if !is_app_group(group) => Err(ConfigError::InvalidWidgets(format!(
			"native.ios.app-group `{group}` must be `group.` and a reverse-domain name, as \
				 registered with Apple"
		))),
		_ => Ok(()),
	}
}

fn is_app_group(group: &str) -> bool {
	group.strip_prefix("group.").is_some_and(|name| {
		name.split('.').all(|part| {
			!part.is_empty()
				&& part
					.bytes()
					.all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
		})
	})
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use super::*;
	use crate::LeptoskitConfig;

	fn load(native: &str) -> Result<LeptoskitConfig, String> {
		LeptoskitConfig::from_toml(
			&format!(
				"[app]\nplatforms = [\"web\", \"macos\"]\n[native]\npackage_id = \
				 \"com.example.notes\"\n{native}"
			),
			Path::new("notes"),
		)
		.map_err(|error| error.to_string())
	}

	#[test]
	fn a_widget_needs_only_a_kind_and_a_name() {
		let config = load(
			"plugins = [\"home-widgets\"]\n[[native.widgets]]\nkind = \"daily-goal\"\nname = \
			 \"Daily goal\"\n",
		)
		.unwrap();
		assert_eq!(
			config.native.widgets,
			[WidgetConfig {
				kind: "daily-goal".into(),
				name: "Daily goal".into(),
				description: String::new(),
				sizes: vec![WidgetSize::Small, WidgetSize::Medium],
			}]
		);
	}

	#[test]
	fn widgets_that_could_not_be_built_are_refused() {
		let widget = |body: &str| {
			load(&format!(
				"plugins = [\"home-widgets\"]\n[[native.widgets]]\n{body}\n"
			))
			.unwrap_err()
		};

		for kind in ["", "Goal", "1st", "a--b", "a-", "a_b", "a.b"] {
			let error = widget(&format!("kind = \"{kind}\"\nname = \"x\""));
			assert!(error.contains("isn't a kind"), "{error}");
		}

		assert!(widget("kind = \"a\"\nname = \" \"").contains("needs a name"));
		assert!(widget("kind = \"a\"\nname = \"x\\ny\"").contains("line break"));
		assert!(widget("kind = \"a\"\nname = \"x\"\nsizes = []").contains("at least one size"));
		assert!(
			widget("kind = \"a\"\nname = \"x\"\nsizes = [\"small\", \"small\"]")
				.contains("only once")
		);
		let twice = "kind = \"a\"\nname = \"x\"\n[[native.widgets]]\nkind = \"a\"\nname = \"y\"";
		assert!(widget(twice).contains("more than once"));
		let many = (0..=MAX_WIDGETS)
			.map(|index| format!("kind = \"a{index}\"\nname = \"x\""))
			.collect::<Vec<_>>()
			.join("\n[[native.widgets]]\n");
		assert!(widget(&many).contains("10 widgets at most"));

		let ungranted = load("[[native.widgets]]\nkind = \"a\"\nname = \"x\"\n").unwrap_err();
		assert!(ungranted.contains("grant the `home-widgets` plugin"));
	}

	#[test]
	fn an_app_group_has_apple_s_form() {
		let ios = |group: &str| load(&format!("[native.ios]\napp-group = \"{group}\"\n"));
		assert!(ios("group.com.example.notes").is_ok());

		for group in ["com.example.notes", "group.", "group.a b", "group..a"] {
			assert!(ios(group).unwrap_err().contains("app-group"), "{group}");
		}
	}
}
