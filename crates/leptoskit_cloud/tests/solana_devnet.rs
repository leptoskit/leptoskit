//! Opt-in live Solana devnet verification test.
//!
//! Connects to `https://api.devnet.solana.com` via [`HttpSolanaRpc`], verifies
//! the deployed Subscriptions program
//! (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44`), exercises live
//! `getAccountInfo`, `getLatestBlockhash`, and batched `getMultipleAccounts`,
//! and locally compiles, signs, and verifies a `TransferSubscription` legacy
//! wire transaction against the live devnet blockhash without requiring funded
//! devnet SOL.
//!
//! Run explicitly with:
//! `cargo test -p leptoskit_cloud --features server --test solana_devnet --
//! --ignored --nocapture`

#![cfg(not(target_arch = "wasm32"))]

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::Signer as _;
use ed25519_dalek::SigningKey;
use ed25519_dalek::Verifier as _;
use leptoskit_cloud::server::HttpSolanaRpc;
use leptoskit_cloud::server::SolanaRpc as _;
use leptoskit_cloud::solana::IX_TRANSFER_SUBSCRIPTION;
use leptoskit_cloud::solana::SUBSCRIPTIONS_PROGRAM_ID;
use leptoskit_cloud::solana::SolanaAddress;
use leptoskit_cloud::solana::TransferData;
use leptoskit_cloud::solana::assemble_legacy_transaction_base64;
use leptoskit_cloud::solana::compile_legacy_message;
use leptoskit_cloud::solana::decode_short_u16;
use leptoskit_cloud::solana::find_associated_token_address;
use leptoskit_cloud::solana::find_plan;
use leptoskit_cloud::solana::find_subscription_authority;
use leptoskit_cloud::solana::find_subscription_delegation;
use leptoskit_cloud::solana::spl_token_program_id;
use leptoskit_cloud::solana::subscriptions_program_id;
use leptoskit_cloud::solana::transfer_subscription_ix;
use leptoskit_cloud::solana::usdc_devnet_mint;

const DEVNET_RPC_URL: &str = "https://api.devnet.solana.com";
const BPF_LOADER_UPGRADEABLE_ID: &str = "BPFLoaderUpgradeab1e11111111111111111111111";

#[tokio::test]
#[ignore = "requires live Solana devnet RPC; run with --ignored"]
async fn live_devnet_rpc_and_transfer_subscription_transaction() {
	let rpc = HttpSolanaRpc::new(DEVNET_RPC_URL).expect("valid devnet RPC URL");
	assert_eq!(rpc.public_endpoint(), DEVNET_RPC_URL);

	let program_id = subscriptions_program_id();
	assert_eq!(program_id.to_string(), SUBSCRIPTIONS_PROGRAM_ID);
	let bpf_loader = SolanaAddress::parse(BPF_LOADER_UPGRADEABLE_ID)
		.expect("valid BPFLoaderUpgradeable address");

	// 1. Live `getAccountInfo` for the deployed Subscriptions program.
	let program_account = rpc
		.get_account(&program_id)
		.await
		.expect("devnet getAccountInfo succeeds")
		.expect("Subscriptions program exists on Solana devnet");
	assert!(
		program_account.executable,
		"Subscriptions program on devnet must be executable"
	);
	assert_eq!(
		program_account.owner, bpf_loader,
		"Subscriptions program must be owned by BPFLoaderUpgradeable"
	);
	assert!(program_account.lamports > 0);

	// 2. Live `getLatestBlockhash` and strict 32-byte base58 decoding.
	let blockhash = rpc
		.get_latest_blockhash()
		.await
		.expect("devnet getLatestBlockhash succeeds");
	let blockhash_bytes = leptoskit_db::base58::decode_exact::<32>(&blockhash)
		.expect("live devnet blockhash decodes to exactly 32 bytes");
	assert_ne!(blockhash_bytes, [0u8; 32]);

	// 3. Live batched `getMultipleAccounts` including program ID + fresh PDA.
	let puller_key = SigningKey::from_bytes(&[0x5Au8; 32]);
	let puller = SolanaAddress::from_bytes(puller_key.verifying_key().to_bytes());
	let subscriber_key = SigningKey::from_bytes(&[0x3Cu8; 32]);
	let subscriber = SolanaAddress::from_bytes(subscriber_key.verifying_key().to_bytes());
	let mint = usdc_devnet_mint();
	let token_program = spl_token_program_id();

	let plan = find_plan(&program_id, &puller, 42_424_242).expect("canonical Plan PDA");
	let authority = find_subscription_authority(&program_id, &subscriber, &mint)
		.expect("canonical SubscriptionAuthority PDA");
	let delegation = find_subscription_delegation(&program_id, &plan.address, &subscriber)
		.expect("canonical SubscriptionDelegation PDA");
	let subscriber_ata = find_associated_token_address(&subscriber, &mint, &token_program)
		.expect("canonical subscriber ATA");
	let treasury_ata = find_associated_token_address(&puller, &mint, &token_program)
		.expect("canonical treasury ATA");

	let batch = rpc
		.get_multiple_accounts(&[program_id, delegation.address])
		.await
		.expect("devnet getMultipleAccounts succeeds");
	assert_eq!(batch.len(), 2);
	let batched_program = batch[0]
		.as_ref()
		.expect("program account present in batch response");
	assert!(batched_program.executable);
	assert_eq!(batched_program.owner, bpf_loader);
	assert_eq!(batched_program.lamports, program_account.lamports);
	assert!(
		batch[1].is_none(),
		"fresh synthetic SubscriptionDelegation PDA should not exist on devnet"
	);

	// 4. Build, compile, sign, and verify a `TransferSubscription` legacy
	// transaction against the live devnet blockhash (offline signing; no SOL
	// needed).
	let ix = transfer_subscription_ix(
		&program_id,
		&delegation.address,
		&plan.address,
		&authority.address,
		&subscriber_ata.address,
		&treasury_ata.address,
		&puller,
		&mint,
		&token_program,
		&TransferData {
			amount: 29_000_000,
			delegator: subscriber,
			mint,
		},
	)
	.expect("valid TransferSubscription instruction");
	let ix_bytes = ix.data_bytes().expect("valid instruction base64");
	assert_eq!(ix_bytes.len(), 73);
	assert_eq!(ix_bytes[0], IX_TRANSFER_SUBSCRIPTION);

	let compiled = compile_legacy_message(&puller, &blockhash, &[ix])
		.expect("compile TransferSubscription legacy message");
	assert_eq!(compiled.signer_pubkeys, vec![puller]);

	let signature = puller_key.sign(&compiled.message_bytes);
	let sig_bytes = signature.to_bytes();
	let tx_base64 = assemble_legacy_transaction_base64(&[sig_bytes], &compiled.message_bytes)
		.expect("assemble wire legacy transaction");
	let tx_raw = BASE64.decode(&tx_base64).expect("decode assembled base64");

	let (sig_count, prefix_len) = decode_short_u16(&tx_raw).expect("compact-u16 signature count");
	assert_eq!(sig_count, 1);
	let wire_sig = &tx_raw[prefix_len..prefix_len + 64];
	let wire_msg = &tx_raw[prefix_len + 64..];
	assert_eq!(wire_sig, sig_bytes);
	assert_eq!(wire_msg, compiled.message_bytes.as_slice());

	let parsed_sig = ed25519_dalek::Signature::from_slice(wire_sig).expect("64-byte signature");
	puller_key
		.verifying_key()
		.verify(wire_msg, &parsed_sig)
		.expect("Ed25519 signature must verify over wire message bytes");

	// Query live devnet slot for diagnostic visibility when run with
	// --nocapture.
	let slot_resp: serde_json::Value = reqwest::Client::new()
		.post(DEVNET_RPC_URL)
		.json(&serde_json::json!({
			"jsonrpc": "2.0",
			"id": 1,
			"method": "getSlot",
			"params": [{ "commitment": "confirmed" }],
		}))
		.send()
		.await
		.expect("devnet getSlot request")
		.json()
		.await
		.expect("devnet getSlot JSON");
	let slot = slot_resp["result"].as_u64().expect("numeric devnet slot");
	assert!(slot > 0);

	eprintln!(
		"Solana devnet verification passed: slot={slot} program={program_id} owner={} lamports={} \
		 blockhash={blockhash} delegation_pda={} tx_bytes={}",
		program_account.owner,
		program_account.lamports,
		delegation.address,
		tx_raw.len()
	);
}
