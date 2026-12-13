//! Solana Subscriptions wire protocol, PDA engine, binary codecs, schedule
//! math, and legacy transaction serializer.
//!
//! Compiles with no `server` feature (including `wasm32-unknown-unknown`) so
//! the dashboard, the CLI, and the control plane share one exact definition of
//! the recurring-payments program
//! (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44`, matching
//! `solana-foundation/subscriptions` v0.5.0 / `pina-rs/solana_kit`).
//!
//! All binary layouts, instruction discriminators, account privilege matrices,
//! PDA seed recipes, and schedule boundaries are wire-exact against the
//! canonical Codama IDL.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use leptoskit_db::Pubkey;
use leptoskit_db::base58;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::Serializer;
use sha2::Digest as _;
use sha2::Sha256;

/// Canonical Solana Subscriptions recurring-payments program ID.
pub const SUBSCRIPTIONS_PROGRAM_ID: &str = "De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44";

/// Solana System Program ID.
pub const SYSTEM_PROGRAM_ID: &str = "11111111111111111111111111111111";

/// Classic SPL Token Program ID.
pub const SPL_TOKEN_PROGRAM_ID: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

/// SPL Token-2022 Program ID.
pub const TOKEN_2022_PROGRAM_ID: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";

/// SPL Associated Token Account Program ID.
pub const ASSOCIATED_TOKEN_PROGRAM_ID: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";

/// Circle USDC mint on Solana mainnet-beta.
pub const USDC_MAINNET_MINT: &str = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";

/// Circle USDC mint on Solana devnet.
pub const USDC_DEVNET_MINT: &str = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU";

/// Sentinel `expected_subscription_authority_init_id` that lets `Subscribe`
/// accept a `SubscriptionAuthority` initialized in the same slot (for example,
/// when `InitSubscriptionAuthority` and `Subscribe` are bundled into a single
/// transaction). Real `init_id` values are non-negative `Clock::slot` numbers.
pub const UNKNOWN_INIT_ID: i64 = i64::MIN;

/// Maximum seeds accepted by [`create_program_address`], including bump.
pub const MAX_PDA_SEEDS: usize = 16;

/// Maximum byte length of each PDA seed slice.
pub const MAX_PDA_SEED_LEN: usize = 32;

const PDA_MARKER: &[u8] = b"ProgramDerivedAddress";

/// Byte length of [`DelegationHeader`].
pub const DELEGATION_HEADER_LEN: usize = 107;

/// Byte length of [`PlanTerms`].
pub const PLAN_TERMS_LEN: usize = 24;

/// Byte length of [`SubscriptionAuthorityAccount`].
pub const SUBSCRIPTION_AUTHORITY_LEN: usize = 106;

/// Fixed slot count for plan `destinations` and `pullers` arrays.
pub const PLAN_ADDRESS_SLOTS: usize = 4;

/// Fixed UTF-8 byte width of `metadata_uri` on [`PlanData`].
pub const PLAN_METADATA_URI_LEN: usize = 128;

/// Byte length of [`PlanData`].
pub const PLAN_DATA_LEN: usize = 456;

/// Byte length of [`PlanAccount`].
pub const PLAN_ACCOUNT_LEN: usize = 491;

/// Byte length of [`SubscriptionDelegationAccount`] (V1 prefix).
pub const SUBSCRIPTION_DELEGATION_LEN: usize = 155;

/// Minimum byte length of an SPL Token / Token-2022 base token account.
pub const SPL_TOKEN_ACCOUNT_MIN_LEN: usize = 165;

/// Offset of the Token-2022 account-type byte when extended beyond 165 bytes.
pub const TOKEN_2022_ACCOUNT_TYPE_OFFSET: usize = 165;

/// Token-2022 account-type discriminator for a token account (versus `1` for a
/// mint).
pub const TOKEN_2022_TOKEN_ACCOUNT_TYPE: u8 = 2;

/// Number of seconds in one hour.
const SECONDS_PER_HOUR: u64 = 3600;

/// Instruction tag for `InitSubscriptionAuthority`.
pub const IX_INIT_SUBSCRIPTION_AUTHORITY: u8 = 0;

/// Instruction tag for `TransferSubscription`.
pub const IX_TRANSFER_SUBSCRIPTION: u8 = 10;

/// Instruction tag for `Subscribe`.
pub const IX_SUBSCRIBE: u8 = 11;

/// Instruction tag for `CancelSubscription`.
pub const IX_CANCEL_SUBSCRIPTION: u8 = 12;

/// Instruction tag for `ResumeSubscription`.
pub const IX_RESUME_SUBSCRIPTION: u8 = 13;

/// Instruction tag for `CancelSubscriptionNow`.
pub const IX_CANCEL_SUBSCRIPTION_NOW: u8 = 17;

/// Instruction byte for `spl-associated-token-account` `CreateIdempotent`.
const IX_ATA_CREATE_IDEMPOTENT: u8 = 1;

/// Maximum account keys representable in a legacy Solana message (8-bit index).
const MAX_LEGACY_ACCOUNT_KEYS: usize = 256;

/// Why a Solana address, PDA, binary codec, schedule check, or transaction
/// serialization failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SolanaError {
	/// The text was not a valid 32-byte base58 Solana address.
	#[error("invalid Solana address (expected 32 bytes in base58)")]
	InvalidAddress,
	/// The text was not a valid 32-byte base58 Solana blockhash.
	#[error("invalid Solana blockhash (expected 32 bytes in base58)")]
	InvalidBlockhash,
	/// Instruction or account data was not valid base64.
	#[error("invalid base64 payload")]
	InvalidBase64,
	/// Too many PDA seed slices were supplied.
	#[error("too many PDA seeds (maximum {MAX_PDA_SEEDS} including bump)")]
	TooManySeeds,
	/// A PDA seed exceeded [`MAX_PDA_SEED_LEN`] bytes.
	#[error("PDA seed exceeds {MAX_PDA_SEED_LEN} bytes")]
	SeedTooLong,
	/// The derived hash landed on the Ed25519 curve and cannot be a PDA.
	#[error("derived address is on the Ed25519 curve")]
	OnCurve,
	/// No bump in `0..=255` produced an off-curve PDA.
	#[error("no off-curve PDA bump candidate found")]
	NoViableBump,
	/// The binary buffer ended before the full layout could be read.
	#[error("binary payload is truncated")]
	Truncated,
	/// The binary buffer contained unexpected trailing bytes.
	#[error("binary payload has unexpected length: expected {expected} bytes, got {actual}")]
	UnexpectedLength { expected: usize, actual: usize },
	/// The account discriminator byte did not match the expected account kind.
	#[error("invalid account discriminator: {0}")]
	InvalidDiscriminator(u8),
	/// The plan status byte was neither `0` (Sunset) nor `1` (Active).
	#[error("invalid plan status byte: {0}")]
	InvalidPlanStatus(u8),
	/// A fixed UTF-8 field did not contain valid UTF-8.
	#[error("fixed text field is not valid UTF-8")]
	InvalidUtf8,
	/// A `metadata_uri` string exceeded [`PLAN_METADATA_URI_LEN`] bytes.
	#[error("metadata URI is {len} bytes, exceeding the {max}-byte limit")]
	MetadataUriTooLong { len: usize, max: usize },
	/// An SPL token account state byte was outside `0..=2`.
	#[error("invalid SPL token account state byte: {0}")]
	InvalidTokenAccountState(u8),
	/// A `COption` tag in an SPL token account was neither `0` nor `1`.
	#[error("invalid SPL COption tag: {0}")]
	InvalidOptionTag(u32),
	/// A Token-2022 extended account had an unexpected account-type marker.
	#[error("invalid Token-2022 token account type byte: {0}")]
	InvalidToken2022AccountType(u8),
	/// Transfer amount was zero.
	#[error("transfer amount must be greater than zero")]
	InvalidAmount,
	/// The delegation or subscription has passed its hard expiry timestamp.
	#[error("delegation has expired")]
	DelegationExpired,
	/// The current timestamp precedes the delegation's period start.
	#[error("delegation period has not started yet")]
	DelegationNotStarted,
	/// The period length was zero or did not fit in `i64`.
	#[error("invalid billing period length")]
	InvalidPeriodLength,
	/// The requested transfer exceeded a fixed delegation's remaining balance.
	#[error("transfer amount exceeds delegation limit")]
	AmountExceedsLimit,
	/// The requested transfer exceeded the current period's remaining
	/// allowance.
	#[error("transfer amount exceeds current period limit")]
	AmountExceedsPeriodLimit,
	/// The subscription's snapshotted terms disagreed with the expected plan
	/// terms.
	#[error("subscription plan terms do not match expected terms")]
	PlanTermsMismatch,
	/// A finite plan `end_ts` was less than one full billing period after
	/// `now`.
	#[error("plan end timestamp must be zero or at least one full period in the future")]
	InvalidEndTs,
	/// Checked arithmetic overflowed.
	#[error("arithmetic overflow")]
	ArithmeticOverflow,
	/// Checked arithmetic underflowed.
	#[error("arithmetic underflow")]
	ArithmeticUnderflow,
	/// A legacy transaction message exceeded 256 unique account keys or 255
	/// signers.
	#[error("legacy transaction exceeds maximum account keys or signers")]
	TooManyAccounts,
	/// A legacy transaction contained too many instructions or oversized data.
	#[error("legacy transaction exceeds maximum instruction or data size")]
	InstructionLimitExceeded,
	/// The signature slice did not match the message's required signer count.
	#[error("expected {expected} signatures for legacy message, got {actual}")]
	InvalidSignatureCount { expected: usize, actual: usize },
	/// The serialized legacy message header was missing or malformed.
	#[error("malformed legacy message header")]
	InvalidMessageHeader,
}

/// A 32-byte Solana address (Ed25519 public key or off-curve PDA),
/// serialized and formatted strictly in base58.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SolanaAddress([u8; 32]);

impl SolanaAddress {
	/// Constructs an address from its raw 32 bytes.
	pub const fn from_bytes(bytes: [u8; 32]) -> Self {
		Self(bytes)
	}

	/// Borrows the raw 32 bytes.
	pub const fn as_bytes(&self) -> &[u8; 32] {
		&self.0
	}

	/// Returns the raw 32 bytes by value.
	pub const fn to_bytes(self) -> [u8; 32] {
		self.0
	}

	/// Parses a strict base58 Solana address (no surrounding whitespace,
	/// exactly 32 decoded bytes).
	pub fn parse(text: &str) -> Result<Self, SolanaError> {
		base58::decode_exact::<32>(text)
			.map(Self)
			.ok_or(SolanaError::InvalidAddress)
	}

	/// Whether these 32 bytes decompress to a point on the Ed25519 curve,
	/// matching Solana's PDA runtime check (`CompressedEdwardsY::decompress`).
	pub fn is_on_curve(&self) -> bool {
		is_on_curve(&self.0)
	}

	/// Converts this address into a [`leptoskit_db::Pubkey`].
	pub fn to_pubkey(self) -> Pubkey {
		Pubkey::from_bytes(self.0)
	}
}

impl AsRef<[u8]> for SolanaAddress {
	fn as_ref(&self) -> &[u8] {
		&self.0
	}
}

impl From<[u8; 32]> for SolanaAddress {
	fn from(bytes: [u8; 32]) -> Self {
		Self(bytes)
	}
}

impl From<SolanaAddress> for [u8; 32] {
	fn from(address: SolanaAddress) -> Self {
		address.0
	}
}

impl From<Pubkey> for SolanaAddress {
	fn from(pubkey: Pubkey) -> Self {
		Self(pubkey.to_bytes())
	}
}

impl From<&Pubkey> for SolanaAddress {
	fn from(pubkey: &Pubkey) -> Self {
		Self(pubkey.to_bytes())
	}
}

impl From<SolanaAddress> for Pubkey {
	fn from(address: SolanaAddress) -> Self {
		Pubkey::from_bytes(address.0)
	}
}

impl fmt::Display for SolanaAddress {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(&base58::encode(&self.0))
	}
}

impl fmt::Debug for SolanaAddress {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "SolanaAddress({self})")
	}
}

impl FromStr for SolanaAddress {
	type Err = SolanaError;

	fn from_str(text: &str) -> Result<Self, Self::Err> {
		Self::parse(text)
	}
}

impl Serialize for SolanaAddress {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.serialize_str(&self.to_string())
	}
}

impl<'de> Deserialize<'de> for SolanaAddress {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		let text = String::deserialize(deserializer)?;
		Self::parse(&text).map_err(serde::de::Error::custom)
	}
}

impl JsonSchema for SolanaAddress {
	fn schema_name() -> Cow<'static, str> {
		"SolanaAddress".into()
	}

	fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
		schemars::json_schema!({
			"type": "string",
			"description": "A 32-byte Solana address encoded in base58.",
			"pattern": "^[1-9A-HJ-NP-Za-km-z]{32,44}$"
		})
	}
}

/// The canonical Subscriptions program address
/// (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44`).
pub const fn subscriptions_program_id() -> SolanaAddress {
	SolanaAddress::from_bytes([
		187, 199, 119, 175, 186, 104, 240, 18, 62, 192, 196, 209, 183, 238, 137, 110, 147, 1, 201,
		41, 197, 90, 6, 186, 149, 24, 33, 88, 37, 140, 21, 169,
	])
}

/// The Solana System Program address (`11111111111111111111111111111111`).
pub const fn system_program_id() -> SolanaAddress {
	SolanaAddress::from_bytes([0; 32])
}

/// The classic SPL Token program address
/// (`TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA`).
pub fn spl_token_program_id() -> SolanaAddress {
	SolanaAddress::parse(SPL_TOKEN_PROGRAM_ID).expect("valid constant SPL Token program ID")
}

/// The SPL Token-2022 program address
/// (`TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb`).
pub fn token_2022_program_id() -> SolanaAddress {
	SolanaAddress::parse(TOKEN_2022_PROGRAM_ID).expect("valid constant Token-2022 program ID")
}

/// The SPL Associated Token Account program address
/// (`ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL`).
pub fn associated_token_program_id() -> SolanaAddress {
	SolanaAddress::parse(ASSOCIATED_TOKEN_PROGRAM_ID)
		.expect("valid constant Associated Token program ID")
}

/// Mainnet Circle USDC mint address
/// (`EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v`).
pub fn usdc_mainnet_mint() -> SolanaAddress {
	SolanaAddress::parse(USDC_MAINNET_MINT).expect("valid constant mainnet USDC mint")
}

/// Devnet Circle USDC mint address
/// (`4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU`).
pub fn usdc_devnet_mint() -> SolanaAddress {
	SolanaAddress::parse(USDC_DEVNET_MINT).expect("valid constant devnet USDC mint")
}

/// Pure-Rust Ed25519 field arithmetic modulo $p = 2^{255} - 19$ used for
/// exact Solana PDA off-curve checking with zero extra dependencies.
mod ed25519_curve {
	const MASK51: u64 = (1u64 << 51) - 1;

	/// Five 51-bit limbs representing an element of $\mathbb{F}_{2^{255} -
	/// 19}$.
	#[derive(Clone, Copy, Debug)]
	pub(super) struct Fe([u64; 5]);

	impl Fe {
		/// Twisted Edwards curve parameter $d = -121665 / 121666 \bmod p$.
		pub(super) const EDWARDS_D: Self = Self([
			929_955_233_495_203,
			466_365_720_129_213,
			1_662_059_464_998_953,
			2_033_849_074_728_123,
			1_442_794_654_840_575,
		]);
		pub(super) const ONE: Self = Self([1, 0, 0, 0, 0]);
		pub(super) const ZERO: Self = Self([0, 0, 0, 0, 0]);

		/// Loads the low 255 bits of a compressed Edwards-Y encoding, matching
		/// `curve25519_dalek`'s `FieldElement51::from_bytes` (bit 255 is the
		/// sign bit and is masked off; values in $[p, 2^{255})$ reduce mod
		/// $p$).
		pub(super) const fn from_bytes(bytes: &[u8; 32]) -> Self {
			const fn load8(input: &[u8; 32], offset: usize) -> u64 {
				(input[offset] as u64)
					| ((input[offset + 1] as u64) << 8)
					| ((input[offset + 2] as u64) << 16)
					| ((input[offset + 3] as u64) << 24)
					| ((input[offset + 4] as u64) << 32)
					| ((input[offset + 5] as u64) << 40)
					| ((input[offset + 6] as u64) << 48)
					| ((input[offset + 7] as u64) << 56)
			}

			Self([
				load8(bytes, 0) & MASK51,
				(load8(bytes, 6) >> 3) & MASK51,
				(load8(bytes, 12) >> 6) & MASK51,
				(load8(bytes, 19) >> 1) & MASK51,
				(load8(bytes, 24) >> 12) & MASK51,
			])
		}

		#[cfg(test)]
		pub(super) const fn from_u64(value: u64) -> Self {
			Self([value & MASK51, value >> 51, 0, 0, 0])
		}

		/// Propagates carries so every limb satisfies `< 2^51`.
		fn reduce_limbs(mut l: [u64; 5]) -> Self {
			for _ in 0..2 {
				let c0 = l[0] >> 51;
				l[0] &= MASK51;
				l[1] += c0;
				let c1 = l[1] >> 51;
				l[1] &= MASK51;
				l[2] += c1;
				let c2 = l[2] >> 51;

				l[2] &= MASK51;
				l[3] += c2;
				let c3 = l[3] >> 51;
				l[3] &= MASK51;
				l[4] += c3;
				let c4 = l[4] >> 51;
				l[4] &= MASK51;
				l[0] += c4 * 19;
			}

			Self(l)
		}

		pub(super) fn add(self, rhs: Self) -> Self {
			Self::reduce_limbs([
				self.0[0] + rhs.0[0],
				self.0[1] + rhs.0[1],
				self.0[2] + rhs.0[2],
				self.0[3] + rhs.0[3],
				self.0[4] + rhs.0[4],
			])
		}

		pub(super) fn sub(self, rhs: Self) -> Self {
			// Add 2p before subtracting so every limb stays strictly positive.
			const TWO_P: [u64; 5] = [
				2 * ((1u64 << 51) - 19),
				2 * MASK51,
				2 * MASK51,
				2 * MASK51,
				2 * MASK51,
			];
			Self::reduce_limbs([
				(self.0[0] + TWO_P[0]) - rhs.0[0],
				(self.0[1] + TWO_P[1]) - rhs.0[1],
				(self.0[2] + TWO_P[2]) - rhs.0[2],
				(self.0[3] + TWO_P[3]) - rhs.0[3],
				(self.0[4] + TWO_P[4]) - rhs.0[4],
			])
		}

		pub(super) fn mul(self, rhs: Self) -> Self {
			let a = self.0;
			let b = rhs.0;

			let a0 = u128::from(a[0]);
			let a1 = u128::from(a[1]);
			let a2 = u128::from(a[2]);
			let a3 = u128::from(a[3]);
			let a4 = u128::from(a[4]);

			let b0 = u128::from(b[0]);
			let b1 = u128::from(b[1]);
			let b2 = u128::from(b[2]);
			let b3 = u128::from(b[3]);
			let b4 = u128::from(b[4]);

			let b1_19 = b1 * 19;
			let b2_19 = b2 * 19;
			let b3_19 = b3 * 19;
			let b4_19 = b4 * 19;

			let c0 = a0 * b0 + a1 * b4_19 + a2 * b3_19 + a3 * b2_19 + a4 * b1_19;
			let mut c1 = a0 * b1 + a1 * b0 + a2 * b4_19 + a3 * b3_19 + a4 * b2_19;
			let mut c2 = a0 * b2 + a1 * b1 + a2 * b0 + a3 * b4_19 + a4 * b3_19;
			let mut c3 = a0 * b3 + a1 * b2 + a2 * b1 + a3 * b0 + a4 * b4_19;
			let mut c4 = a0 * b4 + a1 * b3 + a2 * b2 + a3 * b1 + a4 * b0;

			let l0 = (c0 as u64) & MASK51;
			c1 += c0 >> 51;
			let l1 = (c1 as u64) & MASK51;
			c2 += c1 >> 51;
			let l2 = (c2 as u64) & MASK51;
			c3 += c2 >> 51;
			let l3 = (c3 as u64) & MASK51;
			c4 += c3 >> 51;

			let l4 = (c4 as u64) & MASK51;

			let wrap = u128::from(l0) + (c4 >> 51) * 19;
			let l0 = (wrap as u64) & MASK51;
			let l1 = l1 + (wrap >> 51) as u64;

			Self::reduce_limbs([l0, l1, l2, l3, l4])
		}

		fn square(self) -> Self {
			self.mul(self)
		}

		fn square_n(mut self, count: usize) -> Self {
			for _ in 0..count {
				self = self.square();
			}

			self
		}

		/// Returns the canonical representative in `[0, p - 1]`.
		pub(super) fn canonical(self) -> [u64; 5] {
			let l = Self::reduce_limbs(self.0).0;
			// Add 19; if this overflows 2^255, the input was >= p = 2^255 - 19
			// and the reduced limbs are exact `l - p`.
			let mut t = l;
			t[0] += 19;
			let c0 = t[0] >> 51;
			t[0] &= MASK51;
			t[1] += c0;
			let c1 = t[1] >> 51;
			t[1] &= MASK51;

			t[2] += c1;
			let c2 = t[2] >> 51;
			t[2] &= MASK51;
			t[3] += c2;
			let c3 = t[3] >> 51;
			t[3] &= MASK51;
			t[4] += c3;
			let carry = t[4] >> 51;
			t[4] &= MASK51;

			if carry != 0 { t } else { l }
		}

		pub(super) fn eq_mod_p(self, rhs: Self) -> bool {
			self.canonical() == rhs.canonical()
		}

		/// Computes `self^((p - 1) / 2) = self^(2^254 - 10)` mod $p$.
		///
		/// By Euler's criterion, for nonzero $a \in \mathbb{F}_p$,
		/// $a^{(p-1)/2} \equiv 1 \pmod p$ iff $a$ is a quadratic residue.
		fn pow_p_minus_1_div_2(self) -> Self {
			// Compute self^(2^250 - 1) using the standard Curve25519 addition
			// chain.
			let x2 = self.square();
			let x3 = x2.mul(self);
			let x6 = x2.square().mul(x2); // x^4 * x^2 = x^6

			let t5 = x3.square_n(2).mul(x3).square().mul(self); // 2^5 - 1 = 31
			let t10 = t5.square_n(5).mul(t5); // 2^10 - 1
			let t20 = t10.square_n(10).mul(t10); // 2^20 - 1
			let t40 = t20.square_n(20).mul(t20); // 2^40 - 1
			let t50 = t40.square_n(10).mul(t10); // 2^50 - 1
			let t100 = t50.square_n(50).mul(t50); // 2^100 - 1
			let t200 = t100.square_n(100).mul(t100); // 2^200 - 1
			let bits_250 = t200.square_n(50).mul(t50); // 2^250 - 1

			// (2^250 - 1) * 16 + 6 = 2^254 - 10 = (p - 1) / 2.
			bits_250.square_n(4).mul(x6)
		}
	}

	/// Exact equivalent of
	/// `curve25519_dalek::edwards::CompressedEdwardsY::decompress().is_some()`.
	pub(super) fn is_on_curve(bytes: &[u8; 32]) -> bool {
		let y = Fe::from_bytes(bytes);
		let y2 = y.square();
		let u = y2.sub(Fe::ONE); // y^2 - 1

		if u.eq_mod_p(Fe::ZERO) {
			// y == ±1 => x == 0; decompress accepts regardless of sign bit.
			return true;
		}

		// v = d*y^2 + 1 is never 0 mod p because -1/d is non-square in F_p.
		// Thus u/v is square iff u*v is a quadratic residue mod p.
		let v = y2.mul(Fe::EDWARDS_D).add(Fe::ONE);
		let uv = u.mul(v);
		uv.pow_p_minus_1_div_2().eq_mod_p(Fe::ONE)
	}
}

/// Whether `bytes` decompresses to a point on the Ed25519 curve under Solana's
/// PDA runtime rules (`CompressedEdwardsY(bytes).decompress().is_some()`).
///
/// This is the Solana PDA curve predicate, not a strict Ed25519 signing-key
/// canonicality check: bit 255 is masked off, $y \ge p$ reduces mod $p$, and
/// $y = \pm 1$ (where $x = 0$) is considered on-curve regardless of sign bit.
pub fn is_on_curve(bytes: &[u8; 32]) -> bool {
	ed25519_curve::is_on_curve(bytes)
}

/// A validated off-curve Solana Program Derived Address and its canonical bump.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Pda {
	/// The derived off-curve address.
	pub address: SolanaAddress,
	/// The canonical bump seed (highest value in `0..=255` yielding an
	/// off-curve hash).
	pub bump: u8,
}

fn validate_seeds(seeds: &[&[u8]], max_seeds: usize) -> Result<(), SolanaError> {
	if seeds.len() > max_seeds {
		return Err(SolanaError::TooManySeeds);
	}

	if seeds.iter().any(|seed| seed.len() > MAX_PDA_SEED_LEN) {
		return Err(SolanaError::SeedTooLong);
	}

	Ok(())
}

/// Derives an off-curve PDA from explicit `seeds` (including any bump) under
/// `program_id`.
///
/// Matches Solana's `SHA-256(seeds || program_id || "ProgramDerivedAddress")`
/// plus off-curve validation.
pub fn create_program_address(
	seeds: &[&[u8]],
	program_id: &SolanaAddress,
) -> Result<SolanaAddress, SolanaError> {
	validate_seeds(seeds, MAX_PDA_SEEDS)?;
	let mut hasher = Sha256::new();

	for seed in seeds {
		hasher.update(seed);
	}

	hasher.update(program_id.as_bytes());
	hasher.update(PDA_MARKER);
	let digest: [u8; 32] = hasher.finalize().into();

	if is_on_curve(&digest) {
		return Err(SolanaError::OnCurve);
	}

	Ok(SolanaAddress::from_bytes(digest))
}

/// Finds the canonical bump (`255` down to `0`) producing an off-curve PDA,
/// returning a detailed [`SolanaError`] if seed limits are violated.
pub fn try_find_program_address(
	seeds: &[&[u8]],
	program_id: &SolanaAddress,
) -> Result<Pda, SolanaError> {
	validate_seeds(seeds, MAX_PDA_SEEDS - 1)?;

	for bump in (0..=u8::MAX).rev() {
		let bump_seed = [bump];
		let mut with_bump = Vec::with_capacity(seeds.len() + 1);
		with_bump.extend_from_slice(seeds);
		with_bump.push(&bump_seed);

		match create_program_address(&with_bump, program_id) {
			Ok(address) => return Ok(Pda { address, bump }),
			Err(SolanaError::OnCurve) => {}
			Err(error) => return Err(error),
		}
	}

	Err(SolanaError::NoViableBump)
}

/// Finds the canonical bump (`255` down to `0`) producing an off-curve PDA
/// for `seeds` under `program_id`, matching Solana's `find_program_address`.
pub fn find_program_address(seeds: &[&[u8]], program_id: &SolanaAddress) -> Option<Pda> {
	try_find_program_address(seeds, program_id).ok()
}

/// Derives the `Plan` PDA: `[b"plan", merchant, plan_id.to_le_bytes()]`.
pub fn find_plan(
	program_id: &SolanaAddress,
	merchant: &SolanaAddress,
	plan_id: u64,
) -> Option<Pda> {
	let id_bytes = plan_id.to_le_bytes();
	find_program_address(&[b"plan", merchant.as_bytes(), &id_bytes], program_id)
}

/// Derives the `SubscriptionAuthority` PDA:
/// `[b"SubscriptionAuthority", user, token_mint]`.
pub fn find_subscription_authority(
	program_id: &SolanaAddress,
	user: &SolanaAddress,
	token_mint: &SolanaAddress,
) -> Option<Pda> {
	find_program_address(
		&[
			b"SubscriptionAuthority",
			user.as_bytes(),
			token_mint.as_bytes(),
		],
		program_id,
	)
}

/// Derives the `SubscriptionDelegation` PDA:
/// `[b"subscription", plan_pda, subscriber]`.
///
/// Note the exact on-chain seed order from the Subscriptions program and
/// Codama IDL: `plan_pda` comes BEFORE `subscriber`.
pub fn find_subscription_delegation(
	program_id: &SolanaAddress,
	plan_pda: &SolanaAddress,
	subscriber: &SolanaAddress,
) -> Option<Pda> {
	find_program_address(
		&[b"subscription", plan_pda.as_bytes(), subscriber.as_bytes()],
		program_id,
	)
}

/// Derives the `EventAuthority` PDA: `[b"event_authority"]`.
pub fn find_event_authority(program_id: &SolanaAddress) -> Option<Pda> {
	find_program_address(&[b"event_authority"], program_id)
}

/// Derives the SPL Associated Token Account PDA:
/// `[owner, token_program, mint]` under [`ASSOCIATED_TOKEN_PROGRAM_ID`].
pub fn find_associated_token_address(
	owner: &SolanaAddress,
	mint: &SolanaAddress,
	token_program: &SolanaAddress,
) -> Option<Pda> {
	find_program_address(
		&[owner.as_bytes(), token_program.as_bytes(), mint.as_bytes()],
		&associated_token_program_id(),
	)
}

// ---------------------------------------------------------------------------
// Binary reading / writing helpers
// ---------------------------------------------------------------------------

struct BinaryReader<'a> {
	bytes: &'a [u8],
	offset: usize,
}

impl<'a> BinaryReader<'a> {
	const fn new(bytes: &'a [u8]) -> Self {
		Self { bytes, offset: 0 }
	}

	const fn remaining(&self) -> &'a [u8] {
		self.bytes.split_at(self.offset).1
	}

	fn read_exact<const N: usize>(&mut self) -> Result<[u8; N], SolanaError> {
		let end = self
			.offset
			.checked_add(N)
			.ok_or(SolanaError::ArithmeticOverflow)?;
		let slice = self
			.bytes
			.get(self.offset..end)
			.ok_or(SolanaError::Truncated)?;
		self.offset = end;
		let mut out = [0u8; N];
		out.copy_from_slice(slice);
		Ok(out)
	}

	fn read_u8(&mut self) -> Result<u8, SolanaError> {
		Ok(self.read_exact::<1>()?[0])
	}

	fn read_u32_le(&mut self) -> Result<u32, SolanaError> {
		Ok(u32::from_le_bytes(self.read_exact::<4>()?))
	}

	fn read_u64_le(&mut self) -> Result<u64, SolanaError> {
		Ok(u64::from_le_bytes(self.read_exact::<8>()?))
	}

	fn read_i64_le(&mut self) -> Result<i64, SolanaError> {
		Ok(i64::from_le_bytes(self.read_exact::<8>()?))
	}

	fn read_address(&mut self) -> Result<SolanaAddress, SolanaError> {
		Ok(SolanaAddress::from_bytes(self.read_exact::<32>()?))
	}
}

// ---------------------------------------------------------------------------
// On-chain account layouts & codecs
// ---------------------------------------------------------------------------

/// First-byte discriminator identifying every Subscriptions program account.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum AccountDiscriminator {
	SubscriptionAuthority = 0,
	Plan = 1,
	FixedDelegation = 2,
	RecurringDelegation = 3,
	SubscriptionDelegation = 4,
}

impl AccountDiscriminator {
	/// The raw discriminator byte on chain.
	pub const fn as_u8(self) -> u8 {
		self as u8
	}
}

impl TryFrom<u8> for AccountDiscriminator {
	type Error = SolanaError;

	fn try_from(value: u8) -> Result<Self, Self::Error> {
		match value {
			0 => Ok(Self::SubscriptionAuthority),
			1 => Ok(Self::Plan),
			2 => Ok(Self::FixedDelegation),
			3 => Ok(Self::RecurringDelegation),
			4 => Ok(Self::SubscriptionDelegation),
			other => Err(SolanaError::InvalidDiscriminator(other)),
		}
	}
}

/// Identifies the Subscriptions account kind from its first byte.
pub fn identify_account(bytes: &[u8]) -> Result<AccountDiscriminator, SolanaError> {
	let first = *bytes.first().ok_or(SolanaError::Truncated)?;
	AccountDiscriminator::try_from(first)
}

/// Lifecycle state of an on-chain `Plan` account.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum PlanStatus {
	/// No new subscribers may join; existing subscribers continue until
	/// `end_ts`.
	Sunset = 0,
	/// Open to new subscribers and renewals.
	Active = 1,
}

impl PlanStatus {
	/// The raw status byte on chain.
	pub const fn as_u8(self) -> u8 {
		self as u8
	}
}

impl TryFrom<u8> for PlanStatus {
	type Error = SolanaError;

	fn try_from(value: u8) -> Result<Self, Self::Error> {
		match value {
			0 => Ok(Self::Sunset),
			1 => Ok(Self::Active),
			other => Err(SolanaError::InvalidPlanStatus(other)),
		}
	}
}

/// Common 107-byte header shared by fixed, recurring, and subscription
/// delegation accounts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct DelegationHeader {
	pub discriminator: u8,
	pub version: u8,
	pub bump: u8,
	pub delegator: SolanaAddress,
	pub delegatee: SolanaAddress,
	pub payer: SolanaAddress,
	pub init_id: i64,
}

impl DelegationHeader {
	fn decode_from(reader: &mut BinaryReader<'_>) -> Result<Self, SolanaError> {
		Ok(Self {
			discriminator: reader.read_u8()?,
			version: reader.read_u8()?,
			bump: reader.read_u8()?,
			delegator: reader.read_address()?,
			delegatee: reader.read_address()?,
			payer: reader.read_address()?,
			init_id: reader.read_i64_le()?,
		})
	}

	/// Decodes an exact 107-byte [`DelegationHeader`].
	pub fn decode(bytes: &[u8]) -> Result<Self, SolanaError> {
		if bytes.len() != DELEGATION_HEADER_LEN {
			return Err(if bytes.len() < DELEGATION_HEADER_LEN {
				SolanaError::Truncated
			} else {
				SolanaError::UnexpectedLength {
					expected: DELEGATION_HEADER_LEN,
					actual: bytes.len(),
				}
			});
		}

		let mut reader = BinaryReader::new(bytes);
		Self::decode_from(&mut reader)
	}

	/// Encodes this header to its exact 107-byte wire layout.
	pub fn encode(&self) -> [u8; DELEGATION_HEADER_LEN] {
		let mut out = [0u8; DELEGATION_HEADER_LEN];
		out[0] = self.discriminator;
		out[1] = self.version;
		out[2] = self.bump;
		out[3..35].copy_from_slice(self.delegator.as_bytes());
		out[35..67].copy_from_slice(self.delegatee.as_bytes());
		out[67..99].copy_from_slice(self.payer.as_bytes());
		out[99..107].copy_from_slice(&self.init_id.to_le_bytes());

		out
	}
}

/// Immutable 24-byte billing terms stored on both `Plan` and
/// `SubscriptionDelegation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct PlanTerms {
	/// Token base units charged per period (for USDC, 6 decimals: `1_000_000` =
	/// 1 USDC).
	pub amount: u64,
	/// Length of one billing period in hours.
	pub period_hours: u64,
	/// Unix timestamp when the plan was created.
	pub created_at: i64,
}

impl PlanTerms {
	fn decode_from(reader: &mut BinaryReader<'_>) -> Result<Self, SolanaError> {
		Ok(Self {
			amount: reader.read_u64_le()?,
			period_hours: reader.read_u64_le()?,
			created_at: reader.read_i64_le()?,
		})
	}

	/// Decodes an exact 24-byte [`PlanTerms`].
	pub fn decode(bytes: &[u8]) -> Result<Self, SolanaError> {
		if bytes.len() != PLAN_TERMS_LEN {
			return Err(if bytes.len() < PLAN_TERMS_LEN {
				SolanaError::Truncated
			} else {
				SolanaError::UnexpectedLength {
					expected: PLAN_TERMS_LEN,
					actual: bytes.len(),
				}
			});
		}

		let mut reader = BinaryReader::new(bytes);
		Self::decode_from(&mut reader)
	}

	/// Encodes these terms to their exact 24-byte wire layout.
	pub fn encode(&self) -> [u8; PLAN_TERMS_LEN] {
		let mut out = [0u8; PLAN_TERMS_LEN];
		out[0..8].copy_from_slice(&self.amount.to_le_bytes());
		out[8..16].copy_from_slice(&self.period_hours.to_le_bytes());
		out[16..24].copy_from_slice(&self.created_at.to_le_bytes());
		out
	}
}

/// On-chain `SubscriptionAuthority` account (106 bytes, discriminator `0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct SubscriptionAuthorityAccount {
	pub discriminator: u8,
	pub user: SolanaAddress,
	pub token_mint: SolanaAddress,
	pub payer: SolanaAddress,
	pub bump: u8,
	pub init_id: i64,
}

impl SubscriptionAuthorityAccount {
	/// Strictly decodes a 106-byte `SubscriptionAuthority` account and checks
	/// that its discriminator byte is `0`.
	pub fn decode(bytes: &[u8]) -> Result<Self, SolanaError> {
		if bytes.len() < SUBSCRIPTION_AUTHORITY_LEN {
			return Err(SolanaError::Truncated);
		}

		if bytes.len() > SUBSCRIPTION_AUTHORITY_LEN {
			return Err(SolanaError::UnexpectedLength {
				expected: SUBSCRIPTION_AUTHORITY_LEN,
				actual: bytes.len(),
			});
		}

		let mut reader = BinaryReader::new(bytes);
		let discriminator = reader.read_u8()?;

		if discriminator != AccountDiscriminator::SubscriptionAuthority.as_u8() {
			return Err(SolanaError::InvalidDiscriminator(discriminator));
		}

		Ok(Self {
			discriminator,
			user: reader.read_address()?,
			token_mint: reader.read_address()?,
			payer: reader.read_address()?,
			bump: reader.read_u8()?,
			init_id: reader.read_i64_le()?,
		})
	}

	/// Encodes this account to its exact 106-byte wire representation.
	pub fn encode(&self) -> [u8; SUBSCRIPTION_AUTHORITY_LEN] {
		let mut out = [0u8; SUBSCRIPTION_AUTHORITY_LEN];
		out[0] = self.discriminator;
		out[1..33].copy_from_slice(self.user.as_bytes());
		out[33..65].copy_from_slice(self.token_mint.as_bytes());
		out[65..97].copy_from_slice(self.payer.as_bytes());
		out[97] = self.bump;
		out[98..106].copy_from_slice(&self.init_id.to_le_bytes());
		out
	}
}

/// On-chain `PlanData` payload (456 bytes).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct PlanData {
	pub plan_id: u64,
	pub mint: SolanaAddress,
	pub terms: PlanTerms,
	pub end_ts: i64,
	pub destinations: [SolanaAddress; PLAN_ADDRESS_SLOTS],
	pub pullers: [SolanaAddress; PLAN_ADDRESS_SLOTS],
	/// Fixed 128-byte UTF-8 metadata URI (retaining trailing NUL padding on
	/// decode; use [`Self::metadata_uri_trimmed`] for display).
	pub metadata_uri: String,
}

impl PlanData {
	/// Returns `metadata_uri` with trailing NUL padding bytes stripped.
	pub fn metadata_uri_trimmed(&self) -> &str {
		self.metadata_uri.trim_end_matches('\0')
	}

	fn decode_from(reader: &mut BinaryReader<'_>) -> Result<Self, SolanaError> {
		let plan_id = reader.read_u64_le()?;
		let mint = reader.read_address()?;
		let terms = PlanTerms::decode_from(reader)?;
		let end_ts = reader.read_i64_le()?;
		let destinations = [
			reader.read_address()?,
			reader.read_address()?,
			reader.read_address()?,
			reader.read_address()?,
		];
		let pullers = [
			reader.read_address()?,
			reader.read_address()?,
			reader.read_address()?,
			reader.read_address()?,
		];
		let raw_uri = reader.read_exact::<PLAN_METADATA_URI_LEN>()?;
		let metadata_uri =
			String::from_utf8(raw_uri.to_vec()).map_err(|_| SolanaError::InvalidUtf8)?;
		Ok(Self {
			plan_id,
			mint,
			terms,
			end_ts,
			destinations,
			pullers,
			metadata_uri,
		})
	}

	/// Strictly decodes a 456-byte [`PlanData`] buffer.
	pub fn decode(bytes: &[u8]) -> Result<Self, SolanaError> {
		if bytes.len() < PLAN_DATA_LEN {
			return Err(SolanaError::Truncated);
		}

		if bytes.len() > PLAN_DATA_LEN {
			return Err(SolanaError::UnexpectedLength {
				expected: PLAN_DATA_LEN,
				actual: bytes.len(),
			});
		}

		let mut reader = BinaryReader::new(bytes);
		Self::decode_from(&mut reader)
	}

	/// Encodes this [`PlanData`] to its exact 456-byte wire representation,
	/// right-padding `metadata_uri` with NUL bytes to 128 bytes.
	pub fn encode(&self) -> Result<Vec<u8>, SolanaError> {
		let uri_bytes = self.metadata_uri.as_bytes();

		if uri_bytes.len() > PLAN_METADATA_URI_LEN {
			return Err(SolanaError::MetadataUriTooLong {
				len: uri_bytes.len(),
				max: PLAN_METADATA_URI_LEN,
			});
		}

		let mut out = Vec::with_capacity(PLAN_DATA_LEN);
		out.extend_from_slice(&self.plan_id.to_le_bytes());
		out.extend_from_slice(self.mint.as_bytes());
		out.extend_from_slice(&self.terms.encode());
		out.extend_from_slice(&self.end_ts.to_le_bytes());

		for address in &self.destinations {
			out.extend_from_slice(address.as_bytes());
		}

		for address in &self.pullers {
			out.extend_from_slice(address.as_bytes());
		}

		out.extend_from_slice(uri_bytes);
		out.resize(PLAN_DATA_LEN, 0);
		Ok(out)
	}
}

/// On-chain `Plan` account (491 bytes, discriminator `1`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct PlanAccount {
	pub discriminator: u8,
	pub owner: SolanaAddress,
	pub bump: u8,
	pub status: PlanStatus,
	pub data: PlanData,
}

impl PlanAccount {
	/// First configured payment destination, or the merchant when all slots are
	/// empty.
	pub fn collection_destination(&self) -> SolanaAddress {
		self.data
			.destinations
			.iter()
			.copied()
			.find(|address| *address != system_program_id())
			.unwrap_or(self.owner)
	}

	/// Strictly decodes a 491-byte `Plan` account and verifies discriminator
	/// `1` and a valid [`PlanStatus`] byte.
	pub fn decode(bytes: &[u8]) -> Result<Self, SolanaError> {
		if bytes.len() < PLAN_ACCOUNT_LEN {
			return Err(SolanaError::Truncated);
		}

		if bytes.len() > PLAN_ACCOUNT_LEN {
			return Err(SolanaError::UnexpectedLength {
				expected: PLAN_ACCOUNT_LEN,
				actual: bytes.len(),
			});
		}

		let mut reader = BinaryReader::new(bytes);
		let discriminator = reader.read_u8()?;

		if discriminator != AccountDiscriminator::Plan.as_u8() {
			return Err(SolanaError::InvalidDiscriminator(discriminator));
		}

		let owner = reader.read_address()?;
		let bump = reader.read_u8()?;
		let status = PlanStatus::try_from(reader.read_u8()?)?;
		let data = PlanData::decode_from(&mut reader)?;
		Ok(Self {
			discriminator,
			owner,
			bump,
			status,
			data,
		})
	}

	/// Encodes this `Plan` account to its exact 491-byte wire representation.
	pub fn encode(&self) -> Result<Vec<u8>, SolanaError> {
		let data = self.data.encode()?;
		let mut out = Vec::with_capacity(PLAN_ACCOUNT_LEN);
		out.push(self.discriminator);
		out.extend_from_slice(self.owner.as_bytes());
		out.push(self.bump);
		out.push(self.status.as_u8());
		out.extend_from_slice(&data);
		Ok(out)
	}
}

/// On-chain `SubscriptionDelegation` account (155 bytes, discriminator `4`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct SubscriptionDelegationAccount {
	pub header: DelegationHeader,
	pub terms: PlanTerms,
	pub amount_pulled_in_period: u64,
	pub current_period_start_ts: i64,
	/// `0` while active and renewing; non-zero Unix timestamp once cancelled.
	pub expires_at_ts: i64,
}

impl SubscriptionDelegationAccount {
	fn decode_prefix(bytes: &[u8]) -> Result<(Self, &[u8]), SolanaError> {
		if bytes.len() < SUBSCRIPTION_DELEGATION_LEN {
			return Err(SolanaError::Truncated);
		}

		let mut reader = BinaryReader::new(bytes);
		let header = DelegationHeader::decode_from(&mut reader)?;

		if header.discriminator != AccountDiscriminator::SubscriptionDelegation.as_u8() {
			return Err(SolanaError::InvalidDiscriminator(header.discriminator));
		}

		let terms = PlanTerms::decode_from(&mut reader)?;
		let amount_pulled_in_period = reader.read_u64_le()?;

		let current_period_start_ts = reader.read_i64_le()?;
		let expires_at_ts = reader.read_i64_le()?;
		Ok((
			Self {
				header,
				terms,
				amount_pulled_in_period,
				current_period_start_ts,
				expires_at_ts,
			},
			reader.remaining(),
		))
	}

	/// Strictly decodes an exact 155-byte `SubscriptionDelegation` account.
	pub fn decode(bytes: &[u8]) -> Result<Self, SolanaError> {
		let (account, trailing) = Self::decode_prefix(bytes)?;

		if !trailing.is_empty() {
			return Err(SolanaError::UnexpectedLength {
				expected: SUBSCRIPTION_DELEGATION_LEN,
				actual: bytes.len(),
			});
		}

		Ok(account)
	}

	/// Decodes the frozen 155-byte V1 prefix and preserves any future appended
	/// tail bytes (matching `solana_kit_subscriptions`'s revoke-tail contract).
	pub fn decode_with_tail(bytes: &[u8]) -> Result<(Self, Vec<u8>), SolanaError> {
		let (account, trailing) = Self::decode_prefix(bytes)?;
		Ok((account, trailing.to_vec()))
	}

	/// Encodes this `SubscriptionDelegation` to its exact 155-byte wire layout.
	pub fn encode(&self) -> [u8; SUBSCRIPTION_DELEGATION_LEN] {
		let mut out = [0u8; SUBSCRIPTION_DELEGATION_LEN];
		out[0..107].copy_from_slice(&self.header.encode());
		out[107..131].copy_from_slice(&self.terms.encode());
		out[131..139].copy_from_slice(&self.amount_pulled_in_period.to_le_bytes());
		out[139..147].copy_from_slice(&self.current_period_start_ts.to_le_bytes());
		out[147..155].copy_from_slice(&self.expires_at_ts.to_le_bytes());
		out
	}
}

/// Lifecycle state byte (offset 108) of an SPL Token / Token-2022 account.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum SplTokenAccountState {
	Uninitialized = 0,
	Initialized = 1,
	Frozen = 2,
}

impl TryFrom<u8> for SplTokenAccountState {
	type Error = SolanaError;

	fn try_from(value: u8) -> Result<Self, Self::Error> {
		match value {
			0 => Ok(Self::Uninitialized),
			1 => Ok(Self::Initialized),
			2 => Ok(Self::Frozen),
			other => Err(SolanaError::InvalidTokenAccountState(other)),
		}
	}
}

/// Decoded base fields of a 165-byte SPL Token (or extended Token-2022)
/// token account, used to verify balance and `SubscriptionAuthority` approval.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct SplTokenAccountSummary {
	pub mint: SolanaAddress,
	pub owner: SolanaAddress,
	pub amount: u64,
	pub delegate: Option<SolanaAddress>,
	pub state: SplTokenAccountState,
	pub delegated_amount: u64,
}

impl SplTokenAccountSummary {
	/// Decodes the base 165-byte SPL Token / Token-2022 token account layout.
	///
	/// If `bytes.len() > 165` (Token-2022 account with extensions), validates
	/// that byte 165 equals `2` (`AccountType::Account`).
	pub fn decode(bytes: &[u8]) -> Result<Self, SolanaError> {
		if bytes.len() < SPL_TOKEN_ACCOUNT_MIN_LEN {
			return Err(SolanaError::Truncated);
		}

		if bytes.len() > SPL_TOKEN_ACCOUNT_MIN_LEN {
			let account_type = bytes[TOKEN_2022_ACCOUNT_TYPE_OFFSET];

			if account_type != TOKEN_2022_TOKEN_ACCOUNT_TYPE {
				return Err(SolanaError::InvalidToken2022AccountType(account_type));
			}
		}

		let mut reader = BinaryReader::new(bytes);
		let mint = reader.read_address()?; // 0..32
		let owner = reader.read_address()?; // 32..64
		let amount = reader.read_u64_le()?; // 64..72
		let delegate_tag = reader.read_u32_le()?; // 72..76
		let delegate_addr = reader.read_address()?; // 76..108

		let delegate = match delegate_tag {
			0 => None,
			1 => Some(delegate_addr),
			other => return Err(SolanaError::InvalidOptionTag(other)),
		};

		let state = SplTokenAccountState::try_from(reader.read_u8()?)?; // 108

		let _is_native_tag = reader.read_u32_le()?; // 109..113
		let _is_native = reader.read_u64_le()?; // 113..121
		let delegated_amount = reader.read_u64_le()?; // 121..129
		// Bytes 129..165 hold `close_authority` (`COption<Pubkey>`).

		Ok(Self {
			mint,
			owner,
			amount,
			delegate,
			state,
			delegated_amount,
		})
	}

	/// Encodes a standard 165-byte SPL Token account (primarily for tests).
	pub fn encode(&self) -> [u8; SPL_TOKEN_ACCOUNT_MIN_LEN] {
		let mut out = [0u8; SPL_TOKEN_ACCOUNT_MIN_LEN];
		out[0..32].copy_from_slice(self.mint.as_bytes());
		out[32..64].copy_from_slice(self.owner.as_bytes());
		out[64..72].copy_from_slice(&self.amount.to_le_bytes());

		if let Some(delegate) = self.delegate {
			out[72..76].copy_from_slice(&1u32.to_le_bytes());
			out[76..108].copy_from_slice(delegate.as_bytes());
		}

		out[108] = self.state as u8;

		out[121..129].copy_from_slice(&self.delegated_amount.to_le_bytes());
		out
	}
}

// ---------------------------------------------------------------------------
// Wire instruction DTOs & builders
// ---------------------------------------------------------------------------

/// One account entry in a [`PreparedSolanaInstruction`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct SolanaAccountMeta {
	/// Base58-encoded 32-byte Solana account address.
	pub pubkey: String,
	pub is_signer: bool,
	pub is_writable: bool,
}

impl SolanaAccountMeta {
	fn writable_signer(address: &SolanaAddress) -> Self {
		Self {
			pubkey: address.to_string(),
			is_signer: true,
			is_writable: true,
		}
	}

	fn readonly_signer(address: &SolanaAddress) -> Self {
		Self {
			pubkey: address.to_string(),
			is_signer: true,
			is_writable: false,
		}
	}

	fn writable(address: &SolanaAddress) -> Self {
		Self {
			pubkey: address.to_string(),
			is_signer: false,
			is_writable: true,
		}
	}

	fn readonly(address: &SolanaAddress) -> Self {
		Self {
			pubkey: address.to_string(),
			is_signer: false,
			is_writable: false,
		}
	}
}

/// An unsigned Solana instruction ready for wallet or CLI signing.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct PreparedSolanaInstruction {
	/// Base58-encoded program ID.
	pub program_id: String,
	/// Ordered accounts and their signer/writable flags.
	pub accounts: Vec<SolanaAccountMeta>,
	/// Standard base64-encoded instruction data bytes.
	pub data_base64: String,
	/// Human-readable description of what this instruction does.
	pub description: String,
}

impl PreparedSolanaInstruction {
	/// Decodes [`Self::data_base64`] into raw instruction bytes.
	pub fn data_bytes(&self) -> Result<Vec<u8>, SolanaError> {
		BASE64
			.decode(&self.data_base64)
			.map_err(|_| SolanaError::InvalidBase64)
	}
}

/// Prepared unsigned transaction payload for subscribing an organisation to a
/// Solana Subscriptions plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PreparedSolanaSubscription {
	/// Solana cluster name (for example `mainnet-beta`, `devnet`, or
	/// `localnet`).
	pub cluster: String,
	/// Sanitized public RPC URL (never contains embedded API keys).
	pub rpc_url: String,
	pub program_id: String,
	pub plan_slug: String,
	pub plan_pda: String,
	pub subscription_pda: String,
	pub subscription_authority_pda: String,
	pub subscriber_ata: String,
	pub mint: String,
	/// Token base units billed per period.
	pub amount: u64,
	/// Billing period length in hours.
	pub period_hours: u64,
	/// Recent blockhash fetched from the cluster for compiling a transaction.
	pub recent_blockhash: String,
	/// Whether the subscriber's token account did not exist and a
	/// `CreateIdempotent` ATA instruction was prepended.
	pub needs_ata_create: bool,
	/// Whether the subscriber's `SubscriptionAuthority` did not exist and an
	/// `InitSubscriptionAuthority` instruction was prepended.
	pub needs_authority_init: bool,
	/// Ordered instructions to sign and submit in one transaction.
	pub instructions: Vec<PreparedSolanaInstruction>,
}

/// Prepared unsigned transaction payload for cancelling or resuming an
/// existing Solana subscription.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PreparedSolanaAction {
	pub cluster: String,
	/// Sanitized public RPC URL (never contains embedded API keys).
	pub rpc_url: String,
	pub program_id: String,
	pub plan_pda: String,
	pub subscription_pda: String,
	pub recent_blockhash: String,
	pub instructions: Vec<PreparedSolanaInstruction>,
}

/// Payload for the `Subscribe` instruction (tag `11`, 73 payload bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct SubscribeData {
	pub plan_id: u64,
	pub plan_bump: u8,
	pub expected_mint: SolanaAddress,
	pub expected_amount: u64,
	pub expected_period_hours: u64,
	pub expected_created_at: i64,
	pub expected_subscription_authority_init_id: i64,
}

impl SubscribeData {
	/// Encodes this payload to its exact 73-byte little-endian layout.
	pub fn encode(&self) -> [u8; 73] {
		let mut out = [0u8; 73];
		out[0..8].copy_from_slice(&self.plan_id.to_le_bytes());
		out[8] = self.plan_bump;
		out[9..41].copy_from_slice(self.expected_mint.as_bytes());
		out[41..49].copy_from_slice(&self.expected_amount.to_le_bytes());
		out[49..57].copy_from_slice(&self.expected_period_hours.to_le_bytes());
		out[57..65].copy_from_slice(&self.expected_created_at.to_le_bytes());
		out[65..73].copy_from_slice(&self.expected_subscription_authority_init_id.to_le_bytes());

		out
	}
}

/// Payload for the `TransferSubscription` instruction (tag `10`, 72 payload
/// bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct TransferData {
	pub amount: u64,
	pub delegator: SolanaAddress,
	pub mint: SolanaAddress,
}

impl TransferData {
	/// Encodes this payload to its exact 72-byte little-endian layout.
	pub fn encode(&self) -> [u8; 72] {
		let mut out = [0u8; 72];
		out[0..8].copy_from_slice(&self.amount.to_le_bytes());
		out[8..40].copy_from_slice(self.delegator.as_bytes());
		out[40..72].copy_from_slice(self.mint.as_bytes());
		out
	}
}

/// Builds an `InitSubscriptionAuthority` instruction (tag `0`, account roles
/// `Swrwrr` or `SwrwrrS` when an explicit sponsor `payer` is given).
pub fn init_subscription_authority_ix(
	program_id: &SolanaAddress,
	owner: &SolanaAddress,
	token_mint: &SolanaAddress,
	user_ata: &SolanaAddress,
	token_program: &SolanaAddress,
	payer: Option<SolanaAddress>,
) -> Result<PreparedSolanaInstruction, SolanaError> {
	let authority = find_subscription_authority(program_id, owner, token_mint)
		.ok_or(SolanaError::NoViableBump)?;
	let mut accounts = vec![
		SolanaAccountMeta::writable_signer(owner),
		SolanaAccountMeta::writable(&authority.address),
		SolanaAccountMeta::readonly(token_mint),
		SolanaAccountMeta::writable(user_ata),
		SolanaAccountMeta::readonly(&system_program_id()),
		SolanaAccountMeta::readonly(token_program),
	];

	if let Some(payer) = payer {
		accounts.push(SolanaAccountMeta::writable_signer(&payer));
	}

	Ok(PreparedSolanaInstruction {
		program_id: program_id.to_string(),
		accounts,
		data_base64: BASE64.encode([IX_INIT_SUBSCRIPTION_AUTHORITY]),
		description: "Initialize Solana subscription authority and approve token delegate"
			.to_owned(),
	})
}

/// Builds a `Subscribe` instruction (tag `11`, account roles `Srrwrrrr` or
/// `SrrwrrrrS` when an explicit sponsor `payer` is given).
pub fn subscribe_ix(
	program_id: &SolanaAddress,
	subscriber: &SolanaAddress,
	merchant: &SolanaAddress,
	plan_pda: &SolanaAddress,
	subscription_authority_pda: &SolanaAddress,
	data: &SubscribeData,
	payer: Option<SolanaAddress>,
) -> Result<PreparedSolanaInstruction, SolanaError> {
	let subscription = find_subscription_delegation(program_id, plan_pda, subscriber)
		.ok_or(SolanaError::NoViableBump)?;
	let event_authority = find_event_authority(program_id).ok_or(SolanaError::NoViableBump)?;
	let mut accounts = vec![
		SolanaAccountMeta::writable_signer(subscriber),
		SolanaAccountMeta::readonly(merchant),
		SolanaAccountMeta::readonly(plan_pda),
		SolanaAccountMeta::writable(&subscription.address),
		SolanaAccountMeta::readonly(subscription_authority_pda),
		SolanaAccountMeta::readonly(&system_program_id()),
		SolanaAccountMeta::readonly(&event_authority.address),
		SolanaAccountMeta::readonly(program_id),
	];

	if let Some(payer) = payer {
		accounts.push(SolanaAccountMeta::writable_signer(&payer));
	}

	let mut bytes = Vec::with_capacity(74);
	bytes.push(IX_SUBSCRIBE);
	bytes.extend_from_slice(&data.encode());
	Ok(PreparedSolanaInstruction {
		program_id: program_id.to_string(),
		accounts,
		data_base64: BASE64.encode(bytes),
		description: "Subscribe to recurring Solana payment plan".to_owned(),
	})
}

/// Builds a `CancelSubscription` instruction (tag `12`, account roles `srwrr`).
pub fn cancel_subscription_ix(
	program_id: &SolanaAddress,
	subscriber: &SolanaAddress,
	plan_pda: &SolanaAddress,
) -> Result<PreparedSolanaInstruction, SolanaError> {
	let subscription = find_subscription_delegation(program_id, plan_pda, subscriber)
		.ok_or(SolanaError::NoViableBump)?;
	let event_authority = find_event_authority(program_id).ok_or(SolanaError::NoViableBump)?;
	let accounts = vec![
		SolanaAccountMeta::readonly_signer(subscriber),
		SolanaAccountMeta::readonly(plan_pda),
		SolanaAccountMeta::writable(&subscription.address),
		SolanaAccountMeta::readonly(&event_authority.address),
		SolanaAccountMeta::readonly(program_id),
	];
	Ok(PreparedSolanaInstruction {
		program_id: program_id.to_string(),
		accounts,
		data_base64: BASE64.encode([IX_CANCEL_SUBSCRIPTION]),
		description: "Cancel Solana subscription at end of current billing period".to_owned(),
	})
}

/// Builds a `ResumeSubscription` instruction (tag `13`, account roles
/// `srwrrr`).
pub fn resume_subscription_ix(
	program_id: &SolanaAddress,
	subscriber: &SolanaAddress,
	plan_pda: &SolanaAddress,
	subscription_authority_pda: &SolanaAddress,
	expected_expires_at_ts: i64,
) -> Result<PreparedSolanaInstruction, SolanaError> {
	let subscription = find_subscription_delegation(program_id, plan_pda, subscriber)
		.ok_or(SolanaError::NoViableBump)?;
	let event_authority = find_event_authority(program_id).ok_or(SolanaError::NoViableBump)?;
	let accounts = vec![
		SolanaAccountMeta::readonly_signer(subscriber),
		SolanaAccountMeta::readonly(plan_pda),
		SolanaAccountMeta::writable(&subscription.address),
		SolanaAccountMeta::readonly(subscription_authority_pda),
		SolanaAccountMeta::readonly(&event_authority.address),
		SolanaAccountMeta::readonly(program_id),
	];
	let mut bytes = [0u8; 9];
	bytes[0] = IX_RESUME_SUBSCRIPTION;
	bytes[1..9].copy_from_slice(&expected_expires_at_ts.to_le_bytes());
	Ok(PreparedSolanaInstruction {
		program_id: program_id.to_string(),
		accounts,
		data_base64: BASE64.encode(bytes),
		description: "Resume cancelled Solana subscription".to_owned(),
	})
}

/// Builds a `CancelSubscriptionNow` instruction (tag `17`, account roles
/// `ssrwrr`).
pub fn cancel_subscription_now_ix(
	program_id: &SolanaAddress,
	subscriber: &SolanaAddress,
	merchant: &SolanaAddress,
	plan_pda: &SolanaAddress,
	expected_current_period_start_ts: i64,
) -> Result<PreparedSolanaInstruction, SolanaError> {
	let subscription = find_subscription_delegation(program_id, plan_pda, subscriber)
		.ok_or(SolanaError::NoViableBump)?;
	let event_authority = find_event_authority(program_id).ok_or(SolanaError::NoViableBump)?;
	let accounts = vec![
		SolanaAccountMeta::readonly_signer(subscriber),
		SolanaAccountMeta::readonly_signer(merchant),
		SolanaAccountMeta::readonly(plan_pda),
		SolanaAccountMeta::writable(&subscription.address),
		SolanaAccountMeta::readonly(&event_authority.address),
		SolanaAccountMeta::readonly(program_id),
	];
	let mut bytes = [0u8; 9];
	bytes[0] = IX_CANCEL_SUBSCRIPTION_NOW;
	bytes[1..9].copy_from_slice(&expected_current_period_start_ts.to_le_bytes());
	Ok(PreparedSolanaInstruction {
		program_id: program_id.to_string(),
		accounts,
		data_base64: BASE64.encode(bytes),
		description: "Immediately cancel Solana subscription with merchant co-signature".to_owned(),
	})
}

/// Builds a `TransferSubscription` instruction (tag `10`, account roles
/// `wrrwwsrrrr`).
#[allow(clippy::too_many_arguments)]
pub fn transfer_subscription_ix(
	program_id: &SolanaAddress,
	subscription_pda: &SolanaAddress,
	plan_pda: &SolanaAddress,
	subscription_authority_pda: &SolanaAddress,
	delegator_ata: &SolanaAddress,
	receiver_ata: &SolanaAddress,
	caller: &SolanaAddress,
	token_mint: &SolanaAddress,
	token_program: &SolanaAddress,
	data: &TransferData,
) -> Result<PreparedSolanaInstruction, SolanaError> {
	let event_authority = find_event_authority(program_id).ok_or(SolanaError::NoViableBump)?;
	let accounts = vec![
		SolanaAccountMeta::writable(subscription_pda),
		SolanaAccountMeta::readonly(plan_pda),
		SolanaAccountMeta::readonly(subscription_authority_pda),
		SolanaAccountMeta::writable(delegator_ata),
		SolanaAccountMeta::writable(receiver_ata),
		SolanaAccountMeta::readonly_signer(caller),
		SolanaAccountMeta::readonly(token_mint),
		SolanaAccountMeta::readonly(token_program),
		SolanaAccountMeta::readonly(&event_authority.address),
		SolanaAccountMeta::readonly(program_id),
	];
	let mut bytes = Vec::with_capacity(73);
	bytes.push(IX_TRANSFER_SUBSCRIPTION);
	bytes.extend_from_slice(&data.encode());
	Ok(PreparedSolanaInstruction {
		program_id: program_id.to_string(),
		accounts,
		data_base64: BASE64.encode(bytes),
		description: "Collect recurring subscription payment".to_owned(),
	})
}

/// Builds an SPL Associated Token Account `CreateIdempotent` instruction
/// (instruction byte `[1]`, account roles `Swrrrr`).
pub fn create_associated_token_account_idempotent_ix(
	payer: &SolanaAddress,
	owner: &SolanaAddress,
	mint: &SolanaAddress,
	token_program: &SolanaAddress,
) -> Result<PreparedSolanaInstruction, SolanaError> {
	let ata = find_associated_token_address(owner, mint, token_program)
		.ok_or(SolanaError::NoViableBump)?;
	let accounts = vec![
		SolanaAccountMeta::writable_signer(payer),
		SolanaAccountMeta::writable(&ata.address),
		SolanaAccountMeta::readonly(owner),
		SolanaAccountMeta::readonly(mint),
		SolanaAccountMeta::readonly(&system_program_id()),
		SolanaAccountMeta::readonly(token_program),
	];
	Ok(PreparedSolanaInstruction {
		program_id: ASSOCIATED_TOKEN_PROGRAM_ID.to_owned(),
		accounts,
		data_base64: BASE64.encode([IX_ATA_CREATE_IDEMPOTENT]),
		description: "Create associated token account if missing".to_owned(),
	})
}

// ---------------------------------------------------------------------------
// Schedule math (mirrors `solana_kit_subscriptions::schedule`)
// ---------------------------------------------------------------------------

/// Hard expiry predicate: equality (`now == expiry`) is still billable, and
/// `expiry == 0` means unbounded (never expires).
pub const fn is_expired(expiry: i64, now: i64) -> bool {
	expiry != 0 && now > expiry
}

/// Converts a billing period in whole hours into positive `i64` seconds
/// without lossy casts or wraparound.
pub fn period_seconds(hours: u64) -> Result<i64, SolanaError> {
	if hours == 0 {
		return Err(SolanaError::InvalidPeriodLength);
	}

	let seconds = hours
		.checked_mul(SECONDS_PER_HOUR)
		.ok_or(SolanaError::ArithmeticOverflow)?;
	i64::try_from(seconds).map_err(|_| SolanaError::ArithmeticOverflow)
}

/// Validates a plan's `end_ts`: zero (no end) or at least one full billing
/// period after `now`.
pub fn validate_plan_end(end: i64, hours: u64, now: i64) -> Result<(), SolanaError> {
	if end == 0 {
		return Ok(());
	}

	let earliest = now
		.checked_add(period_seconds(hours)?)
		.ok_or(SolanaError::ArithmeticOverflow)?;

	if end < earliest {
		return Err(SolanaError::InvalidEndTs);
	}

	Ok(())
}

/// Validates a fixed-delegation transfer without mutating the snapshot.
pub fn validate_fixed_transfer(
	amount: u64,
	remaining: u64,
	expiry: i64,
	now: i64,
) -> Result<(), SolanaError> {
	if amount == 0 {
		return Err(SolanaError::InvalidAmount);
	}

	if is_expired(expiry, now) {
		return Err(SolanaError::DelegationExpired);
	}

	if amount > remaining {
		return Err(SolanaError::AmountExceedsLimit);
	}

	Ok(())
}

/// Compares all immutable billing terms, preserving the program's approval
/// invariant.
pub fn check_plan_terms(snapshot: &PlanTerms, expected: &PlanTerms) -> Result<(), SolanaError> {
	if snapshot != expected {
		return Err(SolanaError::PlanTermsMismatch);
	}

	Ok(())
}

/// Off-chain mirror of a recurring delegation / subscription billing window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct RecurringAllowance {
	/// Start of the last observed billing period (Unix seconds).
	pub period_start: i64,
	/// Token base units already pulled in that period.
	pub pulled: u64,
	/// Maximum token base units pullable per period.
	pub amount_per_period: u64,
	/// Positive period length in seconds.
	pub period_seconds: u64,
	/// Hard expiry timestamp; `0` means unbounded.
	pub expiry: i64,
}

impl RecurringAllowance {
	fn checked_period(&self) -> Result<i64, SolanaError> {
		let period =
			i64::try_from(self.period_seconds).map_err(|_| SolanaError::InvalidPeriodLength)?;

		if period == 0 {
			return Err(SolanaError::InvalidPeriodLength);
		}

		Ok(period)
	}

	/// Advances whole elapsed billing periods up to `now`, capping finite
	/// `expiry` at the final period boundary strictly before `expiry`.
	pub fn advance(mut self, now: i64) -> Result<Self, SolanaError> {
		let period = self.checked_period()?;
		let elapsed_now = now
			.checked_sub(self.period_start)
			.ok_or(SolanaError::ArithmeticOverflow)?;

		if elapsed_now < period {
			return Ok(self);
		}

		let last = if self.expiry == 0 {
			now
		} else {
			now.min(
				self.expiry
					.checked_sub(1)
					.ok_or(SolanaError::ArithmeticUnderflow)?,
			)
		};

		if last < self.period_start {
			return Ok(self);
		}

		let elapsed = last
			.checked_sub(self.period_start)
			.ok_or(SolanaError::ArithmeticOverflow)?;
		let increment = (elapsed / period)
			.checked_mul(period)
			.ok_or(SolanaError::ArithmeticOverflow)?;
		let next = self
			.period_start
			.checked_add(increment)
			.ok_or(SolanaError::ArithmeticOverflow)?;

		if next > self.period_start {
			self.period_start = next;
			self.pulled = 0;
		}

		Ok(self)
	}

	/// Returns the proposed new snapshot if pulling `amount` at `now` is valid.
	pub fn transfer(self, amount: u64, now: i64) -> Result<Self, SolanaError> {
		if amount == 0 {
			return Err(SolanaError::InvalidAmount);
		}

		if is_expired(self.expiry, now) {
			return Err(SolanaError::DelegationExpired);
		}

		let _period = self.checked_period()?;

		if now < self.period_start {
			return Err(SolanaError::DelegationNotStarted);
		}

		let mut proposed = self.advance(now)?;
		let available = self
			.amount_per_period
			.checked_sub(proposed.pulled)
			.ok_or(SolanaError::ArithmeticUnderflow)?;

		if amount > available {
			return Err(SolanaError::AmountExceedsPeriodLimit);
		}

		proposed.pulled = proposed
			.pulled
			.checked_add(amount)
			.ok_or(SolanaError::ArithmeticOverflow)?;
		Ok(proposed)
	}

	/// End timestamp of the billing period containing `now` (capped by finite
	/// `expiry` when set).
	pub fn current_period_end(&self, now: i64) -> Result<i64, SolanaError> {
		let period = self.checked_period()?;
		let periods_elapsed = if now < self.period_start {
			0
		} else {
			now.checked_sub(self.period_start)
				.ok_or(SolanaError::ArithmeticOverflow)?
				/ period
		};

		let next_boundary = periods_elapsed
			.checked_add(1)
			.and_then(|count| count.checked_mul(period))
			.and_then(|offset| self.period_start.checked_add(offset))
			.ok_or(SolanaError::ArithmeticOverflow)?;

		if self.expiry != 0 {
			Ok(next_boundary.min(self.expiry))
		} else {
			Ok(next_boundary)
		}
	}
}

// ---------------------------------------------------------------------------
// Solana legacy message compiler & wire transaction serializer
// ---------------------------------------------------------------------------

/// Encodes a `u16` in Solana's `short_vec` (compact-u16) format.
pub fn encode_short_u16(mut value: u16, out: &mut Vec<u8>) {
	loop {
		let mut byte = (value & 0x7f) as u8;
		value >>= 7;

		if value == 0 {
			out.push(byte);
			break;
		}

		byte |= 0x80;
		out.push(byte);
	}
}

/// Decodes a Solana `short_vec` (compact-u16) from the start of `bytes`,
/// returning `(value, bytes_consumed)`.
pub fn decode_short_u16(bytes: &[u8]) -> Result<(u16, usize), SolanaError> {
	let mut value = 0u32;

	for (index, &byte) in bytes.iter().take(3).enumerate() {
		let low = u32::from(byte & 0x7f);

		if index == 2 && (byte & 0x80 != 0 || low > 3) {
			return Err(SolanaError::InvalidMessageHeader);
		}

		value |= low << (index * 7);

		if byte & 0x80 == 0 {
			return Ok((value as u16, index + 1));
		}
	}

	Err(SolanaError::Truncated)
}

/// Result of compiling instructions into a legacy Solana message ready for
/// Ed25519 signing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompiledLegacyMessage {
	/// Exact serialized legacy message bytes to sign with each signer's Ed25519
	/// key.
	pub message_bytes: Vec<u8>,
	/// Required signer public keys, in the exact order signatures must appear.
	pub signer_pubkeys: Vec<SolanaAddress>,
	/// Full deduplicated account key table in canonical message order.
	pub account_keys: Vec<SolanaAddress>,
}

struct ParsedInstruction {
	program_id: SolanaAddress,
	accounts: Vec<(SolanaAddress, bool, bool)>,
	data: Vec<u8>,
}

fn parse_instructions(
	instructions: &[PreparedSolanaInstruction],
) -> Result<Vec<ParsedInstruction>, SolanaError> {
	let mut parsed = Vec::with_capacity(instructions.len());

	for ix in instructions {
		let program_id = SolanaAddress::parse(&ix.program_id)?;
		let data = ix.data_bytes()?;

		if u16::try_from(data.len()).is_err() || u16::try_from(ix.accounts.len()).is_err() {
			return Err(SolanaError::InstructionLimitExceeded);
		}

		let mut accounts = Vec::with_capacity(ix.accounts.len());

		for meta in &ix.accounts {
			accounts.push((
				SolanaAddress::parse(&meta.pubkey)?,
				meta.is_signer,
				meta.is_writable,
			));
		}

		parsed.push(ParsedInstruction {
			program_id,
			accounts,
			data,
		});
	}

	Ok(parsed)
}

/// Compiles `instructions` into a canonical Solana legacy message with `payer`
/// as fee payer (index `0`) and `recent_blockhash` (32-byte base58 hash).
///
/// The returned `message_bytes` can be signed directly with Ed25519 keypairs
/// matching `signer_pubkeys` and assembled into a wire transaction via
/// [`assemble_legacy_transaction`] or [`assemble_legacy_transaction_base64`].
pub fn compile_legacy_message(
	payer: &SolanaAddress,
	recent_blockhash: &str,
	instructions: &[PreparedSolanaInstruction],
) -> Result<CompiledLegacyMessage, SolanaError> {
	let blockhash =
		base58::decode_exact::<32>(recent_blockhash).ok_or(SolanaError::InvalidBlockhash)?;

	if u16::try_from(instructions.len()).is_err() {
		return Err(SolanaError::InstructionLimitExceeded);
	}

	let parsed = parse_instructions(instructions)?;

	// Merge account privileges across all instructions; `payer` is always a
	// writable signer placed at index 0.
	let mut flags: BTreeMap<SolanaAddress, (bool, bool)> = BTreeMap::new();
	flags.insert(*payer, (true, true));

	for ix in &parsed {
		flags.entry(ix.program_id).or_insert((false, false));

		for &(address, is_signer, is_writable) in &ix.accounts {
			let entry = flags.entry(address).or_insert((false, false));
			entry.0 |= is_signer;
			entry.1 |= is_writable;
		}
	}

	let mut writable_signers = vec![*payer];
	let mut readonly_signers = Vec::new();
	let mut writable_unsigned = Vec::new();
	let mut readonly_unsigned = Vec::new();

	for (address, (is_signer, is_writable)) in flags {
		if address == *payer {
			continue;
		}

		match (is_signer, is_writable) {
			(true, true) => writable_signers.push(address),
			(true, false) => readonly_signers.push(address),
			(false, true) => writable_unsigned.push(address),
			(false, false) => readonly_unsigned.push(address),
		}
	}

	let total_keys = writable_signers.len()
		+ readonly_signers.len()
		+ writable_unsigned.len()
		+ readonly_unsigned.len();
	let num_required_signatures = writable_signers.len() + readonly_signers.len();

	if total_keys > MAX_LEGACY_ACCOUNT_KEYS
		|| num_required_signatures > usize::from(u8::MAX)
		|| readonly_signers.len() > usize::from(u8::MAX)
		|| readonly_unsigned.len() > usize::from(u8::MAX)
	{
		return Err(SolanaError::TooManyAccounts);
	}

	let mut signer_pubkeys = Vec::with_capacity(num_required_signatures);
	signer_pubkeys.extend_from_slice(&writable_signers);
	signer_pubkeys.extend_from_slice(&readonly_signers);

	let mut account_keys = Vec::with_capacity(total_keys);
	account_keys.extend_from_slice(&writable_signers);
	account_keys.extend_from_slice(&readonly_signers);
	account_keys.extend_from_slice(&writable_unsigned);
	account_keys.extend_from_slice(&readonly_unsigned);

	let index_of: BTreeMap<SolanaAddress, u8> = account_keys
		.iter()
		.enumerate()
		.map(|(idx, &addr)| (addr, idx as u8))
		.collect();

	let mut message_bytes = Vec::with_capacity(3 + 3 + total_keys * 32 + 32 + 64);
	// Header: (num_required_signatures, num_readonly_signed,
	// num_readonly_unsigned)
	message_bytes.push(num_required_signatures as u8);
	message_bytes.push(readonly_signers.len() as u8);
	message_bytes.push(readonly_unsigned.len() as u8);

	// Account keys
	encode_short_u16(account_keys.len() as u16, &mut message_bytes);

	for key in &account_keys {
		message_bytes.extend_from_slice(key.as_bytes());
	}

	// Recent blockhash
	message_bytes.extend_from_slice(&blockhash);

	// Compiled instructions
	encode_short_u16(parsed.len() as u16, &mut message_bytes);

	for ix in &parsed {
		message_bytes.push(index_of[&ix.program_id]);
		encode_short_u16(ix.accounts.len() as u16, &mut message_bytes);

		for (addr, ..) in &ix.accounts {
			message_bytes.push(index_of[addr]);
		}

		encode_short_u16(ix.data.len() as u16, &mut message_bytes);
		message_bytes.extend_from_slice(&ix.data);
	}

	Ok(CompiledLegacyMessage {
		message_bytes,
		signer_pubkeys,
		account_keys,
	})
}

/// Assembles a raw wire-format Solana legacy transaction from `signatures`
/// (in `signer_pubkeys` order) and `message_bytes`.
pub fn assemble_legacy_transaction(
	signatures: &[[u8; 64]],
	message_bytes: &[u8],
) -> Result<Vec<u8>, SolanaError> {
	let required = *message_bytes
		.first()
		.ok_or(SolanaError::InvalidMessageHeader)?;

	if required == 0 {
		return Err(SolanaError::InvalidMessageHeader);
	}

	let expected = usize::from(required);

	if signatures.len() != expected {
		return Err(SolanaError::InvalidSignatureCount {
			expected,
			actual: signatures.len(),
		});
	}

	let mut out = Vec::with_capacity(3 + signatures.len() * 64 + message_bytes.len());
	encode_short_u16(signatures.len() as u16, &mut out);

	for sig in signatures {
		out.extend_from_slice(sig);
	}

	out.extend_from_slice(message_bytes);
	Ok(out)
}

/// Assembles and base64-encodes a wire-format Solana legacy transaction for
/// JSON-RPC `sendTransaction`.
pub fn assemble_legacy_transaction_base64(
	signatures: &[[u8; 64]],
	message_bytes: &[u8],
) -> Result<String, SolanaError> {
	Ok(BASE64.encode(assemble_legacy_transaction(signatures, message_bytes)?))
}

#[cfg(test)]
mod tests {
	use super::*;

	// Exact constants from `solana_support.rs` in `pina-rs/solana_kit`.
	const NUMBER: u64 = 0x0807_0605_0403_0201;
	const SIGNED: i64 = 0x0807_0605_0403_0201;
	const WORD: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
	const ADDRESS: SolanaAddress = SolanaAddress::from_bytes([77; 32]);
	const BUMP: u8 = 201;
	const FIRST_SEED: SolanaAddress = SolanaAddress::from_bytes([31; 32]);
	const SECOND_SEED: SolanaAddress = SolanaAddress::from_bytes([73; 32]);
	const OVERRIDE: SolanaAddress = SolanaAddress::from_bytes([91; 32]);

	fn words(count: usize) -> Vec<u8> {
		WORD.repeat(count)
	}

	fn fixture_terms() -> PlanTerms {
		PlanTerms {
			amount: NUMBER,
			period_hours: NUMBER,
			created_at: SIGNED,
		}
	}

	fn fixture_plan_data() -> PlanData {
		PlanData {
			plan_id: NUMBER,
			mint: ADDRESS,
			terms: fixture_terms(),
			end_ts: SIGNED,
			destinations: [ADDRESS; 4],
			pullers: [ADDRESS; 4],
			metadata_uri: "x".repeat(PLAN_METADATA_URI_LEN),
		}
	}

	fn fixture_plan_bytes() -> Vec<u8> {
		let mut bytes = words(1);
		bytes.extend([77; 32]);
		bytes.extend(words(4));
		bytes.extend([77; 32].repeat(PLAN_ADDRESS_SLOTS * 2));
		bytes.extend([b'x'; PLAN_METADATA_URI_LEN]);
		bytes
	}

	fn fixture_header(discriminator: u8) -> DelegationHeader {
		DelegationHeader {
			discriminator,
			version: 1,
			bump: BUMP,
			delegator: ADDRESS,
			delegatee: ADDRESS,
			payer: ADDRESS,
			init_id: SIGNED,
		}
	}

	fn fixture_header_bytes(discriminator: u8) -> Vec<u8> {
		let mut bytes = vec![discriminator, 1, BUMP];
		bytes.extend([77; 96]);
		bytes.extend(WORD);
		bytes
	}

	fn role_codes(accounts: &[SolanaAccountMeta]) -> String {
		accounts
			.iter()
			.map(|meta| match (meta.is_signer, meta.is_writable) {
				(false, false) => 'r',
				(false, true) => 'w',
				(true, false) => 's',
				(true, true) => 'S',
			})
			.collect()
	}

	#[test]
	fn well_known_constants_and_address_round_trip() {
		assert_eq!(
			subscriptions_program_id().to_string(),
			SUBSCRIPTIONS_PROGRAM_ID
		);
		assert_eq!(system_program_id().to_string(), SYSTEM_PROGRAM_ID);
		assert_eq!(spl_token_program_id().to_string(), SPL_TOKEN_PROGRAM_ID);
		assert_eq!(token_2022_program_id().to_string(), TOKEN_2022_PROGRAM_ID);
		assert_eq!(
			associated_token_program_id().to_string(),
			ASSOCIATED_TOKEN_PROGRAM_ID
		);
		assert_eq!(usdc_mainnet_mint().to_string(), USDC_MAINNET_MINT);
		assert_eq!(usdc_devnet_mint().to_string(), USDC_DEVNET_MINT);

		// Seamless Pubkey interop & JSON serde round-trip.
		let addr = subscriptions_program_id();
		let pubkey: Pubkey = addr.into();
		assert_eq!(SolanaAddress::from(pubkey), addr);
		let json = serde_json::to_string(&addr).unwrap();
		assert_eq!(json, format!("\"{SUBSCRIPTIONS_PROGRAM_ID}\""));
		assert_eq!(serde_json::from_str::<SolanaAddress>(&json).unwrap(), addr);

		// Reject whitespace, non-base58, and wrong lengths.
		for bad in [
			"",
			" 11111111111111111111111111111111 ",
			"111111111111111111111111111111111",
			"De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR40",
			"not-an-address",
		] {
			assert_eq!(
				SolanaAddress::parse(bad),
				Err(SolanaError::InvalidAddress),
				"{bad:?}"
			);
		}
	}

	#[test]
	fn edwards_d_constant_satisfies_defining_equation() {
		use ed25519_curve::Fe;
		// d * 121666 + 121665 == 0 (mod p)
		let lhs = Fe::EDWARDS_D
			.mul(Fe::from_u64(121_666))
			.add(Fe::from_u64(121_665));
		assert!(lhs.eq_mod_p(Fe::ZERO));
	}

	#[test]
	fn pure_rust_is_on_curve_matches_solana_runtime_and_ed25519_dalek() {
		const fn encoding(low: u8, fill: u8, high: u8) -> [u8; 32] {
			let mut bytes = [fill; 32];
			bytes[0] = low;
			bytes[31] = high;
			bytes
		}

		// All 7 pinned vectors from
		// `solana_kit_core/tests/core_parity/curve.rs`.
		let basepoint = encoding(0x58, 0x66, 0x66);
		let identity = encoding(1, 0, 0);
		let minus_one = encoding(0xec, 0xff, 0x7f);
		let zero = [0u8; 32];
		let two = encoding(2, 0, 0);
		let signed_identity = encoding(1, 0, 0x80);
		let signed_minus_one = encoding(0xec, 0xff, 0xff);

		for (bytes, expected) in [
			(basepoint, true),
			(identity, true),
			(minus_one, true),
			(zero, true),
			(two, false),
			(signed_identity, true),
			(signed_minus_one, true),
		] {
			assert_eq!(is_on_curve(&bytes), expected);
			#[cfg(not(target_arch = "wasm32"))]
			assert_eq!(
				ed25519_dalek::VerifyingKey::from_bytes(&bytes).is_ok(),
				expected
			);
		}

		// Boundary non-canonical values y >= p (e.g. y = p, p + 1, p + 2, 2^255
		// - 1) with both sign bits 0 and 1.
		#[cfg(not(target_arch = "wasm32"))]
		{
			for low in 0xeau8..=0xffu8 {
				for high in [0x7fu8, 0xffu8] {
					let candidate = encoding(low, 0xff, high);
					let dalek = ed25519_dalek::VerifyingKey::from_bytes(&candidate).is_ok();
					assert_eq!(
						is_on_curve(&candidate),
						dalek,
						"mismatch at boundary low={low:#x} high={high:#x}"
					);
				}
			}

			// Cross-verify 2,000 deterministic SHA-256 outputs against
			// `ed25519-dalek`.
			let mut on_count = 0usize;

			for i in 0u32..2_000 {
				let digest: [u8; 32] = Sha256::digest(i.to_le_bytes()).into();
				let ours = is_on_curve(&digest);
				let dalek = ed25519_dalek::VerifyingKey::from_bytes(&digest).is_ok();
				assert_eq!(ours, dalek, "mismatch at vector {i}");

				if ours {
					on_count += 1;
				}
			}

			// Roughly half of random 256-bit strings decompress to curve
			// points.
			assert!(
				(850..=1150).contains(&on_count),
				"unexpected on-curve ratio: {on_count}/2000"
			);
		}
	}

	#[test]
	fn pda_derivation_matches_real_solana_vectors_and_idl_recipes() {
		// Vector from `solana_kit_core/src/crypto/pda.rs` doc test.
		let program = SolanaAddress::parse("CZ3TbkgUYpDAJVEWpujQhDSgzNTeqbokrJmYa1j4HAZc").unwrap();
		let expected =
			SolanaAddress::parse("9tVtkyCGAHSDDBPwz7895aC3p2gJRjpu2v26o35FTUco").unwrap();
		let derived = find_program_address(&[], &program).unwrap();
		assert_eq!(derived.address, expected);
		assert_eq!(derived.bump, 255);
		assert!(!derived.address.is_on_curve());

		// Real USDC ATA for a known Solana wallet:
		// owner = 11111111111111111111111111111111, mint = USDC_MAINNET_MINT,
		// token_program = SPL_TOKEN_PROGRAM_ID.
		let system_usdc_ata = find_associated_token_address(
			&system_program_id(),
			&usdc_mainnet_mint(),
			&spl_token_program_id(),
		)
		.unwrap();
		assert!(!system_usdc_ata.address.is_on_curve());
		assert_eq!(
			create_program_address(
				&[
					system_program_id().as_bytes(),
					spl_token_program_id().as_bytes(),
					usdc_mainnet_mint().as_bytes(),
					&[system_usdc_ata.bump],
				],
				&associated_token_program_id()
			)
			.unwrap(),
			system_usdc_ata.address
		);

		// Subscriptions program PDAs with distinct nonzero seeds.
		let prog = subscriptions_program_id();
		let nonce = NUMBER.to_le_bytes();
		assert_eq!(
			find_plan(&prog, &FIRST_SEED, NUMBER).unwrap(),
			find_program_address(&[b"plan", FIRST_SEED.as_bytes(), &nonce], &prog).unwrap()
		);
		assert_eq!(
			find_subscription_authority(&prog, &FIRST_SEED, &SECOND_SEED).unwrap(),
			find_program_address(
				&[
					b"SubscriptionAuthority",
					FIRST_SEED.as_bytes(),
					SECOND_SEED.as_bytes()
				],
				&prog
			)
			.unwrap()
		);
		// Verify exact Codama IDL seed order: `[b"subscription", plan_pda,
		// subscriber]`!
		assert_eq!(
			find_subscription_delegation(&prog, &FIRST_SEED, &SECOND_SEED).unwrap(),
			find_program_address(
				&[
					b"subscription",
					FIRST_SEED.as_bytes(),
					SECOND_SEED.as_bytes()
				],
				&prog
			)
			.unwrap()
		);
		assert_ne!(
			find_subscription_delegation(&prog, &FIRST_SEED, &SECOND_SEED).unwrap(),
			find_subscription_delegation(&prog, &SECOND_SEED, &FIRST_SEED).unwrap()
		);

		let event_auth = find_event_authority(&prog).unwrap();
		assert_eq!(
			event_auth,
			find_program_address(&[b"event_authority"], &prog).unwrap()
		);
		assert!(!event_auth.address.is_on_curve());

		// Seed length and count bounds.
		assert_eq!(
			try_find_program_address(&[&[0u8; 33]], &prog),
			Err(SolanaError::SeedTooLong)
		);
		let sixteen: [&[u8]; 16] = [b"a"; 16];
		assert_eq!(
			try_find_program_address(&sixteen, &prog),
			Err(SolanaError::TooManySeeds)
		);
	}

	#[test]
	fn account_codecs_match_solana_kit_subscriptions_byte_vectors() {
		// 1. SubscriptionAuthority (106 bytes, discriminator 0)
		let auth = SubscriptionAuthorityAccount {
			discriminator: 0,
			user: ADDRESS,
			token_mint: ADDRESS,
			payer: ADDRESS,
			bump: BUMP,
			init_id: SIGNED,
		};
		let mut auth_bytes = vec![0];
		auth_bytes.extend([77; 96]);
		auth_bytes.push(BUMP);
		auth_bytes.extend(WORD);
		assert_eq!(auth_bytes.len(), SUBSCRIPTION_AUTHORITY_LEN);
		assert_eq!(auth.encode().as_slice(), auth_bytes.as_slice());
		assert_eq!(
			SubscriptionAuthorityAccount::decode(&auth_bytes).unwrap(),
			auth
		);

		assert_eq!(
			identify_account(&auth_bytes).unwrap(),
			AccountDiscriminator::SubscriptionAuthority
		);
		let mut wrong_disc = auth_bytes.clone();
		wrong_disc[0] = 1;
		assert_eq!(
			SubscriptionAuthorityAccount::decode(&wrong_disc),
			Err(SolanaError::InvalidDiscriminator(1))
		);
		assert_eq!(
			SubscriptionAuthorityAccount::decode(&auth_bytes[..auth_bytes.len() - 1]),
			Err(SolanaError::Truncated)
		);
		let mut trailing = auth_bytes.clone();
		trailing.push(0);
		assert!(matches!(
			SubscriptionAuthorityAccount::decode(&trailing),
			Err(SolanaError::UnexpectedLength {
				expected: SUBSCRIPTION_AUTHORITY_LEN,
				actual: 107
			})
		));

		// 2. Plan (491 bytes, discriminator 1)
		let plan = PlanAccount {
			discriminator: 1,
			owner: ADDRESS,
			bump: BUMP,
			status: PlanStatus::Active,
			data: fixture_plan_data(),
		};
		let mut plan_bytes = vec![1];
		plan_bytes.extend([77; 32]);
		plan_bytes.extend([BUMP, 1]);
		plan_bytes.extend(fixture_plan_bytes());
		assert_eq!(plan_bytes.len(), PLAN_ACCOUNT_LEN);
		assert_eq!(plan.encode().unwrap(), plan_bytes);
		assert_eq!(PlanAccount::decode(&plan_bytes).unwrap(), plan);

		assert_eq!(
			identify_account(&plan_bytes).unwrap(),
			AccountDiscriminator::Plan
		);

		// Invalid plan status byte
		let mut bad_status = plan_bytes.clone();
		bad_status[34] = 2;
		assert_eq!(
			PlanAccount::decode(&bad_status),
			Err(SolanaError::InvalidPlanStatus(2))
		);

		// Fixed UTF-8 metadata_uri: multibyte char, NUL padding, trimming,
		// overlong, invalid UTF-8
		let mut short_uri = fixture_plan_data();
		short_uri.metadata_uri = "é".to_owned();
		let encoded = short_uri.encode().unwrap();
		let decoded = PlanData::decode(&encoded).unwrap();
		assert_eq!(
			decoded.metadata_uri,
			format!("é{}", "\0".repeat(PLAN_METADATA_URI_LEN - 2))
		);
		assert_eq!(decoded.metadata_uri_trimmed(), "é");

		short_uri.metadata_uri = "x".repeat(PLAN_METADATA_URI_LEN + 1);
		assert_eq!(
			short_uri.encode(),
			Err(SolanaError::MetadataUriTooLong {
				len: PLAN_METADATA_URI_LEN + 1,
				max: PLAN_METADATA_URI_LEN,
			})
		);

		let mut invalid_utf8 = encoded;
		let uri_offset = invalid_utf8.len() - PLAN_METADATA_URI_LEN;
		invalid_utf8[uri_offset] = u8::MAX;
		assert_eq!(
			PlanData::decode(&invalid_utf8),
			Err(SolanaError::InvalidUtf8)
		);

		// 3. SubscriptionDelegation (155 bytes, discriminator 4, plus
		//    revoke-tail)
		let sub = SubscriptionDelegationAccount {
			header: fixture_header(4),
			terms: fixture_terms(),
			amount_pulled_in_period: NUMBER,
			current_period_start_ts: SIGNED,
			expires_at_ts: SIGNED,
		};
		let mut sub_bytes = fixture_header_bytes(4);
		sub_bytes.extend(words(6));
		assert_eq!(sub_bytes.len(), SUBSCRIPTION_DELEGATION_LEN);
		assert_eq!(sub.encode().as_slice(), sub_bytes.as_slice());
		assert_eq!(
			SubscriptionDelegationAccount::decode(&sub_bytes).unwrap(),
			sub
		);
		assert_eq!(
			identify_account(&sub_bytes).unwrap(),
			AccountDiscriminator::SubscriptionDelegation
		);

		let mut with_tail = sub_bytes.clone();
		with_tail.extend([211, 212, 213]);
		assert!(SubscriptionDelegationAccount::decode(&with_tail).is_err());
		assert_eq!(
			SubscriptionDelegationAccount::decode_with_tail(&with_tail).unwrap(),
			(sub, vec![211, 212, 213])
		);
		assert_eq!(
			SubscriptionDelegationAccount::decode_with_tail(&sub_bytes[..sub_bytes.len() - 1]),
			Err(SolanaError::Truncated)
		);
	}

	#[test]
	fn spl_token_account_decoder_handles_spl_and_token_2022() {
		let summary = SplTokenAccountSummary {
			mint: usdc_mainnet_mint(),
			owner: FIRST_SEED,
			amount: 50_000_000,
			delegate: Some(SECOND_SEED),
			state: SplTokenAccountState::Initialized,
			delegated_amount: u64::MAX,
		};
		let encoded = summary.encode();
		assert_eq!(SplTokenAccountSummary::decode(&encoded).unwrap(), summary);

		// Token-2022 extended account (byte 165 == 2)
		let mut ext = encoded.to_vec();
		ext.push(TOKEN_2022_TOKEN_ACCOUNT_TYPE);
		ext.extend_from_slice(&[0u8; 8]);
		assert_eq!(SplTokenAccountSummary::decode(&ext).unwrap(), summary);

		// Token-2022 mint (byte 165 == 1) rejected as token account
		ext[TOKEN_2022_ACCOUNT_TYPE_OFFSET] = 1;
		assert_eq!(
			SplTokenAccountSummary::decode(&ext),
			Err(SolanaError::InvalidToken2022AccountType(1))
		);

		// No delegate
		let no_del = SplTokenAccountSummary {
			delegate: None,
			delegated_amount: 0,
			..summary
		};
		assert_eq!(
			SplTokenAccountSummary::decode(&no_del.encode()).unwrap(),
			no_del
		);

		// Invalid COption tag & invalid state
		let mut bad_opt = encoded;
		bad_opt[72] = 2;
		assert_eq!(
			SplTokenAccountSummary::decode(&bad_opt),
			Err(SolanaError::InvalidOptionTag(2))
		);
		let mut bad_state = encoded;
		bad_state[108] = 9;
		assert_eq!(
			SplTokenAccountSummary::decode(&bad_state),
			Err(SolanaError::InvalidTokenAccountState(9))
		);
	}

	#[test]
	fn authority_and_subscribe_instruction_builders_match_wire_spec() {
		let prog = subscriptions_program_id();
		let event_auth = find_event_authority(&prog).unwrap().address;

		// 1. InitSubscriptionAuthority (tag 0, Swrwrr / SwrwrrS)
		let ix = init_subscription_authority_ix(
			&prog,
			&FIRST_SEED,
			&SECOND_SEED,
			&ADDRESS,
			&spl_token_program_id(),
			None,
		)
		.unwrap();
		assert_eq!(ix.program_id, SUBSCRIPTIONS_PROGRAM_ID);
		assert_eq!(ix.data_bytes().unwrap(), vec![0]);
		assert_eq!(role_codes(&ix.accounts), "Swrwrr");
		assert_eq!(
			ix.accounts[1].pubkey,
			find_subscription_authority(&prog, &FIRST_SEED, &SECOND_SEED)
				.unwrap()
				.address
				.to_string()
		);
		assert_eq!(ix.accounts[4].pubkey, SYSTEM_PROGRAM_ID);

		let ix_sponsored = init_subscription_authority_ix(
			&prog,
			&FIRST_SEED,
			&SECOND_SEED,
			&ADDRESS,
			&spl_token_program_id(),
			Some(OVERRIDE),
		)
		.unwrap();
		assert_eq!(role_codes(&ix_sponsored.accounts), "SwrwrrS");
		assert_eq!(ix_sponsored.accounts[6].pubkey, OVERRIDE.to_string());

		// 2. Subscribe (tag 11, Srrwrrrr / SrrwrrrrS)
		let sub_data = SubscribeData {
			plan_id: NUMBER,
			plan_bump: BUMP,
			expected_mint: ADDRESS,
			expected_amount: NUMBER,
			expected_period_hours: NUMBER,
			expected_created_at: SIGNED,
			expected_subscription_authority_init_id: SIGNED,
		};
		let mut expected_sub_bytes = vec![11];
		expected_sub_bytes.extend(words(1));
		expected_sub_bytes.push(BUMP);
		expected_sub_bytes.extend([77; 32]);
		expected_sub_bytes.extend(words(4));

		let ix = subscribe_ix(
			&prog,
			&FIRST_SEED,
			&ADDRESS,
			&SECOND_SEED,
			&ADDRESS,
			&sub_data,
			None,
		)
		.unwrap();
		assert_eq!(ix.data_bytes().unwrap(), expected_sub_bytes);
		assert_eq!(role_codes(&ix.accounts), "Srrwrrrr");
		assert_eq!(
			ix.accounts[3].pubkey,
			find_subscription_delegation(&prog, &SECOND_SEED, &FIRST_SEED)
				.unwrap()
				.address
				.to_string()
		);
		assert_eq!(ix.accounts[5].pubkey, SYSTEM_PROGRAM_ID);
		assert_eq!(ix.accounts[6].pubkey, event_auth.to_string());
		assert_eq!(ix.accounts[7].pubkey, SUBSCRIPTIONS_PROGRAM_ID);

		let ix_sponsored = subscribe_ix(
			&prog,
			&FIRST_SEED,
			&ADDRESS,
			&SECOND_SEED,
			&ADDRESS,
			&sub_data,
			Some(OVERRIDE),
		)
		.unwrap();
		assert_eq!(role_codes(&ix_sponsored.accounts), "SrrwrrrrS");
		assert_eq!(ix_sponsored.accounts[8].pubkey, OVERRIDE.to_string());
	}

	#[test]
	fn lifecycle_transfer_and_ata_instruction_builders_match_wire_spec() {
		let prog = subscriptions_program_id();

		// 3. CancelSubscription (tag 12, srwrr)
		let ix = cancel_subscription_ix(&prog, &FIRST_SEED, &SECOND_SEED).unwrap();
		assert_eq!(ix.data_bytes().unwrap(), vec![12]);
		assert_eq!(role_codes(&ix.accounts), "srwrr");
		assert_eq!(
			ix.accounts[2].pubkey,
			find_subscription_delegation(&prog, &SECOND_SEED, &FIRST_SEED)
				.unwrap()
				.address
				.to_string()
		);

		// 4. ResumeSubscription (tag 13, srwrrr)
		let ix =
			resume_subscription_ix(&prog, &FIRST_SEED, &SECOND_SEED, &ADDRESS, SIGNED).unwrap();
		let mut expected_resume = vec![13];
		expected_resume.extend(WORD);
		assert_eq!(ix.data_bytes().unwrap(), expected_resume);
		assert_eq!(role_codes(&ix.accounts), "srwrrr");

		// 5. CancelSubscriptionNow (tag 17, ssrwrr)
		let ix = cancel_subscription_now_ix(&prog, &FIRST_SEED, &OVERRIDE, &SECOND_SEED, SIGNED)
			.unwrap();
		let mut expected_cancel_now = vec![17];
		expected_cancel_now.extend(WORD);
		assert_eq!(ix.data_bytes().unwrap(), expected_cancel_now);
		assert_eq!(role_codes(&ix.accounts), "ssrwrr");
		assert_eq!(ix.accounts[1].pubkey, OVERRIDE.to_string());

		// 6. TransferSubscription (tag 10, wrrwwsrrrr)
		let xfer_data = TransferData {
			amount: NUMBER,
			delegator: ADDRESS,
			mint: ADDRESS,
		};
		let mut expected_xfer = vec![10];
		expected_xfer.extend(words(1));
		expected_xfer.extend([77; 64]);
		let ix = transfer_subscription_ix(
			&prog,
			&ADDRESS,
			&SECOND_SEED,
			&ADDRESS,
			&ADDRESS,
			&ADDRESS,
			&OVERRIDE,
			&ADDRESS,
			&spl_token_program_id(),
			&xfer_data,
		)
		.unwrap();
		assert_eq!(ix.data_bytes().unwrap(), expected_xfer);
		assert_eq!(role_codes(&ix.accounts), "wrrwwsrrrr");
		assert_eq!(ix.accounts[5].pubkey, OVERRIDE.to_string());

		// 7. CreateIdempotent ATA (byte 1, Swrrrr)
		let ata_ix = create_associated_token_account_idempotent_ix(
			&OVERRIDE,
			&FIRST_SEED,
			&usdc_mainnet_mint(),
			&spl_token_program_id(),
		)
		.unwrap();
		assert_eq!(ata_ix.program_id, ASSOCIATED_TOKEN_PROGRAM_ID);
		assert_eq!(ata_ix.data_bytes().unwrap(), vec![1]);
		assert_eq!(role_codes(&ata_ix.accounts), "Swrrrr");
		assert_eq!(
			ata_ix.accounts[1].pubkey,
			find_associated_token_address(
				&FIRST_SEED,
				&usdc_mainnet_mint(),
				&spl_token_program_id()
			)
			.unwrap()
			.address
			.to_string()
		);
	}

	fn test_allowance(start: i64, pulled: u64, expiry: i64) -> RecurringAllowance {
		RecurringAllowance {
			period_start: start,
			pulled,
			amount_per_period: 100,
			period_seconds: 30,
			expiry,
		}
	}

	#[test]
	fn schedule_transfer_boundaries_match_solana_kit_vectors() {
		const ALLOWANCE: u64 = 100;
		const EXPIRY: i64 = 90;

		let original = test_allowance(0, ALLOWANCE, EXPIRY);
		// Capped at final period strictly before expiry (60..90), equality at
		// 90 still billable!
		assert_eq!(
			original.transfer(ALLOWANCE, EXPIRY).unwrap(),
			test_allowance(60, ALLOWANCE, EXPIRY)
		);
		assert_eq!(
			original.transfer(ALLOWANCE, 35).unwrap(),
			test_allowance(30, ALLOWANCE, EXPIRY)
		);
		assert_eq!(
			test_allowance(60, ALLOWANCE, EXPIRY).transfer(1, EXPIRY),
			Err(SolanaError::AmountExceedsPeriodLimit)
		);
		assert_eq!(
			original.transfer(1, EXPIRY + 1),
			Err(SolanaError::DelegationExpired)
		);
		assert_eq!(original.transfer(0, 0), Err(SolanaError::InvalidAmount));
		assert_eq!(
			original.transfer(1, -1),
			Err(SolanaError::DelegationNotStarted)
		);
		// Immutable snapshot
		assert_eq!(original.pulled, ALLOWANCE);

		assert!(!is_expired(EXPIRY, EXPIRY));
		assert!(is_expired(EXPIRY, EXPIRY + 1));
		assert!(!is_expired(0, i64::MAX));
		assert!(
			test_allowance(i64::MIN, 0, i64::MIN)
				.transfer(1, i64::MIN)
				.is_ok()
		);

		assert_eq!(
			validate_fixed_transfer(1, 0, 0, 0),
			Err(SolanaError::AmountExceedsLimit)
		);
		assert_eq!(
			validate_fixed_transfer(0, ALLOWANCE, 0, 0),
			Err(SolanaError::InvalidAmount)
		);
		assert_eq!(
			validate_fixed_transfer(1, ALLOWANCE, EXPIRY, EXPIRY + 1),
			Err(SolanaError::DelegationExpired)
		);
		assert!(validate_fixed_transfer(ALLOWANCE, ALLOWANCE, EXPIRY, EXPIRY).is_ok());
	}

	#[test]
	fn schedule_periods_plan_end_and_terms_match_solana_kit_vectors() {
		let mut bad = test_allowance(0, 0, 0);
		bad.period_seconds = 0;
		assert_eq!(bad.transfer(1, 0), Err(SolanaError::InvalidPeriodLength));
		bad.period_seconds = u64::MAX;
		assert_eq!(bad.transfer(1, 0), Err(SolanaError::InvalidPeriodLength));

		assert_eq!(
			test_allowance(i64::MIN, 0, 0).transfer(1, i64::MAX),
			Err(SolanaError::ArithmeticOverflow)
		);
		assert_eq!(
			test_allowance(0, 101, 0).transfer(1, 0),
			Err(SolanaError::ArithmeticUnderflow)
		);

		assert_eq!(period_seconds(1), Ok(3600));
		assert_eq!(period_seconds(0), Err(SolanaError::InvalidPeriodLength));
		assert_eq!(
			period_seconds(u64::MAX),
			Err(SolanaError::ArithmeticOverflow)
		);

		assert!(validate_plan_end(3600, 1, 0).is_ok());
		assert_eq!(
			validate_plan_end(3599, 1, 0),
			Err(SolanaError::InvalidEndTs)
		);
		assert_eq!(
			validate_plan_end(i64::MAX, 1, i64::MAX),
			Err(SolanaError::ArithmeticOverflow)
		);
		assert!(validate_plan_end(0, u64::MAX, i64::MAX).is_ok());

		// current_period_end
		let unbounded = test_allowance(1_000, 0, 0);
		assert_eq!(unbounded.current_period_end(900), Ok(1_030));
		assert_eq!(unbounded.current_period_end(1_000), Ok(1_030));
		assert_eq!(unbounded.current_period_end(1_029), Ok(1_030));
		assert_eq!(unbounded.current_period_end(1_030), Ok(1_060));
		let bounded = test_allowance(1_000, 0, 1_050);
		assert_eq!(bounded.current_period_end(1_020), Ok(1_030));
		assert_eq!(bounded.current_period_end(1_040), Ok(1_050));

		let mut changed = fixture_terms();
		assert!(check_plan_terms(&fixture_terms(), &changed).is_ok());
		changed.amount += 1;
		assert_eq!(
			check_plan_terms(&fixture_terms(), &changed),
			Err(SolanaError::PlanTermsMismatch)
		);
	}

	#[test]
	fn short_u16_round_trip_and_legacy_message_compilation() {
		for value in [0u16, 1, 127, 128, 255, 16_383, 16_384, u16::MAX] {
			let mut buf = Vec::new();
			encode_short_u16(value, &mut buf);
			let (decoded, consumed) = decode_short_u16(&buf).unwrap();
			assert_eq!(decoded, value);
			assert_eq!(consumed, buf.len());
		}

		let prog = subscriptions_program_id();
		let payer = SolanaAddress::from_bytes([11; 32]);
		let subscriber = SolanaAddress::from_bytes([22; 32]);
		let merchant = SolanaAddress::from_bytes([33; 32]);
		let plan_pda = find_plan(&prog, &merchant, 1).unwrap();
		let auth_pda =
			find_subscription_authority(&prog, &subscriber, &usdc_devnet_mint()).unwrap();
		let ata = find_associated_token_address(
			&subscriber,
			&usdc_devnet_mint(),
			&spl_token_program_id(),
		)
		.unwrap();

		let ix1 = init_subscription_authority_ix(
			&prog,
			&subscriber,
			&usdc_devnet_mint(),
			&ata.address,
			&spl_token_program_id(),
			Some(payer),
		)
		.unwrap();
		let ix2 = subscribe_ix(
			&prog,
			&subscriber,
			&merchant,
			&plan_pda.address,
			&auth_pda.address,
			&SubscribeData {
				plan_id: 1,
				plan_bump: plan_pda.bump,
				expected_mint: usdc_devnet_mint(),
				expected_amount: 20_000_000,
				expected_period_hours: 720,
				expected_created_at: 1_700_000_000,
				expected_subscription_authority_init_id: UNKNOWN_INIT_ID,
			},
			Some(payer),
		)
		.unwrap();

		let blockhash = SolanaAddress::from_bytes([9; 32]).to_string();
		let compiled = compile_legacy_message(&payer, &blockhash, &[ix1, ix2]).unwrap();

		// Header: 2 signers (payer + subscriber), both writable -> (2, 0,
		// readonly_unsigned)
		assert_eq!(compiled.message_bytes[0], 2);
		assert_eq!(compiled.message_bytes[1], 0);
		assert_eq!(compiled.signer_pubkeys, vec![payer, subscriber]);
		assert_eq!(compiled.account_keys[0], payer);
		assert_eq!(compiled.account_keys[1], subscriber);

		// Invalid signature count rejected
		assert_eq!(
			assemble_legacy_transaction(&[[0u8; 64]], &compiled.message_bytes),
			Err(SolanaError::InvalidSignatureCount {
				expected: 2,
				actual: 1
			})
		);

		// Real Ed25519 signing round-trip using ed25519-dalek in
		// dev-dependencies.
		#[cfg(not(target_arch = "wasm32"))]
		{
			use ed25519_dalek::Signer as _;
			use ed25519_dalek::SigningKey;

			let payer_key = SigningKey::from_bytes(&[0x11; 32]);
			let sub_key = SigningKey::from_bytes(&[0x22; 32]);
			let real_payer = SolanaAddress::from_bytes(payer_key.verifying_key().to_bytes());
			let real_sub = SolanaAddress::from_bytes(sub_key.verifying_key().to_bytes());
			let ix = cancel_subscription_ix(&prog, &real_sub, &plan_pda.address).unwrap();
			let msg = compile_legacy_message(&real_payer, &blockhash, &[ix]).unwrap();
			assert_eq!(msg.signer_pubkeys, vec![real_payer, real_sub]);
			// real_sub is a readonly signer -> header byte 1 == 1
			assert_eq!(msg.message_bytes[0], 2);

			assert_eq!(msg.message_bytes[1], 1);

			let sig1 = payer_key.sign(&msg.message_bytes).to_bytes();
			let sig2 = sub_key.sign(&msg.message_bytes).to_bytes();
			let wire_b64 =
				assemble_legacy_transaction_base64(&[sig1, sig2], &msg.message_bytes).unwrap();
			let wire = BASE64.decode(wire_b64).unwrap();
			// First byte is short_u16(2) = 2, then 128 bytes of signatures,
			// then exact message.
			assert_eq!(wire[0], 2);
			assert_eq!(&wire[1..65], &sig1);
			assert_eq!(&wire[65..129], &sig2);

			assert_eq!(&wire[129..], msg.message_bytes.as_slice());

			// Verify both signatures strictly against the message slice inside
			// the wire tx.
			payer_key
				.verifying_key()
				.verify_strict(&wire[129..], &ed25519_dalek::Signature::from_bytes(&sig1))
				.unwrap();
			sub_key
				.verifying_key()
				.verify_strict(&wire[129..], &ed25519_dalek::Signature::from_bytes(&sig2))
				.unwrap();
		}
	}
}
