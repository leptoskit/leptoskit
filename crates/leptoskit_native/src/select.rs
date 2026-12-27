//! What a `Select`'s list shows, line by line.

use crate::NativeProps;

/// One line of the list a `Select` opens, for the platforms whose own lists are
/// plain lines of text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectRow {
	/// Shown while the app's value is none of the options.
	Placeholder(String),
	/// The name of the group the options below it are in.
	Heading(String),
	/// Something to choose, unless it is off.
	Option {
		/// What the app hears when a person chooses it.
		value: String,
		/// What the line says.
		label: String,
		/// Whether it can be seen but not chosen.
		disabled: bool,
	},
}

impl SelectRow {
	/// What the line says.
	#[must_use]
	pub fn label(&self) -> &str {
		match self {
			Self::Placeholder(label) | Self::Heading(label) | Self::Option { label, .. } => label,
		}
	}

	/// The value a person proposes by choosing this line, if it can be chosen.
	#[must_use]
	pub fn proposes(&self) -> Option<&str> {
		match self {
			Self::Option {
				value,
				disabled: false,
				..
			} => Some(value),
			_ => None,
		}
	}
}

impl NativeProps {
	/// The lines of a `Select`'s list, and which of them it shows while closed.
	///
	/// Without a value of the app's among the options, that is a line of its own
	/// at the top: a platform would show the first option otherwise, as if the
	/// app had chosen it.
	#[must_use]
	pub fn select_rows(&self) -> (Vec<SelectRow>, usize) {
		let options = self.select_options.as_deref().unwrap_or_default();
		let value = self.value.as_deref().unwrap_or_default();
		let mut rows = Vec::with_capacity(options.len() + 1);
		let mut chosen = None;
		let mut group = None;

		if options.iter().all(|option| option.value != value) {
			chosen = Some(0);
			rows.push(SelectRow::Placeholder(
				self.placeholder.clone().unwrap_or_default(),
			));
		}

		for option in options {
			if option.group != group {
				group.clone_from(&option.group);
				rows.extend(group.clone().map(SelectRow::Heading));
			}

			if option.value == value {
				chosen = chosen.or(Some(rows.len()));
			}

			rows.push(SelectRow::Option {
				value: option.value.clone(),
				label: option.label.clone(),
				disabled: option.disabled,
			});
		}

		(rows, chosen.unwrap_or(0))
	}
}

#[cfg(test)]
mod tests {
	use super::SelectRow;
	use crate::SelectOption;
	use crate::components::Select;

	fn country(value: &str) -> (Vec<SelectRow>, usize) {
		Select()
			.placeholder("Pick one")
			.value(value)
			.option("", "")
			.option_item(SelectOption::new("no", "Norway").group("Europe"))
			.option_item(SelectOption::new("dk", "Denmark").group("Europe"))
			.option_item(
				SelectOption::new("aq", "Antarctica")
					.group("Far away")
					.disabled(true),
			)
			.option_item(SelectOption::new("xx", "Elsewhere"))
			.props
			.select_rows()
	}

	#[test]
	fn a_group_is_named_once_above_its_options() {
		let (rows, chosen) = country("dk");
		let labels: Vec<_> = rows.iter().map(SelectRow::label).collect();

		assert_eq!(
			labels,
			[
				"",
				"Europe",
				"Norway",
				"Denmark",
				"Far away",
				"Antarctica",
				"Elsewhere"
			]
		);
		assert_eq!(chosen, 3);
		let choices: Vec<_> = rows.iter().filter_map(SelectRow::proposes).collect();
		assert_eq!(choices, ["", "no", "dk", "xx"]);
	}

	#[test]
	fn a_value_that_is_no_option_shows_the_placeholder() {
		let (rows, chosen) = country("se");

		assert_eq!(rows[chosen], SelectRow::Placeholder("Pick one".to_owned()));
		assert_eq!(rows[chosen].proposes(), None);
		assert_eq!(country("").1, 0, "an option may have an empty value");
		assert_eq!(country("").0.len(), rows.len() - 1);
	}
}
