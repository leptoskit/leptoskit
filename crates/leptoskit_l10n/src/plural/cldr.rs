//! The plural rules of CLDR 49.0.0, one arm for each rule and the
//! languages that share it.
//!
//! `cargo run -p leptoskit_l10n_codegen --example update_cldr` writes this.
#![allow(
	clippy::manual_range_patterns,
	clippy::nonminimal_bool,
	clippy::too_many_lines,
	clippy::unreadable_literal,
	reason = "the conditions are written the way CLDR writes them"
)]

use super::PluralCategory::Few;
use super::PluralCategory::Many;
use super::PluralCategory::One;
use super::PluralCategory::Other;
use super::PluralCategory::Two;
use super::PluralCategory::Zero;
use super::Rule;

/// The rule a language counts by.
pub(super) fn cardinal(tag: &str) -> Option<Rule> {
	Some(match tag {
		"af" | "an" | "asa" | "az" | "bal" | "bem" | "bez" | "bg" | "brx" | "ce" | "cgg"
		| "chr" | "ckb" | "dv" | "ee" | "el" | "eo" | "eu" | "fo" | "fur" | "gsw" | "ha"
		| "haw" | "hu" | "jgo" | "jmc" | "ka" | "kaj" | "kcg" | "kk" | "kkj" | "kl" | "ks"
		| "ksb" | "ku" | "ky" | "lb" | "lg" | "mas" | "mgo" | "ml" | "mn" | "mr" | "nah" | "nb"
		| "nd" | "ne" | "nn" | "nnh" | "no" | "nr" | "ny" | "nyn" | "om" | "or" | "os" | "pap"
		| "ps" | "rm" | "rof" | "rwk" | "saq" | "sd" | "sdh" | "seh" | "sn" | "so" | "sq"
		| "ss" | "ssy" | "st" | "syr" | "ta" | "te" | "teo" | "tig" | "tk" | "tn" | "tr" | "ts"
		| "ug" | "uz" | "ve" | "vo" | "vun" | "wae" | "xh" | "xog" => |number| {
			if number.n == Some(1) { One } else { Other }
		},
		"ak" | "bho" | "csw" | "guw" | "ln" | "mg" | "nso" | "pa" | "ti" | "wa" => |number| {
			if matches!(number.n, Some(0..=1)) {
				One
			} else {
				Other
			}
		},
		"am" | "as" | "bn" | "doi" | "fa" | "gu" | "hi" | "kn" | "kok" | "pcm" | "tg" | "vi"
		| "zu" => |number| {
			if number.i == 0 || number.n == Some(1) {
				One
			} else {
				Other
			}
		},
		"ar" | "ars" => |number| {
			if number.n == Some(0) {
				Zero
			} else if number.n == Some(1) {
				One
			} else if number.n == Some(2) {
				Two
			} else if matches!(number.n.map(|n| n % 100), Some(3..=10)) {
				Few
			} else if matches!(number.n.map(|n| n % 100), Some(11..=99)) {
				Many
			} else {
				Other
			}
		},
		"ast" | "de" | "en" | "et" | "fi" | "fy" | "ia" | "ie" | "io" | "lij" | "nl" | "sc"
		| "sv" | "sw" | "ur" | "yi" => |number| {
			if number.i == 1 && number.v == 0 {
				One
			} else {
				Other
			}
		},
		"be" => |number| {
			if number.n.map(|n| n % 10) == Some(1) && number.n.map(|n| n % 100) != Some(11) {
				One
			} else if matches!(number.n.map(|n| n % 10), Some(2..=4))
				&& !matches!(number.n.map(|n| n % 100), Some(12..=14))
			{
				Few
			} else if number.n.map(|n| n % 10) == Some(0)
				|| matches!(number.n.map(|n| n % 10), Some(5..=9))
				|| matches!(number.n.map(|n| n % 100), Some(11..=14))
			{
				Many
			} else {
				Other
			}
		},
		"blo" | "cv" | "ksh" => |number| {
			if number.n == Some(0) {
				Zero
			} else if number.n == Some(1) {
				One
			} else {
				Other
			}
		},
		"bm" | "bo" | "dz" | "hnj" | "id" | "ig" | "ii" | "ja" | "jbo" | "jv" | "jw" | "kde"
		| "kea" | "km" | "ko" | "lkt" | "lo" | "ms" | "my" | "nqo" | "osa" | "sah" | "ses"
		| "sg" | "su" | "th" | "to" | "tpi" | "wo" | "yo" | "yue" | "zh" => |_| Other,
		"br" => |number| {
			if number.n.map(|n| n % 10) == Some(1)
				&& !matches!(number.n.map(|n| n % 100), Some(11 | 71 | 91))
			{
				One
			} else if number.n.map(|n| n % 10) == Some(2)
				&& !matches!(number.n.map(|n| n % 100), Some(12 | 72 | 92))
			{
				Two
			} else if matches!(number.n.map(|n| n % 10), Some(3..=4 | 9))
				&& !matches!(number.n.map(|n| n % 100), Some(10..=19 | 70..=79 | 90..=99))
			{
				Few
			} else if number.n != Some(0) && number.n.map(|n| n % 1000000) == Some(0) {
				Many
			} else {
				Other
			}
		},
		"bs" | "hr" | "sh" | "sr" => |number| {
			if number.v == 0 && number.i % 10 == 1 && number.i % 100 != 11
				|| number.f % 10 == 1 && number.f % 100 != 11
			{
				One
			} else if number.v == 0
				&& matches!(number.i % 10, 2..=4)
				&& !matches!(number.i % 100, 12..=14)
				|| matches!(number.f % 10, 2..=4) && !matches!(number.f % 100, 12..=14)
			{
				Few
			} else {
				Other
			}
		},
		"ca" | "gl" | "it" | "lld" | "pt-PT" | "scn" | "vec" => |number| {
			if number.i == 1 && number.v == 0 {
				One
			} else if number.i != 0 && number.i % 1000000 == 0 && number.v == 0 {
				Many
			} else {
				Other
			}
		},
		"ceb" | "fil" | "tl" => |number| {
			if number.v == 0 && matches!(number.i, 1 | 2 | 3)
				|| number.v == 0 && !matches!(number.i % 10, 4 | 6 | 9)
				|| number.v != 0 && !matches!(number.f % 10, 4 | 6 | 9)
			{
				One
			} else {
				Other
			}
		},
		"cs" | "sk" => |number| {
			if number.i == 1 && number.v == 0 {
				One
			} else if matches!(number.i, 2..=4) && number.v == 0 {
				Few
			} else if number.v != 0 {
				Many
			} else {
				Other
			}
		},
		"cy" => |number| {
			if number.n == Some(0) {
				Zero
			} else if number.n == Some(1) {
				One
			} else if number.n == Some(2) {
				Two
			} else if number.n == Some(3) {
				Few
			} else if number.n == Some(6) {
				Many
			} else {
				Other
			}
		},
		"da" => |number| {
			if number.n == Some(1) || number.t != 0 && matches!(number.i, 0 | 1) {
				One
			} else {
				Other
			}
		},
		"dsb" | "hsb" => |number| {
			if number.v == 0 && number.i % 100 == 1 || number.f % 100 == 1 {
				One
			} else if number.v == 0 && number.i % 100 == 2 || number.f % 100 == 2 {
				Two
			} else if number.v == 0 && matches!(number.i % 100, 3..=4)
				|| matches!(number.f % 100, 3..=4)
			{
				Few
			} else {
				Other
			}
		},
		"es" => |number| {
			if number.n == Some(1) {
				One
			} else if number.i != 0 && number.i % 1000000 == 0 && number.v == 0 {
				Many
			} else {
				Other
			}
		},
		"ff" | "hy" | "kab" => |number| {
			if matches!(number.i, 0 | 1) {
				One
			} else {
				Other
			}
		},
		"fr" | "pt" => |number| {
			if matches!(number.i, 0..=1) {
				One
			} else if number.i != 0 && number.i % 1000000 == 0 && number.v == 0 {
				Many
			} else {
				Other
			}
		},
		"ga" => |number| {
			if number.n == Some(1) {
				One
			} else if number.n == Some(2) {
				Two
			} else if matches!(number.n, Some(3..=6)) {
				Few
			} else if matches!(number.n, Some(7..=10)) {
				Many
			} else {
				Other
			}
		},
		"gd" => |number| {
			if matches!(number.n, Some(1 | 11)) {
				One
			} else if matches!(number.n, Some(2 | 12)) {
				Two
			} else if matches!(number.n, Some(3..=10 | 13..=19)) {
				Few
			} else {
				Other
			}
		},
		"gv" => |number| {
			if number.v == 0 && number.i % 10 == 1 {
				One
			} else if number.v == 0 && number.i % 10 == 2 {
				Two
			} else if number.v == 0 && matches!(number.i % 100, 0 | 20 | 40 | 60 | 80) {
				Few
			} else if number.v != 0 {
				Many
			} else {
				Other
			}
		},
		"he" => |number| {
			if number.i == 1 && number.v == 0 || number.i == 0 && number.v != 0 {
				One
			} else if number.i == 2 && number.v == 0 {
				Two
			} else {
				Other
			}
		},
		"is" => |number| {
			if number.t == 0 && number.i % 10 == 1 && number.i % 100 != 11
				|| number.t % 10 == 1 && number.t % 100 != 11
			{
				One
			} else {
				Other
			}
		},
		"iu" | "naq" | "sat" | "se" | "sma" | "smi" | "smj" | "smn" | "sms" => |number| {
			if number.n == Some(1) {
				One
			} else if number.n == Some(2) {
				Two
			} else {
				Other
			}
		},
		"kw" => |number| {
			if number.n == Some(0) {
				Zero
			} else if number.n == Some(1) {
				One
			} else if matches!(number.n.map(|n| n % 100), Some(2 | 22 | 42 | 62 | 82))
				|| number.n.map(|n| n % 1000) == Some(0)
					&& matches!(
						number.n.map(|n| n % 100000),
						Some(1000..=20000 | 40000 | 60000 | 80000)
					) || number.n != Some(0) && number.n.map(|n| n % 1000000) == Some(100000)
			{
				Two
			} else if matches!(number.n.map(|n| n % 100), Some(3 | 23 | 43 | 63 | 83)) {
				Few
			} else if number.n != Some(1)
				&& matches!(number.n.map(|n| n % 100), Some(1 | 21 | 41 | 61 | 81))
			{
				Many
			} else {
				Other
			}
		},
		"lag" => |number| {
			if number.n == Some(0) {
				Zero
			} else if matches!(number.i, 0 | 1) && number.n != Some(0) {
				One
			} else {
				Other
			}
		},
		"lt" => |number| {
			if number.n.map(|n| n % 10) == Some(1)
				&& !matches!(number.n.map(|n| n % 100), Some(11..=19))
			{
				One
			} else if matches!(number.n.map(|n| n % 10), Some(2..=9))
				&& !matches!(number.n.map(|n| n % 100), Some(11..=19))
			{
				Few
			} else if number.f != 0 {
				Many
			} else {
				Other
			}
		},
		"lv" | "prg" => |number| {
			if number.n.map(|n| n % 10) == Some(0)
				|| matches!(number.n.map(|n| n % 100), Some(11..=19))
				|| number.v == 2 && matches!(number.f % 100, 11..=19)
			{
				Zero
			} else if number.n.map(|n| n % 10) == Some(1) && number.n.map(|n| n % 100) != Some(11)
				|| number.v == 2 && number.f % 10 == 1 && number.f % 100 != 11
				|| number.v != 2 && number.f % 10 == 1
			{
				One
			} else {
				Other
			}
		},
		"mk" => |number| {
			if number.v == 0 && number.i % 10 == 1 && number.i % 100 != 11
				|| number.f % 10 == 1 && number.f % 100 != 11
			{
				One
			} else {
				Other
			}
		},
		"mo" | "ro" => |number| {
			if number.i == 1 && number.v == 0 {
				One
			} else if number.v != 0
				|| number.n == Some(0)
				|| number.n != Some(1) && matches!(number.n.map(|n| n % 100), Some(1..=19))
			{
				Few
			} else {
				Other
			}
		},
		"mt" => |number| {
			if number.n == Some(1) {
				One
			} else if number.n == Some(2) {
				Two
			} else if number.n == Some(0) || matches!(number.n.map(|n| n % 100), Some(3..=10)) {
				Few
			} else if matches!(number.n.map(|n| n % 100), Some(11..=19)) {
				Many
			} else {
				Other
			}
		},
		"pl" => |number| {
			if number.i == 1 && number.v == 0 {
				One
			} else if number.v == 0
				&& matches!(number.i % 10, 2..=4)
				&& !matches!(number.i % 100, 12..=14)
			{
				Few
			} else if number.v == 0 && number.i != 1 && matches!(number.i % 10, 0..=1)
				|| number.v == 0 && matches!(number.i % 10, 5..=9)
				|| number.v == 0 && matches!(number.i % 100, 12..=14)
			{
				Many
			} else {
				Other
			}
		},
		"ru" | "uk" => |number| {
			if number.v == 0 && number.i % 10 == 1 && number.i % 100 != 11 {
				One
			} else if number.v == 0
				&& matches!(number.i % 10, 2..=4)
				&& !matches!(number.i % 100, 12..=14)
			{
				Few
			} else if number.v == 0 && number.i % 10 == 0
				|| number.v == 0 && matches!(number.i % 10, 5..=9)
				|| number.v == 0 && matches!(number.i % 100, 11..=14)
			{
				Many
			} else {
				Other
			}
		},
		"sgs" => |number| {
			if number.n.map(|n| n % 10) == Some(1) && number.n.map(|n| n % 100) != Some(11) {
				One
			} else if number.n == Some(2) {
				Two
			} else if number.n != Some(2)
				&& matches!(number.n.map(|n| n % 10), Some(2..=9))
				&& !matches!(number.n.map(|n| n % 100), Some(11..=19))
			{
				Few
			} else if number.f != 0 {
				Many
			} else {
				Other
			}
		},
		"shi" => |number| {
			if number.i == 0 || number.n == Some(1) {
				One
			} else if matches!(number.n, Some(2..=10)) {
				Few
			} else {
				Other
			}
		},
		"si" => |number| {
			if matches!(number.n, Some(0 | 1)) || number.i == 0 && number.f == 1 {
				One
			} else {
				Other
			}
		},
		"sl" => |number| {
			if number.v == 0 && number.i % 100 == 1 {
				One
			} else if number.v == 0 && number.i % 100 == 2 {
				Two
			} else if number.v == 0 && matches!(number.i % 100, 3..=4) || number.v != 0 {
				Few
			} else {
				Other
			}
		},
		"tzm" => |number| {
			if matches!(number.n, Some(0..=1)) || matches!(number.n, Some(11..=99)) {
				One
			} else {
				Other
			}
		},
		_ => return None,
	})
}

/// The rule a language names places by.
pub(super) fn ordinal(tag: &str) -> Option<Rule> {
	Some(match tag {
		"af" => |number| {
			if matches!(number.i % 100, 2..=19) {
				Few
			} else {
				Other
			}
		},
		"am" | "an" | "ar" | "ast" | "bs" | "ce" | "cs" | "cv" | "da" | "de" | "dsb" | "el"
		| "et" | "eu" | "fa" | "fi" | "fy" | "gl" | "gsw" | "he" | "hr" | "hsb" | "ia" | "id"
		| "ie" | "is" | "ja" | "km" | "kn" | "ko" | "ky" | "lt" | "lv" | "ml" | "mn" | "my"
		| "nb" | "nl" | "no" | "pa" | "pl" | "prg" | "ps" | "pt" | "ru" | "sd" | "sh" | "si"
		| "sk" | "sl" | "sr" | "sw" | "ta" | "te" | "tg" | "th" | "tpi" | "tr" | "ur" | "uz"
		| "yue" | "zh" | "zu" => |_| Other,
		"as" | "bn" => |number| {
			if matches!(number.n, Some(1 | 5 | 7 | 8 | 9 | 10)) {
				One
			} else if matches!(number.n, Some(2 | 3)) {
				Two
			} else if number.n == Some(4) {
				Few
			} else if number.n == Some(6) {
				Many
			} else {
				Other
			}
		},
		"az" => |number| {
			if matches!(number.i % 10, 1 | 2 | 5 | 7 | 8)
				|| matches!(number.i % 100, 20 | 50 | 70 | 80)
			{
				One
			} else if matches!(number.i % 10, 3 | 4)
				|| matches!(
					number.i % 1000,
					100 | 200 | 300 | 400 | 500 | 600 | 700 | 800 | 900
				) {
				Few
			} else if number.i == 0 || number.i % 10 == 6 || matches!(number.i % 100, 40 | 60 | 90)
			{
				Many
			} else {
				Other
			}
		},
		"bal" | "fil" | "fr" | "ga" | "hy" | "lo" | "mo" | "ms" | "ro" | "tl" | "vi" => |number| {
			if number.n == Some(1) { One } else { Other }
		},
		"be" => |number| {
			if matches!(number.n.map(|n| n % 10), Some(2 | 3))
				&& !matches!(number.n.map(|n| n % 100), Some(12 | 13))
			{
				Few
			} else {
				Other
			}
		},
		"bg" => |number| {
			if number.i % 10 == 1 && number.i % 100 != 11 {
				One
			} else if number.i % 10 == 2 && number.i % 100 != 12 {
				Two
			} else if matches!(number.i % 10, 3 | 4) && !matches!(number.i % 100, 13 | 14) {
				Few
			} else {
				Other
			}
		},
		"blo" => |number| {
			if number.i == 0 {
				Zero
			} else if number.i == 1 {
				One
			} else if matches!(number.i, 2 | 3 | 4 | 5 | 6) {
				Few
			} else {
				Other
			}
		},
		"ca" => |number| {
			if matches!(number.n, Some(1 | 3)) {
				One
			} else if number.n == Some(2) {
				Two
			} else if number.n == Some(4) {
				Few
			} else {
				Other
			}
		},
		"cy" => |number| {
			if matches!(number.n, Some(0 | 7 | 8 | 9)) {
				Zero
			} else if number.n == Some(1) {
				One
			} else if number.n == Some(2) {
				Two
			} else if matches!(number.n, Some(3 | 4)) {
				Few
			} else if matches!(number.n, Some(5 | 6)) {
				Many
			} else {
				Other
			}
		},
		"en" => |number| {
			if number.n.map(|n| n % 10) == Some(1) && number.n.map(|n| n % 100) != Some(11) {
				One
			} else if number.n.map(|n| n % 10) == Some(2) && number.n.map(|n| n % 100) != Some(12) {
				Two
			} else if number.n.map(|n| n % 10) == Some(3) && number.n.map(|n| n % 100) != Some(13) {
				Few
			} else {
				Other
			}
		},
		"es" => |number| {
			if matches!(number.n.map(|n| n % 10), Some(1 | 3))
				&& number.n.map(|n| n % 100) != Some(11)
			{
				One
			} else {
				Other
			}
		},
		"gd" => |number| {
			if matches!(number.n, Some(1 | 11)) {
				One
			} else if matches!(number.n, Some(2 | 12)) {
				Two
			} else if matches!(number.n, Some(3 | 13)) {
				Few
			} else {
				Other
			}
		},
		"gu" | "hi" => |number| {
			if number.n == Some(1) {
				One
			} else if matches!(number.n, Some(2 | 3)) {
				Two
			} else if number.n == Some(4) {
				Few
			} else if number.n == Some(6) {
				Many
			} else {
				Other
			}
		},
		"hu" => |number| {
			if matches!(number.n, Some(1 | 5)) {
				One
			} else {
				Other
			}
		},
		"it" | "lld" | "sc" | "vec" => |number| {
			if matches!(number.n, Some(11 | 8 | 80 | 800)) {
				Many
			} else {
				Other
			}
		},
		"ka" => |number| {
			if number.i == 1 {
				One
			} else if number.i == 0 || matches!(number.i % 100, 2..=20 | 40 | 60 | 80) {
				Many
			} else {
				Other
			}
		},
		"kk" => |number| {
			if number.n.map(|n| n % 10) == Some(6)
				|| number.n.map(|n| n % 10) == Some(9)
				|| number.n.map(|n| n % 10) == Some(0) && number.n != Some(0)
			{
				Many
			} else {
				Other
			}
		},
		"kok" | "mr" => |number| {
			if number.n == Some(1) {
				One
			} else if matches!(number.n, Some(2 | 3)) {
				Two
			} else if number.n == Some(4) {
				Few
			} else {
				Other
			}
		},
		"kw" => |number| {
			if matches!(number.n, Some(1..=4))
				|| matches!(
					number.n.map(|n| n % 100),
					Some(1..=4 | 21..=24 | 41..=44 | 61..=64 | 81..=84)
				) {
				One
			} else if number.n == Some(5) || number.n.map(|n| n % 100) == Some(5) {
				Many
			} else {
				Other
			}
		},
		"lij" | "scn" => |number| {
			if matches!(number.n, Some(11 | 8 | 80..=89 | 800..=899)) {
				Many
			} else {
				Other
			}
		},
		"mk" => |number| {
			if number.i % 10 == 1 && number.i % 100 != 11 {
				One
			} else if number.i % 10 == 2 && number.i % 100 != 12 {
				Two
			} else if matches!(number.i % 10, 7 | 8) && !matches!(number.i % 100, 17 | 18) {
				Many
			} else {
				Other
			}
		},
		"ne" => |number| {
			if matches!(number.n, Some(1..=4)) {
				One
			} else {
				Other
			}
		},
		"or" => |number| {
			if matches!(number.n, Some(1 | 5 | 7..=9)) {
				One
			} else if matches!(number.n, Some(2 | 3)) {
				Two
			} else if number.n == Some(4) {
				Few
			} else if number.n == Some(6) {
				Many
			} else {
				Other
			}
		},
		"sq" => |number| {
			if number.n == Some(1) {
				One
			} else if number.n.map(|n| n % 10) == Some(4) && number.n.map(|n| n % 100) != Some(14) {
				Many
			} else {
				Other
			}
		},
		"sv" => |number| {
			if matches!(number.n.map(|n| n % 10), Some(1 | 2))
				&& !matches!(number.n.map(|n| n % 100), Some(11 | 12))
			{
				One
			} else {
				Other
			}
		},
		"tk" => |number| {
			if matches!(number.n.map(|n| n % 10), Some(6 | 9)) || number.n == Some(10) {
				Few
			} else {
				Other
			}
		},
		"uk" => |number| {
			if number.n.map(|n| n % 10) == Some(3) && number.n.map(|n| n % 100) != Some(13) {
				Few
			} else {
				Other
			}
		},
		_ => return None,
	})
}
