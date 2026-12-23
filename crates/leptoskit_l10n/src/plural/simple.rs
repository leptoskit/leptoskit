//! The rules `leptoskit l10n` writes inline, for an app that leaves CLDR's
//! whole table out of its bundle.

use super::Operands;
use super::PluralCategory;
use super::PluralCategory::Many;
use super::PluralCategory::One;
use super::PluralCategory::Other;
use super::Rule;

/// The rule a language counts by.
pub(super) fn cardinal(tag: &str) -> Option<Rule> {
	Some(match tag {
		"de" | "el" | "en" | "fi" | "hu" | "nb" | "nl" | "no" | "sv" | "tr" => |number| {
			if number.n == Some(1) { One } else { Other }
		},
		"ca" | "es" | "it" | "pt-PT" => |number| {
			if number.n == Some(1) {
				One
			} else {
				millions(number)
			}
		},
		"fr" | "pt" => |number| {
			if number.i <= 1 { One } else { millions(number) }
		},
		"da" => |number| {
			if number.n == Some(1) || number.t != 0 && number.i <= 1 {
				One
			} else {
				Other
			}
		},
		"id" | "ja" | "ko" | "th" | "zh" => |_| Other,
		_ => return None,
	})
}

/// Romance languages say "a million of messages".
fn millions(number: &Operands) -> PluralCategory {
	if number.v == 0 && number.i != 0 && number.i.is_multiple_of(1_000_000) {
		Many
	} else {
		Other
	}
}
