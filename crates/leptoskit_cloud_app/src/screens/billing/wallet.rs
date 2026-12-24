//! Bind each wallet request to the plan or subscription shown on the billing
//! screen.

use leptoskit_cloud::billing::SolanaPlanInfo;
use leptoskit_cloud::billing::SolanaSubscriptionInfo;
use leptoskit_cloud::solana::PreparedSolanaAction;
use leptoskit_cloud::solana::PreparedSolanaSubscription;
use leptoskit_cloud::solana::SolanaAddress;
use leptoskit_cloud::solana::SubscribeData;
use leptoskit_cloud::solana::cancel_subscription_ix;
use leptoskit_cloud::solana::create_associated_token_account_idempotent_ix;
use leptoskit_cloud::solana::find_associated_token_address;
use leptoskit_cloud::solana::find_plan;
use leptoskit_cloud::solana::find_subscription_authority;
use leptoskit_cloud::solana::init_subscription_authority_ix;
use leptoskit_cloud::solana::resume_subscription_ix;
use leptoskit_cloud::solana::spl_token_program_id;
use leptoskit_cloud::solana::subscribe_ix;
use leptoskit_cloud::solana::token_2022_program_id;

pub(super) fn matches_offer(
	payer: &SolanaAddress,
	offer: &SolanaPlanInfo,
	prepared: &PreparedSolanaSubscription,
) -> bool {
	let matches = || -> Option<bool> {
		let subscribe = prepared.instructions.last()?;
		// The merchant is bound by the PDA in the offer the person selected.
		let merchant = SolanaAddress::parse(&subscribe.accounts.get(1)?.pubkey).ok()?;
		let program = SolanaAddress::parse(&prepared.program_id).ok()?;
		let plan = find_plan(&program, &merchant, offer.plan_id)?;

		if plan.address.to_string() != offer.plan_pda || prepared.plan_slug != offer.plan {
			return Some(false);
		}

		let mint = SolanaAddress::parse(&offer.mint).ok()?;
		let authority = find_subscription_authority(&program, payer, &mint)?.address;
		let bytes = subscribe.data_bytes().ok()?;
		let terms = SubscribeData {
			plan_id: offer.plan_id,
			plan_bump: plan.bump,
			expected_mint: mint,
			expected_amount: offer.amount,
			expected_period_hours: offer.period_hours,
			expected_created_at: i64::from_le_bytes(bytes.get(58..66)?.try_into().ok()?),
			expected_subscription_authority_init_id: i64::from_le_bytes(
				bytes.get(66..74)?.try_into().ok()?,
			),
		};
		let last = subscribe_ix(
			&program,
			payer,
			&merchant,
			&plan.address,
			&authority,
			&terms,
			None,
		)
		.ok()?;

		for token in [spl_token_program_id(), token_2022_program_id()] {
			let mut expected = Vec::new();
			let ata = find_associated_token_address(payer, &mint, &token)?.address;

			if prepared.needs_ata_create {
				expected.push(
					create_associated_token_account_idempotent_ix(payer, payer, &mint, &token)
						.ok()?,
				);
			}

			if prepared.needs_authority_init {
				expected.push(
					init_subscription_authority_ix(&program, payer, &mint, &ata, &token, None)
						.ok()?,
				);
			}

			expected.push(last.clone());

			if expected == prepared.instructions {
				return Some(true);
			}
		}

		Some(false)
	};
	matches().unwrap_or(false)
}

pub(super) fn matches_subscription(
	payer: &SolanaAddress,
	subscription: &SolanaSubscriptionInfo,
	prepared: &PreparedSolanaAction,
	resume: bool,
) -> bool {
	let matches = || -> Option<bool> {
		if payer.to_string() != subscription.subscriber || prepared.cluster != subscription.cluster
		{
			return Some(false);
		}
		let [instruction] = prepared.instructions.as_slice() else {
			return Some(false);
		};
		let program = SolanaAddress::parse(&subscription.program_id).ok()?;
		let plan = SolanaAddress::parse(&subscription.plan_pda).ok()?;
		let expected = if resume {
			let authority = SolanaAddress::parse(&subscription.authority_pda).ok()?;
			let expires =
				i64::from_le_bytes(instruction.data_bytes().ok()?.get(1..)?.try_into().ok()?);
			resume_subscription_ix(&program, payer, &plan, &authority, expires)
		} else {
			cancel_subscription_ix(&program, payer, &plan)
		}
		.ok()?;
		Some(expected == *instruction)
	};

	matches().unwrap_or(false)
}

#[cfg(test)]
mod tests {
	use leptoskit_cloud::solana::PreparedSolanaAction;
	use leptoskit_cloud::solana::subscriptions_program_id;

	use super::*;

	#[test]
	fn manage_request_matches_the_wallet_and_selected_action() {
		let payer = SolanaAddress::from_bytes([1; 32]);
		let plan = SolanaAddress::from_bytes([2; 32]);
		let authority = SolanaAddress::from_bytes([3; 32]);
		let program = subscriptions_program_id();
		let info = SolanaSubscriptionInfo {
			cluster: "devnet".into(),
			program_id: program.to_string(),
			plan_pda: plan.to_string(),
			subscriber: payer.to_string(),
			authority_pda: authority.to_string(),
			mint: String::new(),
			delegation_pda: String::new(),
			tx_signature: None,
		};
		let mut action = PreparedSolanaAction {
			cluster: info.cluster.clone(),
			program_id: info.program_id.clone(),
			plan_pda: info.plan_pda.clone(),
			subscription_pda: String::new(),
			rpc_url: String::new(),
			recent_blockhash: String::new(),
			instructions: vec![cancel_subscription_ix(&program, &payer, &plan).unwrap()],
		};
		assert!(matches_subscription(&payer, &info, &action, false));
		assert!(!matches_subscription(&payer, &info, &action, true));

		assert!(!matches_subscription(&plan, &info, &action, false));
		action.instructions.push(action.instructions[0].clone());
		assert!(!matches_subscription(&payer, &info, &action, false));
	}
}
