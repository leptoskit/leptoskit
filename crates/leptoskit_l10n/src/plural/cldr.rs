//! The plural rules of CLDR 49.0.0, one function for each shared
//! rule and a table from the languages that use it.
//!
//! `cargo run -p leptoskit_l10n_codegen --example update_cldr` writes this.
#![allow(
	clippy::manual_range_patterns,
	clippy::nonminimal_bool,
	clippy::unreadable_literal,
	reason = "the conditions are written the way CLDR writes them"
)]

use super::Operands;
use super::PluralCategory;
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
		| "ug" | "uz" | "ve" | "vo" | "vun" | "wae" | "xh" | "xog" => cardinal_af,
		"ak" | "bho" | "csw" | "guw" | "ln" | "mg" | "nso" | "pa" | "ti" | "wa" => cardinal_ak,
		"am" | "as" | "bn" | "doi" | "fa" | "gu" | "hi" | "kn" | "kok" | "pcm" | "tg" | "vi"
		| "zu" => cardinal_am,
		"ar" | "ars" => cardinal_ar,
		"ast" | "de" | "en" | "et" | "fi" | "fy" | "ia" | "ie" | "io" | "lij" | "nl" | "sc"
		| "sv" | "sw" | "ur" | "yi" => cardinal_ast,
		"be" => cardinal_be,
		"blo" | "cv" | "ksh" => cardinal_blo,
		"bm" | "bo" | "dz" | "hnj" | "id" | "ig" | "ii" | "ja" | "jbo" | "jv" | "jw" | "kde"
		| "kea" | "km" | "ko" | "lkt" | "lo" | "ms" | "my" | "nqo" | "osa" | "sah" | "ses"
		| "sg" | "su" | "th" | "to" | "tpi" | "wo" | "yo" | "yue" | "zh" => cardinal_bm,
		"br" => cardinal_br,
		"bs" | "hr" | "sh" | "sr" => cardinal_bs,
		"ca" | "gl" | "it" | "lld" | "pt-PT" | "scn" | "vec" => cardinal_ca,
		"ceb" | "fil" | "tl" => cardinal_ceb,
		"cs" | "sk" => cardinal_cs,
		"cy" => cardinal_cy,
		"da" => cardinal_da,
		"dsb" | "hsb" => cardinal_dsb,
		"es" => cardinal_es,
		"ff" | "hy" | "kab" => cardinal_ff,
		"fr" | "pt" => cardinal_fr,
		"ga" => cardinal_ga,
		"gd" => cardinal_gd,
		"gv" => cardinal_gv,
		"he" => cardinal_he,
		"is" => cardinal_is,
		"iu" | "naq" | "sat" | "se" | "sma" | "smi" | "smj" | "smn" | "sms" => cardinal_iu,
		"kw" => cardinal_kw,
		"lag" => cardinal_lag,
		"lt" => cardinal_lt,
		"lv" | "prg" => cardinal_lv,
		"mk" => cardinal_mk,
		"mo" | "ro" => cardinal_mo,
		"mt" => cardinal_mt,
		"pl" => cardinal_pl,
		"ru" | "uk" => cardinal_ru,
		"sgs" => cardinal_sgs,
		"shi" => cardinal_shi,
		"si" => cardinal_si,
		"sl" => cardinal_sl,
		"tzm" => cardinal_tzm,
		_ => return None,
	})
}

fn cardinal_af(number: &Operands) -> PluralCategory {
	if number.n == Some(1) {
		return One;
	}

	Other
}

fn cardinal_ak(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(0..=1)) {
		return One;
	}

	Other
}

fn cardinal_am(number: &Operands) -> PluralCategory {
	if number.i == 0 || number.n == Some(1) {
		return One;
	}

	Other
}

fn cardinal_ar(number: &Operands) -> PluralCategory {
	if number.n == Some(0) {
		return Zero;
	}

	if number.n == Some(1) {
		return One;
	}

	if number.n == Some(2) {
		return Two;
	}

	if matches!(number.n.map(|n| n % 100), Some(3..=10)) {
		return Few;
	}

	if matches!(number.n.map(|n| n % 100), Some(11..=99)) {
		return Many;
	}

	Other
}

fn cardinal_ast(number: &Operands) -> PluralCategory {
	if number.i == 1 && number.v == 0 {
		return One;
	}

	Other
}

fn cardinal_be(number: &Operands) -> PluralCategory {
	if number.n.map(|n| n % 10) == Some(1) && number.n.map(|n| n % 100) != Some(11) {
		return One;
	}

	if matches!(number.n.map(|n| n % 10), Some(2..=4))
		&& !matches!(number.n.map(|n| n % 100), Some(12..=14))
	{
		return Few;
	}

	if number.n.is_some_and(|n| n.is_multiple_of(10))
		|| matches!(number.n.map(|n| n % 10), Some(5..=9))
		|| matches!(number.n.map(|n| n % 100), Some(11..=14))
	{
		return Many;
	}

	Other
}

fn cardinal_blo(number: &Operands) -> PluralCategory {
	if number.n == Some(0) {
		return Zero;
	}

	if number.n == Some(1) {
		return One;
	}

	Other
}

fn cardinal_bm(_: &Operands) -> PluralCategory {
	Other
}

fn cardinal_br(number: &Operands) -> PluralCategory {
	if number.n.map(|n| n % 10) == Some(1)
		&& !matches!(number.n.map(|n| n % 100), Some(11 | 71 | 91))
	{
		return One;
	}

	if number.n.map(|n| n % 10) == Some(2)
		&& !matches!(number.n.map(|n| n % 100), Some(12 | 72 | 92))
	{
		return Two;
	}

	if matches!(number.n.map(|n| n % 10), Some(3..=4 | 9))
		&& !matches!(number.n.map(|n| n % 100), Some(10..=19 | 70..=79 | 90..=99))
	{
		return Few;
	}

	if number.n != Some(0) && number.n.is_some_and(|n| n.is_multiple_of(1000000)) {
		return Many;
	}

	Other
}

fn cardinal_bs(number: &Operands) -> PluralCategory {
	if number.v == 0 && number.i % 10 == 1 && number.i % 100 != 11
		|| number.f % 10 == 1 && number.f % 100 != 11
	{
		return One;
	}

	if number.v == 0 && matches!(number.i % 10, 2..=4) && !matches!(number.i % 100, 12..=14)
		|| matches!(number.f % 10, 2..=4) && !matches!(number.f % 100, 12..=14)
	{
		return Few;
	}

	Other
}

fn cardinal_ca(number: &Operands) -> PluralCategory {
	if number.i == 1 && number.v == 0 {
		return One;
	}

	if number.i != 0 && number.i.is_multiple_of(1000000) && number.v == 0 {
		return Many;
	}

	Other
}

fn cardinal_ceb(number: &Operands) -> PluralCategory {
	if number.v == 0 && matches!(number.i, 1 | 2 | 3)
		|| number.v == 0 && !matches!(number.i % 10, 4 | 6 | 9)
		|| number.v != 0 && !matches!(number.f % 10, 4 | 6 | 9)
	{
		return One;
	}

	Other
}

fn cardinal_cs(number: &Operands) -> PluralCategory {
	if number.i == 1 && number.v == 0 {
		return One;
	}

	if matches!(number.i, 2..=4) && number.v == 0 {
		return Few;
	}

	if number.v != 0 {
		return Many;
	}

	Other
}

fn cardinal_cy(number: &Operands) -> PluralCategory {
	if number.n == Some(0) {
		return Zero;
	}

	if number.n == Some(1) {
		return One;
	}

	if number.n == Some(2) {
		return Two;
	}

	if number.n == Some(3) {
		return Few;
	}

	if number.n == Some(6) {
		return Many;
	}

	Other
}

fn cardinal_da(number: &Operands) -> PluralCategory {
	if number.n == Some(1) || number.t != 0 && matches!(number.i, 0 | 1) {
		return One;
	}

	Other
}

fn cardinal_dsb(number: &Operands) -> PluralCategory {
	if number.v == 0 && number.i % 100 == 1 || number.f % 100 == 1 {
		return One;
	}

	if number.v == 0 && number.i % 100 == 2 || number.f % 100 == 2 {
		return Two;
	}

	if number.v == 0 && matches!(number.i % 100, 3..=4) || matches!(number.f % 100, 3..=4) {
		return Few;
	}

	Other
}

fn cardinal_es(number: &Operands) -> PluralCategory {
	if number.n == Some(1) {
		return One;
	}

	if number.i != 0 && number.i.is_multiple_of(1000000) && number.v == 0 {
		return Many;
	}

	Other
}

fn cardinal_ff(number: &Operands) -> PluralCategory {
	if matches!(number.i, 0 | 1) {
		return One;
	}

	Other
}

fn cardinal_fr(number: &Operands) -> PluralCategory {
	if matches!(number.i, 0..=1) {
		return One;
	}

	if number.i != 0 && number.i.is_multiple_of(1000000) && number.v == 0 {
		return Many;
	}

	Other
}

fn cardinal_ga(number: &Operands) -> PluralCategory {
	if number.n == Some(1) {
		return One;
	}

	if number.n == Some(2) {
		return Two;
	}

	if matches!(number.n, Some(3..=6)) {
		return Few;
	}

	if matches!(number.n, Some(7..=10)) {
		return Many;
	}

	Other
}

fn cardinal_gd(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(1 | 11)) {
		return One;
	}

	if matches!(number.n, Some(2 | 12)) {
		return Two;
	}

	if matches!(number.n, Some(3..=10 | 13..=19)) {
		return Few;
	}

	Other
}

fn cardinal_gv(number: &Operands) -> PluralCategory {
	if number.v == 0 && number.i % 10 == 1 {
		return One;
	}

	if number.v == 0 && number.i % 10 == 2 {
		return Two;
	}

	if number.v == 0 && matches!(number.i % 100, 0 | 20 | 40 | 60 | 80) {
		return Few;
	}

	if number.v != 0 {
		return Many;
	}

	Other
}

fn cardinal_he(number: &Operands) -> PluralCategory {
	if number.i == 1 && number.v == 0 || number.i == 0 && number.v != 0 {
		return One;
	}

	if number.i == 2 && number.v == 0 {
		return Two;
	}

	Other
}

fn cardinal_is(number: &Operands) -> PluralCategory {
	if number.t == 0 && number.i % 10 == 1 && number.i % 100 != 11
		|| number.t % 10 == 1 && number.t % 100 != 11
	{
		return One;
	}

	Other
}

fn cardinal_iu(number: &Operands) -> PluralCategory {
	if number.n == Some(1) {
		return One;
	}

	if number.n == Some(2) {
		return Two;
	}

	Other
}

fn cardinal_kw(number: &Operands) -> PluralCategory {
	if number.n == Some(0) {
		return Zero;
	}

	if number.n == Some(1) {
		return One;
	}

	if matches!(number.n.map(|n| n % 100), Some(2 | 22 | 42 | 62 | 82))
		|| number.n.is_some_and(|n| n.is_multiple_of(1000))
			&& matches!(
				number.n.map(|n| n % 100000),
				Some(1000..=20000 | 40000 | 60000 | 80000)
			) || number.n != Some(0) && number.n.map(|n| n % 1000000) == Some(100000)
	{
		return Two;
	}

	if matches!(number.n.map(|n| n % 100), Some(3 | 23 | 43 | 63 | 83)) {
		return Few;
	}

	if number.n != Some(1) && matches!(number.n.map(|n| n % 100), Some(1 | 21 | 41 | 61 | 81)) {
		return Many;
	}

	Other
}

fn cardinal_lag(number: &Operands) -> PluralCategory {
	if number.n == Some(0) {
		return Zero;
	}

	if matches!(number.i, 0 | 1) && number.n != Some(0) {
		return One;
	}

	Other
}

fn cardinal_lt(number: &Operands) -> PluralCategory {
	if number.n.map(|n| n % 10) == Some(1) && !matches!(number.n.map(|n| n % 100), Some(11..=19)) {
		return One;
	}

	if matches!(number.n.map(|n| n % 10), Some(2..=9))
		&& !matches!(number.n.map(|n| n % 100), Some(11..=19))
	{
		return Few;
	}

	if number.f != 0 {
		return Many;
	}

	Other
}

fn cardinal_lv(number: &Operands) -> PluralCategory {
	if number.n.is_some_and(|n| n.is_multiple_of(10))
		|| matches!(number.n.map(|n| n % 100), Some(11..=19))
		|| number.v == 2 && matches!(number.f % 100, 11..=19)
	{
		return Zero;
	}

	if number.n.map(|n| n % 10) == Some(1) && number.n.map(|n| n % 100) != Some(11)
		|| number.v == 2 && number.f % 10 == 1 && number.f % 100 != 11
		|| number.v != 2 && number.f % 10 == 1
	{
		return One;
	}

	Other
}

fn cardinal_mk(number: &Operands) -> PluralCategory {
	if number.v == 0 && number.i % 10 == 1 && number.i % 100 != 11
		|| number.f % 10 == 1 && number.f % 100 != 11
	{
		return One;
	}

	Other
}

fn cardinal_mo(number: &Operands) -> PluralCategory {
	if number.i == 1 && number.v == 0 {
		return One;
	}

	if number.v != 0
		|| number.n == Some(0)
		|| number.n != Some(1) && matches!(number.n.map(|n| n % 100), Some(1..=19))
	{
		return Few;
	}

	Other
}

fn cardinal_mt(number: &Operands) -> PluralCategory {
	if number.n == Some(1) {
		return One;
	}

	if number.n == Some(2) {
		return Two;
	}

	if number.n == Some(0) || matches!(number.n.map(|n| n % 100), Some(3..=10)) {
		return Few;
	}

	if matches!(number.n.map(|n| n % 100), Some(11..=19)) {
		return Many;
	}

	Other
}

fn cardinal_pl(number: &Operands) -> PluralCategory {
	if number.i == 1 && number.v == 0 {
		return One;
	}

	if number.v == 0 && matches!(number.i % 10, 2..=4) && !matches!(number.i % 100, 12..=14) {
		return Few;
	}

	if number.v == 0 && number.i != 1 && matches!(number.i % 10, 0..=1)
		|| number.v == 0 && matches!(number.i % 10, 5..=9)
		|| number.v == 0 && matches!(number.i % 100, 12..=14)
	{
		return Many;
	}

	Other
}

fn cardinal_ru(number: &Operands) -> PluralCategory {
	if number.v == 0 && number.i % 10 == 1 && number.i % 100 != 11 {
		return One;
	}

	if number.v == 0 && matches!(number.i % 10, 2..=4) && !matches!(number.i % 100, 12..=14) {
		return Few;
	}

	if number.v == 0 && number.i.is_multiple_of(10)
		|| number.v == 0 && matches!(number.i % 10, 5..=9)
		|| number.v == 0 && matches!(number.i % 100, 11..=14)
	{
		return Many;
	}

	Other
}

fn cardinal_sgs(number: &Operands) -> PluralCategory {
	if number.n.map(|n| n % 10) == Some(1) && number.n.map(|n| n % 100) != Some(11) {
		return One;
	}

	if number.n == Some(2) {
		return Two;
	}

	if number.n != Some(2)
		&& matches!(number.n.map(|n| n % 10), Some(2..=9))
		&& !matches!(number.n.map(|n| n % 100), Some(11..=19))
	{
		return Few;
	}

	if number.f != 0 {
		return Many;
	}

	Other
}

fn cardinal_shi(number: &Operands) -> PluralCategory {
	if number.i == 0 || number.n == Some(1) {
		return One;
	}

	if matches!(number.n, Some(2..=10)) {
		return Few;
	}

	Other
}

fn cardinal_si(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(0 | 1)) || number.i == 0 && number.f == 1 {
		return One;
	}

	Other
}

fn cardinal_sl(number: &Operands) -> PluralCategory {
	if number.v == 0 && number.i % 100 == 1 {
		return One;
	}

	if number.v == 0 && number.i % 100 == 2 {
		return Two;
	}

	if number.v == 0 && matches!(number.i % 100, 3..=4) || number.v != 0 {
		return Few;
	}

	Other
}

fn cardinal_tzm(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(0..=1)) || matches!(number.n, Some(11..=99)) {
		return One;
	}

	Other
}

/// The rule a language names places by.
pub(super) fn ordinal(tag: &str) -> Option<Rule> {
	Some(match tag {
		"af" => ordinal_af,
		"am" | "an" | "ar" | "ast" | "bs" | "ce" | "cs" | "cv" | "da" | "de" | "dsb" | "el"
		| "et" | "eu" | "fa" | "fi" | "fy" | "gl" | "gsw" | "he" | "hr" | "hsb" | "ia" | "id"
		| "ie" | "is" | "ja" | "km" | "kn" | "ko" | "ky" | "lt" | "lv" | "ml" | "mn" | "my"
		| "nb" | "nl" | "no" | "pa" | "pl" | "prg" | "ps" | "pt" | "ru" | "sd" | "sh" | "si"
		| "sk" | "sl" | "sr" | "sw" | "ta" | "te" | "tg" | "th" | "tpi" | "tr" | "ur" | "uz"
		| "yue" | "zh" | "zu" => ordinal_am,
		"as" | "bn" => ordinal_as,
		"az" => ordinal_az,
		"bal" | "fil" | "fr" | "ga" | "hy" | "lo" | "mo" | "ms" | "ro" | "tl" | "vi" => ordinal_bal,
		"be" => ordinal_be,
		"bg" => ordinal_bg,
		"blo" => ordinal_blo,
		"ca" => ordinal_ca,
		"cy" => ordinal_cy,
		"en" => ordinal_en,
		"es" => ordinal_es,
		"gd" => ordinal_gd,
		"gu" | "hi" => ordinal_gu,
		"hu" => ordinal_hu,
		"it" | "lld" | "sc" | "vec" => ordinal_it,
		"ka" => ordinal_ka,
		"kk" => ordinal_kk,
		"kok" | "mr" => ordinal_kok,
		"kw" => ordinal_kw,
		"lij" | "scn" => ordinal_lij,
		"mk" => ordinal_mk,
		"ne" => ordinal_ne,
		"or" => ordinal_or,
		"sq" => ordinal_sq,
		"sv" => ordinal_sv,
		"tk" => ordinal_tk,
		"uk" => ordinal_uk,
		_ => return None,
	})
}

fn ordinal_af(number: &Operands) -> PluralCategory {
	if matches!(number.i % 100, 2..=19) {
		return Few;
	}

	Other
}

fn ordinal_am(_: &Operands) -> PluralCategory {
	Other
}

fn ordinal_as(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(1 | 5 | 7 | 8 | 9 | 10)) {
		return One;
	}

	if matches!(number.n, Some(2 | 3)) {
		return Two;
	}

	if number.n == Some(4) {
		return Few;
	}

	if number.n == Some(6) {
		return Many;
	}

	Other
}

fn ordinal_az(number: &Operands) -> PluralCategory {
	if matches!(number.i % 10, 1 | 2 | 5 | 7 | 8) || matches!(number.i % 100, 20 | 50 | 70 | 80) {
		return One;
	}

	if matches!(number.i % 10, 3 | 4)
		|| matches!(
			number.i % 1000,
			100 | 200 | 300 | 400 | 500 | 600 | 700 | 800 | 900
		) {
		return Few;
	}

	if number.i == 0 || number.i % 10 == 6 || matches!(number.i % 100, 40 | 60 | 90) {
		return Many;
	}

	Other
}

fn ordinal_bal(number: &Operands) -> PluralCategory {
	if number.n == Some(1) {
		return One;
	}

	Other
}

fn ordinal_be(number: &Operands) -> PluralCategory {
	if matches!(number.n.map(|n| n % 10), Some(2 | 3))
		&& !matches!(number.n.map(|n| n % 100), Some(12 | 13))
	{
		return Few;
	}

	Other
}

fn ordinal_bg(number: &Operands) -> PluralCategory {
	if number.i % 10 == 1 && number.i % 100 != 11 {
		return One;
	}

	if number.i % 10 == 2 && number.i % 100 != 12 {
		return Two;
	}

	if matches!(number.i % 10, 3 | 4) && !matches!(number.i % 100, 13 | 14) {
		return Few;
	}

	Other
}

fn ordinal_blo(number: &Operands) -> PluralCategory {
	if number.i == 0 {
		return Zero;
	}

	if number.i == 1 {
		return One;
	}

	if matches!(number.i, 2 | 3 | 4 | 5 | 6) {
		return Few;
	}

	Other
}

fn ordinal_ca(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(1 | 3)) {
		return One;
	}

	if number.n == Some(2) {
		return Two;
	}

	if number.n == Some(4) {
		return Few;
	}

	Other
}

fn ordinal_cy(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(0 | 7 | 8 | 9)) {
		return Zero;
	}

	if number.n == Some(1) {
		return One;
	}

	if number.n == Some(2) {
		return Two;
	}

	if matches!(number.n, Some(3 | 4)) {
		return Few;
	}

	if matches!(number.n, Some(5 | 6)) {
		return Many;
	}

	Other
}

fn ordinal_en(number: &Operands) -> PluralCategory {
	if number.n.map(|n| n % 10) == Some(1) && number.n.map(|n| n % 100) != Some(11) {
		return One;
	}

	if number.n.map(|n| n % 10) == Some(2) && number.n.map(|n| n % 100) != Some(12) {
		return Two;
	}

	if number.n.map(|n| n % 10) == Some(3) && number.n.map(|n| n % 100) != Some(13) {
		return Few;
	}

	Other
}

fn ordinal_es(number: &Operands) -> PluralCategory {
	if matches!(number.n.map(|n| n % 10), Some(1 | 3)) && number.n.map(|n| n % 100) != Some(11) {
		return One;
	}

	Other
}

fn ordinal_gd(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(1 | 11)) {
		return One;
	}

	if matches!(number.n, Some(2 | 12)) {
		return Two;
	}

	if matches!(number.n, Some(3 | 13)) {
		return Few;
	}

	Other
}

fn ordinal_gu(number: &Operands) -> PluralCategory {
	if number.n == Some(1) {
		return One;
	}

	if matches!(number.n, Some(2 | 3)) {
		return Two;
	}

	if number.n == Some(4) {
		return Few;
	}

	if number.n == Some(6) {
		return Many;
	}

	Other
}

fn ordinal_hu(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(1 | 5)) {
		return One;
	}

	Other
}

fn ordinal_it(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(11 | 8 | 80 | 800)) {
		return Many;
	}

	Other
}

fn ordinal_ka(number: &Operands) -> PluralCategory {
	if number.i == 1 {
		return One;
	}

	if number.i == 0 || matches!(number.i % 100, 2..=20 | 40 | 60 | 80) {
		return Many;
	}

	Other
}

fn ordinal_kk(number: &Operands) -> PluralCategory {
	if number.n.map(|n| n % 10) == Some(6)
		|| number.n.map(|n| n % 10) == Some(9)
		|| number.n.is_some_and(|n| n.is_multiple_of(10)) && number.n != Some(0)
	{
		return Many;
	}

	Other
}

fn ordinal_kok(number: &Operands) -> PluralCategory {
	if number.n == Some(1) {
		return One;
	}

	if matches!(number.n, Some(2 | 3)) {
		return Two;
	}

	if number.n == Some(4) {
		return Few;
	}

	Other
}

fn ordinal_kw(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(1..=4))
		|| matches!(
			number.n.map(|n| n % 100),
			Some(1..=4 | 21..=24 | 41..=44 | 61..=64 | 81..=84)
		) {
		return One;
	}

	if number.n == Some(5) || number.n.map(|n| n % 100) == Some(5) {
		return Many;
	}

	Other
}

fn ordinal_lij(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(11 | 8 | 80..=89 | 800..=899)) {
		return Many;
	}

	Other
}

fn ordinal_mk(number: &Operands) -> PluralCategory {
	if number.i % 10 == 1 && number.i % 100 != 11 {
		return One;
	}

	if number.i % 10 == 2 && number.i % 100 != 12 {
		return Two;
	}

	if matches!(number.i % 10, 7 | 8) && !matches!(number.i % 100, 17 | 18) {
		return Many;
	}

	Other
}

fn ordinal_ne(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(1..=4)) {
		return One;
	}

	Other
}

fn ordinal_or(number: &Operands) -> PluralCategory {
	if matches!(number.n, Some(1 | 5 | 7..=9)) {
		return One;
	}

	if matches!(number.n, Some(2 | 3)) {
		return Two;
	}

	if number.n == Some(4) {
		return Few;
	}

	if number.n == Some(6) {
		return Many;
	}

	Other
}

fn ordinal_sq(number: &Operands) -> PluralCategory {
	if number.n == Some(1) {
		return One;
	}

	if number.n.map(|n| n % 10) == Some(4) && number.n.map(|n| n % 100) != Some(14) {
		return Many;
	}

	Other
}

fn ordinal_sv(number: &Operands) -> PluralCategory {
	if matches!(number.n.map(|n| n % 10), Some(1 | 2))
		&& !matches!(number.n.map(|n| n % 100), Some(11 | 12))
	{
		return One;
	}

	Other
}

fn ordinal_tk(number: &Operands) -> PluralCategory {
	if matches!(number.n.map(|n| n % 10), Some(6 | 9)) || number.n == Some(10) {
		return Few;
	}

	Other
}

fn ordinal_uk(number: &Operands) -> PluralCategory {
	if number.n.map(|n| n % 10) == Some(3) && number.n.map(|n| n % 100) != Some(13) {
		return Few;
	}

	Other
}
