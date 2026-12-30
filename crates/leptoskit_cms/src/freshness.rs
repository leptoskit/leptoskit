//! Per-slot cache freshness policies, evaluation state machine, and HTTP edge
//! caching headers (`Cache-Control` and `Cache-Tag`).

use std::time::Duration;

use leptoskit_config::CmsCacheConfig;
use leptoskit_config::CmsFreshnessPolicy;
use serde::Deserialize;
use serde::Serialize;

/// Runtime freshness policy governing whether a CMS slot may render cached
/// content immediately while revalidating or must strictly require a live read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FreshnessPolicy {
	/// Render cached content immediately (`0 ms`), even when stale, and refresh
	/// silently in the background via singleflight revalidation.
	StaleWhileRevalidate {
		/// Seconds during which the cached entry is considered fresh (no
		/// background revalidation needed).
		max_age_seconds: u64,
		/// Additional seconds after `max_age_seconds` during which edge CDNs
		/// advertise `stale-while-revalidate`. Client SWR may still paint local
		/// snapshots instantly on offline/terrible connections while retrying.
		stale_while_revalidate_seconds: u64,
	},
	/// Render cached content immediately only while its age is within
	/// `max_age_seconds + max_stale_seconds`; once older, block or show a
	/// pending state until a fresh read completes.
	MaxStale {
		/// Seconds during which the cached entry is fresh.
		max_age_seconds: u64,
		/// Maximum additional seconds a stale copy may still be displayed.
		max_stale_seconds: u64,
	},
	/// Never display stale cached data (e.g. live prices, stock levels, rates).
	/// Bypasses client persistent storage and edge stale caches completely.
	LiveOnly,
	/// Content-addressed immutable snapshot cached indefinitely until its
	/// revision changes.
	Immutable,
}

impl Default for FreshnessPolicy {
	fn default() -> Self {
		Self::StaleWhileRevalidate {
			max_age_seconds: 3_600,
			stale_while_revalidate_seconds: 86_400,
		}
	}
}

impl FreshnessPolicy {
	/// Builds a runtime policy from `[cms.cache]` configuration for `slot_key`.
	#[must_use]
	pub fn from_config(cache: &CmsCacheConfig, slot_key: &str) -> Self {
		if cache.is_live_only_slot(slot_key) {
			return Self::LiveOnly;
		}
		match cache.default_freshness {
			CmsFreshnessPolicy::StaleWhileRevalidate => Self::StaleWhileRevalidate {
				max_age_seconds: u64::from(cache.s_maxage_seconds),
				stale_while_revalidate_seconds: u64::from(cache.stale_while_revalidate_seconds),
			},
			CmsFreshnessPolicy::MaxStale => Self::MaxStale {
				max_age_seconds: u64::from(cache.s_maxage_seconds),
				max_stale_seconds: u64::from(cache.stale_while_revalidate_seconds),
			},
			CmsFreshnessPolicy::LiveOnly => Self::LiveOnly,
			CmsFreshnessPolicy::Immutable => Self::Immutable,
		}
	}

	/// Combines a slot's declared policy with project-level `[cms.cache]`
	/// overrides (`live_only_slots` always wins so config can tighten freshness
	/// without recompiling).
	#[must_use]
	pub fn resolve(self, cache: &CmsCacheConfig, slot_key: &str) -> Self {
		if self.forbids_stale() || cache.is_live_only_slot(slot_key) {
			return Self::LiveOnly;
		}
		self
	}

	/// Returns `true` when this policy strictly forbids serving stale cache or
	/// persisting snapshots locally.
	#[must_use]
	pub const fn forbids_stale(self) -> bool {
		matches!(self, Self::LiveOnly)
	}

	/// Evaluates how an entry of `age` should be handled right now.
	#[must_use]
	pub fn evaluate(self, age: Duration) -> CacheDecision {
		match self {
			Self::LiveOnly => CacheDecision::MustFetchLive,
			Self::Immutable => CacheDecision::FreshHit,
			Self::StaleWhileRevalidate {
				max_age_seconds, ..
			} => {
				if age <= Duration::from_secs(max_age_seconds) {
					CacheDecision::FreshHit
				} else {
					CacheDecision::StaleHitRevalidate
				}
			}
			Self::MaxStale {
				max_age_seconds,
				max_stale_seconds,
			} => {
				let fresh_window = Duration::from_secs(max_age_seconds);
				let max_window =
					Duration::from_secs(max_age_seconds.saturating_add(max_stale_seconds));
				if age <= fresh_window {
					CacheDecision::FreshHit
				} else if age <= max_window {
					CacheDecision::StaleHitRevalidate
				} else {
					CacheDecision::ExpiredMustFetch
				}
			}
		}
	}

	/// Formats the HTTP `Cache-Control` header value for edge CDNs and browsers.
	#[must_use]
	pub fn http_cache_control(self) -> String {
		match self {
			Self::LiveOnly => "no-store, no-cache, must-revalidate, max-age=0".to_owned(),
			Self::Immutable => "public, max-age=31536000, immutable".to_owned(),
			Self::StaleWhileRevalidate {
				max_age_seconds,
				stale_while_revalidate_seconds,
			} => format!(
				"public, max-age=0, s-maxage={max_age_seconds}, \
				 stale-while-revalidate={stale_while_revalidate_seconds}"
			),
			Self::MaxStale {
				max_age_seconds,
				max_stale_seconds,
			} => format!(
				"public, max-age=0, s-maxage={max_age_seconds}, \
				 stale-while-revalidate={max_stale_seconds}, must-revalidate"
			),
		}
	}
}

/// Deterministic decision returned by [`FreshnessPolicy::evaluate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheDecision {
	/// Entry is fresh: render immediately with zero network work.
	FreshHit,
	/// Entry is stale but safe to paint immediately while revalidating in the
	/// background.
	StaleHitRevalidate,
	/// Entry exceeded `MaxStale` bound: cannot paint stale copy; must fetch.
	ExpiredMustFetch,
	/// Slot is `LiveOnly`: never paint cached data; must fetch live.
	MustFetchLive,
}

/// Generates deterministic edge invalidation tags (`Cache-Tag`) for a CMS slot.
#[must_use]
pub fn slot_cache_tags(space: &str, env: &str, locale: &str, slot_key: &str) -> Vec<String> {
	vec![
		format!("cms:space:{space}"),
		format!("cms:env:{env}"),
		format!("cms:locale:{locale}"),
		format!("cms:slot:{slot_key}"),
	]
}

/// Generates deterministic edge invalidation tags for a CMS document/collection entry.
#[must_use]
pub fn entry_cache_tags(
	space: &str,
	env: &str,
	collection: &str,
	slug: &str,
	locale: &str,
) -> Vec<String> {
	vec![
		format!("cms:space:{space}"),
		format!("cms:env:{env}"),
		format!("cms:col:{collection}"),
		format!("cms:entry:{collection}:{slug}"),
		format!("cms:locale:{locale}"),
	]
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn swr_serves_fresh_then_stale_with_background_revalidate() {
		let policy = FreshnessPolicy::StaleWhileRevalidate {
			max_age_seconds: 60,
			stale_while_revalidate_seconds: 3600,
		};
		assert_eq!(
			policy.evaluate(Duration::from_secs(10)),
			CacheDecision::FreshHit
		);
		assert_eq!(
			policy.evaluate(Duration::from_secs(600)),
			CacheDecision::StaleHitRevalidate
		);
		// Even after 10 days offline, SWR paints cached content immediately and
		// revalidates in the background rather than showing a blank screen.
		assert_eq!(
			policy.evaluate(Duration::from_hours(240)),
			CacheDecision::StaleHitRevalidate
		);
		assert!(policy.http_cache_control().contains("s-maxage=60"));
		assert!(
			policy
				.http_cache_control()
				.contains("stale-while-revalidate=3600")
		);
	}

	#[test]
	fn max_stale_expires_hard_after_bound() {
		let policy = FreshnessPolicy::MaxStale {
			max_age_seconds: 30,
			max_stale_seconds: 90,
		};
		assert_eq!(
			policy.evaluate(Duration::from_secs(30)),
			CacheDecision::FreshHit
		);
		assert_eq!(
			policy.evaluate(Duration::from_secs(100)),
			CacheDecision::StaleHitRevalidate
		);
		assert_eq!(
			policy.evaluate(Duration::from_secs(121)),
			CacheDecision::ExpiredMustFetch
		);
	}

	#[test]
	fn live_only_never_returns_cache_hit_even_at_zero_age() {
		let policy = FreshnessPolicy::LiveOnly;
		assert!(policy.forbids_stale());
		assert_eq!(
			policy.evaluate(Duration::ZERO),
			CacheDecision::MustFetchLive
		);
		assert!(policy.http_cache_control().contains("no-store"));
	}

	#[test]
	fn config_live_only_pattern_overrides_swr_slot_policy() {
		let cache = CmsCacheConfig {
			live_only_slots: vec!["pricing.*".to_owned()],
			..CmsCacheConfig::default()
		};
		let resolved = FreshnessPolicy::default().resolve(&cache, "pricing.pro-monthly");
		assert_eq!(resolved, FreshnessPolicy::LiveOnly);
		assert_eq!(
			FreshnessPolicy::default().resolve(&cache, "blog.hero"),
			FreshnessPolicy::default()
		);
	}
}
