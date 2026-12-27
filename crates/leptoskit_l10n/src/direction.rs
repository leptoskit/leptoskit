//! Which way a locale's text runs.

use leptoskit_yoga::Direction;

use crate::Locale;
use crate::negotiate::written_in;

impl Locale {
	/// Which way the locale's text and rows run: right to left for Arabic,
	/// Hebrew, Persian, Urdu, and every other language written in such a
	/// script, and left to right for the rest. Give it to the element at the
	/// top of the screen, and everything inside follows:
	///
	/// ```
	/// use leptoskit_l10n::Locale;
	/// use leptoskit_yoga::Direction;
	///
	/// # fn main() -> Result<(), leptoskit_l10n::LocaleError> {
	/// assert_eq!(Locale::new("ar-EG")?.direction(), Direction::Rtl);
	/// assert_eq!(Locale::new("pt-BR")?.direction(), Direction::Ltr);
	/// // Punjabi is written in Gurmukhi in India and in Arabic in Pakistan.
	/// assert_eq!(Locale::new("pa-IN")?.direction(), Direction::Ltr);
	/// assert_eq!(Locale::new("pa-PK")?.direction(), Direction::Rtl);
	/// # Ok(())
	/// # }
	/// ```
	#[must_use]
	pub fn direction(&self) -> Direction {
		let right_to_left = written_in(self).map_or_else(
			|| {
				RTL_LANGUAGES
					.split(' ')
					.any(|known| known == self.language())
			},
			|script| RTL_SCRIPTS.contains(&script),
		);

		if right_to_left {
			Direction::Rtl
		} else {
			Direction::Ltr
		}
	}
}

/// The scripts Unicode writes right to left, from CLDR 49's script metadata.
const RTL_SCRIPTS: &[&str] = &[
	"Adlm", "Arab", "Armi", "Avst", "Chrs", "Cprt", "Elym", "Gara", "Hatr", "Hebr", "Hung", "Khar",
	"Lydi", "Mand", "Mani", "Mend", "Merc", "Mero", "Narb", "Nbat", "Nkoo", "Orkh", "Ougr", "Palm",
	"Phli", "Phlp", "Phnx", "Prti", "Rohg", "Samr", "Sarb", "Sidt", "Sogd", "Sogo", "Syrc", "Thaa",
	"Yezi",
];

/// The languages whose one likely script is in [`RTL_SCRIPTS`], from CLDR
/// 49's likely subtags. Those written in several scripts are left to
/// [`written_in`], which knows them by region.
const RTL_LANGUAGES: &str = "aao abh abv acm acq acw acx adf ae aeb aec aee aeq afb aib aii aij aiq ajp amw apc apd ar \
	arc arq ars ary arz ask atn auj auz avd avl ayh ayl ayn ayp azb bdz bej bft bgn bgp bhe \
	bhm bhn bjf bjm bqi brh brk bsh bsk chg cja ckb clh czk dcc def deh dgl dmk dml dv ecy \
	esh fa fay faz fia fub gbz ggg gha ghr gig gjk gju glh glk grr gwc gwf gwt gzi hac haz \
	hbo he hkh hnd hno hoh hrt hrz hss huy isk itk iw jad jat jbe jbn jdg ji jnd jog jpa jpr \
	jrb jye kbu kby kcy kfm khw klj kmz kqd ktl kvx kxp lad lah lhs lki lrc lrk lrl lsa lsd \
	lss luv luz mby mde mey mfa mfi mhj mid mki mnj mve mvy myz mzb mzn nli nlm nqo ntz nyq \
	oar obm odk omy oru ota otk oui pal pbt pgd phl phn phr phv plk prc prd prx ps psh psi \
	pst qxq rdb rhg rmt sam sbn scl sdb sdf sdg sdh sds sgr sgy shd shm shu shv siy siz skr \
	smp smy sog sqo sqt srh srz ssh sts swb syc syn syr tjo tks tmr tov tra trg trm trw ur \
	ush uzs vaf vgr vmh wbk wne wni wsv xco xhe xka xkc xkj xkp xld xly xmn xmr xna xpr xsa \
	xsd xvi ydg yhd yi yih yud zba zdj zrp zum";

#[cfg(test)]
mod tests {
	use unic_langid::LanguageIdentifier;

	use super::*;

	fn direction(tag: &str) -> Direction {
		Locale::new(tag).unwrap().direction()
	}

	#[test]
	fn a_script_in_the_tag_decides() {
		assert_eq!(direction("az-Arab"), Direction::Rtl);
		assert_eq!(direction("ar-Latn"), Direction::Ltr);
		assert_eq!(direction("en-Hebr"), Direction::Rtl);
	}

	#[test]
	fn a_language_written_in_several_scripts_follows_its_region() {
		assert_eq!(direction("uz"), Direction::Ltr);
		assert_eq!(direction("uz-AF"), Direction::Rtl);
		assert_eq!(direction("sd"), Direction::Rtl);
		assert_eq!(direction("sd-IN"), Direction::Ltr);
	}

	/// Every two- and three-letter language, checked against the CLDR tables
	/// in `unic-langid`. They are older than the ones here, so a language
	/// they don't know is skipped.
	#[test]
	fn every_language_agrees_with_cldr() {
		let letters = || b'a'..=b'z';
		let two = letters().flat_map(|a| letters().map(move |b| vec![a, b]));
		let three = letters()
			.flat_map(|a| letters().flat_map(move |b| letters().map(move |c| vec![a, b, c])));
		// CLDR has changed its mind about these since.
		let changed = ["grc", "mey", "pra", "slq", "wlo"];
		let mut right_to_left = 0;
		let mut disagree = Vec::new();

		for code in two.chain(three) {
			let tag = String::from_utf8(code).unwrap();
			let Ok(mut cldr) = tag.parse::<LanguageIdentifier>() else {
				continue;
			};

			if changed.contains(&&*tag) || !cldr.maximize() {
				continue;
			}

			let script = cldr.script.as_ref().unwrap().as_str();
			let expected = if RTL_SCRIPTS.contains(&script) {
				right_to_left += 1;
				Direction::Rtl
			} else {
				Direction::Ltr
			};

			if direction(&tag) != expected {
				disagree.push(format!("{tag} ({script})"));
			}
		}

		assert_eq!(disagree, Vec::<String>::new());

		assert!(
			right_to_left > 100,
			"only {right_to_left} languages checked"
		);
	}
}
