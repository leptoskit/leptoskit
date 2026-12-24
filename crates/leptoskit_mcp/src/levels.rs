//! Hierarchical, cumulative access levels for AI apps (`mcp::levels!`).
//!
//! Apps that want a progressive trust model — such as `Read only`,
//! `Suggest changes`, and `Full control` — can declare their levels once with
//! [`levels!`](crate::levels!). The generated enum implements
//! [`leptoskit_rpc::Scopes`] (so `Idp::scopes::<AccessLevel>()` works directly)
//! AND [`AccessLevels`] (so granting a higher level automatically satisfies
//! lower levels, consent screens can default-cap at a safer tier, and
//! [`Guide`](crate::Guide) can tailor instructions to the caller's level).

use serde::Deserialize;
use serde::Serialize;

/// Compile-time metadata for one access level in an [`AccessLevels`] enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LevelInfo {
	/// OAuth/PAT scope string (e.g. `"budget:read"`).
	pub scope: &'static str,
	/// Human-readable title for consent screens and UI badges (e.g. `"Read only"`).
	pub title: &'static str,
	/// Doc-comment lines describing what this level allows.
	pub docs: &'static str,
	/// Zero-based rank in declaration order (higher includes lower).
	pub order: usize,
	/// Whether consent screens preselect this tier as the default cap when an
	/// AI app requests a higher level.
	pub is_default_cap: bool,
}

impl LevelInfo {
	/// Collapses doc-comment lines into one clean sentence for consent UIs.
	#[must_use]
	pub fn description(&self) -> String {
		self.docs
			.lines()
			.map(str::trim)
			.filter(|line| !line.is_empty())
			.collect::<Vec<_>>()
			.join(" ")
	}
}

/// Trait implemented by [`levels!`](crate::levels!) enums.
///
/// Extends [`leptoskit_rpc::Scopes`] with cumulative ordering and optional
/// consent default capping.
pub trait AccessLevels: leptoskit_rpc::Scopes + Ord + Copy + 'static {
	/// Every declared level in ascending trust order.
	const LEVELS: &'static [LevelInfo];

	/// Index into [`Self::LEVELS`] of the `#[default_cap = ...]` tier, if set.
	const DEFAULT_CAP_INDEX: Option<usize>;

	/// The scope name carried on OAuth tokens and PATs.
	fn as_str(self) -> &'static str;

	/// Human-readable display title (e.g. `"Suggest changes"`).
	fn title(self) -> &'static str;

	/// Looks up a level from its scope string.
	fn from_scope(scope: &str) -> Option<Self>;

	/// Zero-based rank of this level (0 = lowest).
	fn order(self) -> usize;

	/// All scopes implied by granting this level (every level up to and
	/// including `self`).
	#[must_use]
	fn cumulative_scopes(self) -> Vec<&'static str> {
		let max_order = self.order();
		Self::LEVELS
			.iter()
			.filter(|level| level.order <= max_order)
			.map(|level| level.scope)
			.collect()
	}

	/// Resolves the highest access level present in `granted_scopes`.
	#[must_use]
	fn highest_in(granted_scopes: &[String]) -> Option<Self> {
		granted_scopes
			.iter()
			.filter_map(|scope| Self::from_scope(scope))
			.max()
	}
}

/// Serializable descriptor for one access level (used in [`McpManifest`](crate::McpManifest)
/// and `/.well-known/mcp-connect.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelDescriptor {
	/// OAuth/PAT scope string.
	pub scope: String,
	/// Human-readable display title.
	pub title: String,
	/// Plain-English description shown on consent and PAT screens.
	pub description: String,
	/// Ascending rank (`0` = lowest).
	pub order: usize,
	/// True if consent UIs preselect this level as a safer default cap.
	pub default_cap: bool,
	/// Cumulative scopes implied by selecting this tier.
	pub cumulative_scopes: Vec<String>,
}

/// Type-erased runtime view of an app's [`AccessLevels`] configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelSet {
	levels: Vec<LevelDescriptor>,
}

impl LevelSet {
	/// Builds a [`LevelSet`] from a concrete [`AccessLevels`] enum.
	#[must_use]
	pub fn from_enum<L: AccessLevels>() -> Self {
		let mut levels = Vec::with_capacity(L::LEVELS.len());

		for info in L::LEVELS {
			let cumulative_scopes = L::LEVELS
				.iter()
				.filter(|other| other.order <= info.order)
				.map(|other| other.scope.to_owned())
				.collect();
			levels.push(LevelDescriptor {
				scope: info.scope.to_owned(),
				title: info.title.to_owned(),
				description: info.description(),
				order: info.order,
				default_cap: info.is_default_cap,
				cumulative_scopes,
			});
		}

		Self { levels }
	}

	/// All declared levels in ascending trust order.
	#[must_use]
	pub fn levels(&self) -> &[LevelDescriptor] {
		&self.levels
	}

	/// Returns the default cap level, if configured.
	#[must_use]
	pub fn default_cap(&self) -> Option<&LevelDescriptor> {
		self.levels.iter().find(|level| level.default_cap)
	}

	/// Looks up a level by scope string.
	#[must_use]
	pub fn by_scope(&self, scope: &str) -> Option<&LevelDescriptor> {
		self.levels.iter().find(|level| level.scope == scope)
	}

	/// Resolves the highest granted level from `granted_scopes`.
	#[must_use]
	pub fn highest_granted(&self, granted_scopes: &[String]) -> Option<&LevelDescriptor> {
		granted_scopes
			.iter()
			.filter_map(|scope| self.by_scope(scope))
			.max_by_key(|level| level.order)
	}

	/// Returns `true` when `granted_scopes` satisfies `required_scope`,
	/// accounting for cumulative level inheritance (e.g. `write` implies
	/// `propose` and `read`).
	#[must_use]
	pub fn satisfies(&self, granted_scopes: &[String], required_scope: &str) -> bool {
		if granted_scopes.iter().any(|scope| scope == required_scope) {
			return true;
		}

		let Some(required) = self.by_scope(required_scope) else {
			return false;
		};
		self.highest_granted(granted_scopes)
			.is_some_and(|highest| highest.order >= required.order)
	}

	/// Expands a set of scopes to include all implied lower level scopes,
	/// deduplicated while preserving order.
	#[must_use]
	pub fn expand_scopes(&self, scopes: &[String]) -> Vec<String> {
		let mut expanded = Vec::new();

		for scope in scopes {
			if let Some(level) = self.by_scope(scope) {
				for implied in &level.cumulative_scopes {
					if !expanded.contains(implied) {
						expanded.push(implied.clone());
					}
				}
			} else if !expanded.contains(scope) {
				expanded.push(scope.clone());
			}
		}

		expanded
	}
}

/// Declares an ordered enum of cumulative MCP access levels that also
/// implements [`leptoskit_rpc::Scopes`] and [`AccessLevels`].
///
/// ```
/// use leptoskit_mcp::AccessLevels;
/// use leptoskit_rpc::Scopes;
///
/// leptoskit_mcp::levels! {
/// 	/// Progressive access levels for external AI apps.
/// 	#[default_cap = Propose]
/// 	pub enum AccessLevel {
/// 		/// Read your budgets and transactions.
/// 		#[title = "Read only"]
/// 		Read = "budget:read",
/// 		/// Suggest changes to apply inside the app.
/// 		#[title = "Suggest changes"]
/// 		Propose = "budget:propose",
/// 		/// Full control over transactions and envelopes.
/// 		#[title = "Full control"]
/// 		Write = "budget:write",
/// 	}
/// }
///
/// assert_eq!(AccessLevel::Write.cumulative_scopes(), vec!["budget:read", "budget:propose", "budget:write"]);
/// assert_eq!(AccessLevel::DEFAULT_CAP_INDEX, Some(1));
/// assert_eq!(AccessLevel::ALL.len(), 3);
/// ```
#[macro_export]
macro_rules! levels {
	(
		$(#[doc = $enum_doc_before:literal])*
		#[default_cap = $cap:ident]
		$(#[doc = $enum_doc_after:literal])*
		$vis:vis enum $name:ident {
			$(
				$(#[doc = $doc:literal])*
				#[title = $title:literal]
				$variant:ident = $scope:literal
			),+ $(,)?
		}
	) => {
		$crate::__levels_impl! {
			@docs [$(#[doc = $enum_doc_before])* $(#[doc = $enum_doc_after])*]
			@cap [::core::option::Option::Some($name::$cap as usize)]
			@vis $vis,
			@name $name
			@variants [$( ( [$(#[doc = $doc])*] [$($doc),*] $title $variant $scope ) ),+]
		}
	};
	(
		$(#[doc = $enum_doc:literal])*
		$vis:vis enum $name:ident {
			$(
				$(#[doc = $doc:literal])*
				#[title = $title:literal]
				$variant:ident = $scope:literal
			),+ $(,)?
		}
	) => {
		$crate::__levels_impl! {
			@docs [$(#[doc = $enum_doc])*]
			@cap [::core::option::Option::None]
			@vis $vis,
			@name $name
			@variants [$( ( [$(#[doc = $doc])*] [$($doc),*] $title $variant $scope ) ),+]
		}
	};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __levels_impl {
	(
		@docs [$(#[doc = $enum_doc:literal])*]
		@cap [$cap_expr:expr]
		@vis $vis:vis,
		@name $name:ident
		@variants [$( ( [$(#[doc = $doc:literal])*] [$($doc_lit:literal),*] $title:literal $variant:ident $scope:literal ) ),+]
	) => {
		$(#[doc = $enum_doc])*
		#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
		$vis enum $name {
			$(
				$(#[doc = $doc])*
				$variant,
			)+
		}

		impl $name {
			/// The OAuth/PAT scope string for this access level.
			pub const fn as_str(self) -> &'static str {
				match self {
					$(Self::$variant => $scope,)+
				}
			}

			/// Human-readable title for this access level.
			pub const fn title(self) -> &'static str {
				match self {
					$(Self::$variant => $title,)+
				}
			}
		}

		impl $crate::__private::leptoskit_rpc::Scopes for $name {
			const ALL: &'static [$crate::__private::leptoskit_rpc::ScopeInfo] = &[
				$($crate::__private::leptoskit_rpc::ScopeInfo {
					name: $scope,
					docs: ::core::concat!($($doc_lit, "\n",)*),
				},)+
			];
		}

		impl $crate::AccessLevels for $name {
			const DEFAULT_CAP_INDEX: ::core::option::Option<usize> = $cap_expr;

			const LEVELS: &'static [$crate::LevelInfo] = &[
				$($crate::LevelInfo {
					scope: $scope,
					title: $title,
					docs: ::core::concat!($($doc_lit, "\n",)*),
					order: Self::$variant as usize,
					is_default_cap: matches!($cap_expr, ::core::option::Option::Some(idx) if idx == Self::$variant as usize),
				},)+
			];

			fn as_str(self) -> &'static str {
				Self::as_str(self)
			}

			fn title(self) -> &'static str {
				Self::title(self)
			}

			fn from_scope(scope: &str) -> ::core::option::Option<Self> {
				match scope {
					$($scope => ::core::option::Option::Some(Self::$variant),)+
					_ => ::core::option::Option::None,
				}
			}

			fn order(self) -> usize {
				self as usize
			}
		}
	};
}

#[cfg(test)]
mod tests {
	use leptoskit_rpc::Scopes;

	use super::*;

	crate::levels! {
		/// Test access levels.
		#[default_cap = Propose]
		pub(crate) enum TestLevel {
			/// Read your data.
			#[title = "Read only"]
			Read = "app:read",
			/// Propose changes.
			#[title = "Suggest changes"]
			Propose = "app:propose",
			/// Full write access.
			#[title = "Full control"]
			Write = "app:write",
		}
	}

	#[test]
	fn levels_are_cumulative_and_implement_scopes() {
		assert_eq!(TestLevel::ALL.len(), 3);
		assert_eq!(TestLevel::DEFAULT_CAP_INDEX, Some(1));
		assert_eq!(TestLevel::Read.cumulative_scopes(), vec!["app:read"]);
		assert_eq!(
			TestLevel::Write.cumulative_scopes(),
			vec!["app:read", "app:propose", "app:write"]
		);
		assert!(TestLevel::LEVELS[1].is_default_cap);
		assert!(!TestLevel::LEVELS[2].is_default_cap);

		let set = LevelSet::from_enum::<TestLevel>();
		assert!(set.satisfies(&["app:write".to_owned()], "app:read"));
		assert!(set.satisfies(&["app:propose".to_owned()], "app:read"));
		assert!(!set.satisfies(&["app:read".to_owned()], "app:propose"));
		assert_eq!(
			set.expand_scopes(&["app:propose".to_owned()]),
			vec!["app:read".to_owned(), "app:propose".to_owned()]
		);
	}
}
