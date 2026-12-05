//! Which email addresses may be used here: only some domains, never some
//! others, no throwaway domains, and no `+tag` subaddresses. The rules
//! apply wherever an address enters: sending it a code, an account made
//! for it, adding it to an account, and a provider's sign-up.

use std::collections::HashSet;
use std::sync::OnceLock;

use leptoskit_db::Email;

/// Throwaway email domains, one a line.
const DISPOSABLE: &str = include_str!("addresses/disposable.txt");

/// Which addresses may sign up, be sent codes, and be added to accounts,
/// for [`AuthBuilder::addresses`](crate::AuthBuilder::addresses). Each
/// entry in `allow` and `block` is a domain, such as `example.com`; every
/// domain under one, such as `*.example.com`; or one address, such as
/// `ada@example.com`. Everything is allowed by default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddressRules {
	/// Only these may be used, when any are named: a company's own app
	/// names its domain.
	pub allow: Vec<String>,
	/// These may never be used, even when `allow` names them.
	pub block: Vec<String>,
	/// Refuses addresses at the 10,000-odd throwaway domains of the
	/// bundled [disposable-email-domains](https://github.com/disposable-email-domains/disposable-email-domains)
	/// list, and every domain under them.
	pub block_disposable: bool,
	/// Refuses addresses with a `+tag`, such as `ada+trial2@example.com`,
	/// which reach the same inbox as `ada@example.com` and make a new
	/// account each.
	pub block_subaddresses: bool,
}

/// Why an address may not be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
	/// It isn't one `allow` names.
	NotAllowed,
	/// `block` names it.
	Blocked,
	/// Its domain is a throwaway one.
	Disposable,
	/// It has a `+tag`.
	Subaddress,
}

impl Refusal {
	/// What the person is told.
	pub(crate) const fn message(self) -> &'static str {
		match self {
			Self::NotAllowed | Self::Blocked => "that email address can't be used here",
			Self::Disposable => {
				"that email address is a throwaway one; use one you'll keep reading"
			}
			Self::Subaddress => "use your email address without the part after the +",
		}
	}
}

impl AddressRules {
	/// Whether no rule is set, so every address may be used.
	pub(crate) fn allows_everything(&self) -> bool {
		self.allow.is_empty()
			&& self.block.is_empty()
			&& !self.block_disposable
			&& !self.block_subaddresses
	}

	/// Why `address` may not be used, if it may not.
	pub(crate) fn refuses(&self, address: &Email) -> Option<Refusal> {
		let address = address.as_str();
		let (local, domain) = address.rsplit_once('@')?;

		if self.block.iter().any(|rule| matches(rule, address, domain)) {
			return Some(Refusal::Blocked);
		}

		if !self.allow.is_empty() && !self.allow.iter().any(|rule| matches(rule, address, domain)) {
			return Some(Refusal::NotAllowed);
		}

		if self.block_disposable && disposable(domain) {
			return Some(Refusal::Disposable);
		}

		if self.block_subaddresses && local.contains('+') {
			return Some(Refusal::Subaddress);
		}

		None
	}
}

/// Whether `rule` names `address`, whose domain is `domain`. Rules are
/// compared without case, and the address is already lowercase.
fn matches(rule: &str, address: &str, domain: &str) -> bool {
	let rule = rule.trim().to_ascii_lowercase();

	if rule.contains('@') {
		return rule == address;
	}

	match rule.strip_prefix("*.") {
		Some(parent) => domain
			.strip_suffix(parent)
			.is_some_and(|sub| sub.ends_with('.') && sub.len() > 1),
		None => domain == rule,
	}
}

/// Whether `domain`, or a domain it's under, is on the throwaway list.
pub(crate) fn disposable(domain: &str) -> bool {
	static DOMAINS: OnceLock<HashSet<&'static str>> = OnceLock::new();
	let domains = DOMAINS.get_or_init(|| {
		DISPOSABLE
			.lines()
			.map(str::trim)
			.filter(|line| !line.is_empty() && !line.starts_with('#'))
			.collect()
	});

	let mut candidate = domain;

	loop {
		if domains.contains(candidate) {
			return true;
		}

		match candidate.split_once('.') {
			// Stop before a bare suffix, such as `com`.
			Some((_, parent)) if parent.contains('.') => candidate = parent,
			_ => return false,
		}
	}
}

#[cfg(test)]
mod tests {
	use leptoskit_db::Email;

	use super::AddressRules;
	use super::Refusal;

	fn refusal(rules: &AddressRules, address: &str) -> Option<Refusal> {
		rules.refuses(&Email::parse(address).unwrap())
	}

	#[test]
	fn everything_is_allowed_by_default() {
		let rules = AddressRules::default();
		assert!(rules.allows_everything());

		for address in [
			"ada@example.com",
			"ada+trial@example.com",
			"x@mailinator.com",
		] {
			assert_eq!(refusal(&rules, address), None, "{address}");
		}
	}

	#[test]
	fn the_allow_list_names_domains_subdomains_and_addresses() {
		let rules = AddressRules {
			allow: vec![
				"example.com".into(),
				"*.Example.org".into(),
				"grace@gmail.com".into(),
			],
			..AddressRules::default()
		};

		for allowed in [
			"ada@example.com",
			"ada@eu.example.org",
			"ada@a.b.example.org",
			"Grace@Gmail.com",
		] {
			assert_eq!(refusal(&rules, allowed), None, "{allowed}");
		}

		for refused in [
			"ada@sub.example.com",
			"ada@example.org",
			"ada@notexample.org",
			"ada@gmail.com",
			"ada@example.com.evil.example",
		] {
			assert_eq!(
				refusal(&rules, refused),
				Some(Refusal::NotAllowed),
				"{refused}"
			);
		}
	}

	#[test]
	fn the_block_list_wins_over_the_allow_list() {
		let rules = AddressRules {
			allow: vec!["*.example.com".into()],
			block: vec!["guests.example.com".into(), "mallory@eu.example.com".into()],
			..AddressRules::default()
		};
		assert_eq!(refusal(&rules, "ada@eu.example.com"), None);
		assert_eq!(
			refusal(&rules, "ada@guests.example.com"),
			Some(Refusal::Blocked)
		);
		assert_eq!(
			refusal(&rules, "mallory@eu.example.com"),
			Some(Refusal::Blocked)
		);
	}

	#[test]
	fn throwaway_domains_and_subaddresses_are_refused_when_asked() {
		let rules = AddressRules {
			block_disposable: true,
			block_subaddresses: true,
			..AddressRules::default()
		};
		assert_eq!(
			refusal(&rules, "x@mailinator.com"),
			Some(Refusal::Disposable)
		);
		assert_eq!(
			refusal(&rules, "x@inbox.mailinator.com"),
			Some(Refusal::Disposable),
			"a domain under a throwaway one"
		);
		assert_eq!(
			refusal(&rules, "ada+trial2@example.com"),
			Some(Refusal::Subaddress)
		);

		for kept in [
			"ada@gmail.com",
			"ada@outlook.com",
			"ada@icloud.com",
			"ada@proton.me",
			"ada@example.com",
		] {
			assert_eq!(refusal(&rules, kept), None, "{kept}");
		}
	}
}
