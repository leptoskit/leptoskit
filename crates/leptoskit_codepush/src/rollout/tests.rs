use super::*;
use crate::manifest::MANIFEST_FORMAT_VERSION;

const CHANNEL: &str = "ios-direct-1.0.0-a";

fn version(patch: u64) -> ReleaseVersion {
	ReleaseVersion {
		version: Version::new(1, 0, patch),
		build: 1,
	}
}

fn key() -> ReleaseSigningKey {
	ReleaseSigningKey::from_seed(&[7; 32])
}

fn track(keys: &TrustedKeys) -> Track<'_> {
	Track {
		app: "app",
		channel: CHANNEL,
		keys,
	}
}

fn offer(patch: u64) -> UpdateOffer {
	let manifest = BundleManifest {
		app: "app".into(),
		channel: CHANNEL.into(),
		version: version(patch).version,
		build: 1,
		format_version: MANIFEST_FORMAT_VERSION,
		created_unix: 1,
		files: vec![],
		entry: "app.wasm".into(),
		mandatory: true,
	};
	UpdateOffer {
		signature: Some(key().sign(&manifest)),
		manifest,
		download_url: String::new(),
		delta_url: None,
		binary_delta_url: None,
		delta_base_hash: None,
	}
}

fn policy(revision: u64) -> Rollout {
	Rollout {
		revision,
		expires_unix: 100,
		basis_points: 10_000,
		status: Status::Running,
		requirement: Requirement::Optional,
	}
}

fn host(current: &ReleaseVersion) -> Host<'_> {
	Host {
		installation: &[0; 16],
		active: current,
		floor: current,
		native: current,
		staged_hash: None,
		work: Work::SafePoint,
		connectivity: Connectivity::Online,
		now: 10,
	}
}

fn accept(state: &mut RolloutState, track: Track<'_>, offer: &UpdateOffer, policy: Rollout) {
	let control = policy.sign(&offer.manifest, &key()).unwrap();
	let wire = serde_json::to_vec(&control).unwrap();
	let received = serde_json::from_slice(&wire).unwrap();
	state.accept(track, offer, &received, 10).unwrap();
	assert_eq!(state.control(), Some(&control));
}

fn restart(state: &RolloutState) -> RolloutState {
	serde_json::from_slice(&serde_json::to_vec(state).unwrap()).unwrap()
}

#[test]
fn both_signatures_are_required_and_domain_separated() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let track = track(&keys);
	let mut state = RolloutState::default();
	let mut release = offer(1);
	let control = policy(1).sign(&release.manifest, &key()).unwrap();
	assert!(state.decide(track, &release, &host(&version(0))).is_err());

	let mut tampered = control.clone();
	tampered.statement = tampered.statement.replace("10000", "0");
	let mut swapped = control.clone();
	swapped
		.signature
		.clone_from(&release.signature.as_ref().unwrap().signature);
	let other = ReleaseSigningKey::from_seed(&[8; 32]);
	let untrusted = policy(1).sign(&release.manifest, &other).unwrap();

	for invalid in [tampered, swapped, untrusted] {
		assert!(state.accept(track, &release, &invalid, 10).is_err());
	}

	release
		.signature
		.as_mut()
		.unwrap()
		.signature
		.clone_from(&control.signature);
	assert!(state.accept(track, &release, &control, 10).is_err());
	release.signature = None;
	assert!(state.accept(track, &release, &control, 10).is_err());
	assert_eq!(state, RolloutState::default());
}

#[test]
fn signed_wrong_track_or_other_bundle_is_rejected_even_after_restart() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let track = track(&keys);
	let mut state = RolloutState::default();
	let release = offer(1);
	accept(&mut state, track, &release, policy(1));
	for (app, channel) in [
		("other", CHANNEL),
		("app", "ios-direct-2.0.0-a"),
		("app", "android-direct-1.0.0-a"),
		("app", "ios-store-1.0.0-a"),
		("app", "ios-direct-1.0.0-b"),
	] {
		let mut wrong = offer(1);
		wrong.manifest.app = app.into();
		wrong.manifest.channel = channel.into();
		wrong.manifest.version = Version::new(2, 2, 0);
		wrong.signature = Some(key().sign(&wrong.manifest));
		let control = policy(2).sign(&wrong.manifest, &key()).unwrap();
		assert!(state.accept(track, &wrong, &control, 10).is_err());
		assert!(
			restart(&state)
				.decide(
					Track {
						app,
						channel,
						..track
					},
					&release,
					&host(&version(0))
				)
				.is_err()
		);
	}
	let other = offer(2);
	let control = policy(2).sign(&other.manifest, &key()).unwrap();

	assert!(state.accept(track, &release, &control, 10).is_err());
	assert!(state.decide(track, &other, &host(&version(0))).is_err());
	let rotated = TrustedKeys::new([ReleaseSigningKey::from_seed(&[8; 32]).public_key()]).unwrap();
	assert!(
		restart(&state)
			.decide(
				Track {
					keys: &rotated,
					..track
				},
				&release,
				&host(&version(0))
			)
			.is_err()
	);
}

#[test]
fn a_tampered_cached_pause_cannot_authorize_a_replayed_running_revision() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let track = track(&keys);
	let release = offer(1);
	let running = policy(2).sign(&release.manifest, &key()).unwrap();
	let mut state = RolloutState::default();
	accept(
		&mut state,
		track,
		&release,
		Rollout {
			status: Status::Paused,
			..policy(3)
		},
	);

	let mut disk = serde_json::to_value(&state).unwrap();
	let cached = &mut disk["accepted"]["statement"];
	let mut statement: Statement = serde_json::from_str(cached.as_str().unwrap()).unwrap();
	statement.rollout.revision = 1;
	*cached = serde_json::Value::String(serde_json::to_string(&statement).unwrap());
	let mut restored: RolloutState = serde_json::from_value(disk).unwrap();
	let before = restored.clone();
	assert!(matches!(
		restored.accept(track, &release, &running, 10),
		Err(CodePushError::BadSignature(_))
	));
	assert_eq!(restored, before);
}

#[test]
fn renewal_requires_the_cached_signer_and_track_to_remain_trusted() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let track = track(&keys);
	let release = offer(1);
	let mut state = RolloutState::default();
	accept(&mut state, track, &release, policy(1));

	let new_key = ReleaseSigningKey::from_seed(&[8; 32]);
	let rotated = TrustedKeys::new([new_key.public_key()]).unwrap();
	let mut next = offer(2);
	next.signature = Some(new_key.sign(&next.manifest));
	let renewal = policy(2).sign(&next.manifest, &new_key).unwrap();
	let mut restored = restart(&state);
	assert!(matches!(
		restored.accept(
			Track {
				keys: &rotated,
				..track
			},
			&next,
			&renewal,
			10
		),
		Err(CodePushError::UntrustedKey(_))
	));
	assert_eq!(restored, state);

	let other = Track {
		channel: "ios-direct-2.0.0-a",
		..track
	};
	next.manifest.channel = other.channel.into();
	next.signature = Some(key().sign(&next.manifest));
	let renewal = policy(2).sign(&next.manifest, &key()).unwrap();
	assert!(restored.accept(other, &next, &renewal, 10).is_err());
	assert_eq!(restored, state);
}

#[test]
fn replay_equivocation_and_expiry_never_replace_the_high_water_mark() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let track = track(&keys);
	let release = offer(1);
	let mut state = RolloutState::default();
	accept(&mut state, track, &release, policy(3));
	let mut restored = restart(&state);
	for stale in [
		policy(2),
		policy(3),
		Rollout {
			status: Status::Paused,
			..policy(3)
		},
	] {
		let signed = stale.sign(&release.manifest, &key()).unwrap();
		assert!(restored.accept(track, &release, &signed, 10).is_err());
	}
	let next = offer(2);

	let same = policy(3).sign(&next.manifest, &key()).unwrap();
	assert!(restored.accept(track, &next, &same, 10).is_err());
	let expired = policy(4).sign(&next.manifest, &key()).unwrap();
	assert!(restored.accept(track, &next, &expired, 100).is_err());
	let current = version(0);
	let mut host = host(&current);
	host.now = 100;
	assert!(restored.decide(track, &release, &host).is_err());

	assert_eq!(state, restored);
	let renewal = Rollout {
		expires_unix: 200,
		..policy(4)
	}
	.sign(&next.manifest, &key())
	.unwrap();
	restored.accept(track, &next, &renewal, host.now).unwrap();
	assert!(restored.decide(track, &next, &host).is_ok());
}

#[test]
fn invalid_policies_fail_even_when_signed_by_a_trusted_key() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let release = offer(1);
	let security = |minimum_bundle, deadline_unix| Rollout {
		requirement: Requirement::Security {
			minimum_bundle,
			minimum_native: None,
			deadline_unix,
		},
		..policy(1)
	};
	for bad in [
		policy(0),
		Rollout {
			basis_points: 10_001,
			..policy(1)
		},
		security(None, 50),
		security(Some(version(2)), 50),
		security(Some(version(1)), 100),
	] {
		assert!(bad.clone().sign(&release.manifest, &key()).is_err());
		let mut signed = policy(1).sign(&release.manifest, &key()).unwrap();
		let mut statement: Statement = serde_json::from_str(&signed.statement).unwrap();
		statement.rollout = bad;
		signed.statement = serde_json::to_string(&statement).unwrap();
		signed.signature =
			hex::encode(key().sign_message(&signed_message(&signed.statement).unwrap()));
		assert!(
			RolloutState::default()
				.accept(track(&keys), &release, &signed, 10)
				.is_err()
		);
	}
}

#[test]
fn coverage_has_stable_exclusive_boundaries_and_pause_requires_signed_resume() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let track = track(&keys);
	let release = offer(1);
	let current = version(0);
	let mut host = host(&current);
	let mut state = RolloutState::default();
	assert_eq!(track.bucket(host.installation), 3347);
	for (revision, basis_points, expected) in [
		(1, 0, Action::Defer),
		(2, 3347, Action::Defer),
		(3, 3348, Action::StageSilently),
		(4, 10_000, Action::StageSilently),
	] {
		accept(
			&mut state,
			track,
			&release,
			Rollout {
				basis_points,
				..policy(revision)
			},
		);
		assert_eq!(
			state.decide(track, &release, &host).unwrap().action,
			expected
		);
	}

	let hash = release.manifest.bundle_hash();
	host.staged_hash = Some(&hash);
	accept(
		&mut state,
		track,
		&release,
		Rollout {
			status: Status::Paused,
			..policy(5)
		},
	);
	assert_eq!(
		restart(&state)
			.decide(track, &release, &host)
			.unwrap()
			.action,
		Action::Defer
	);
	accept(&mut state, track, &release, policy(6));
	assert_eq!(
		state.decide(track, &release, &host).unwrap().action,
		Action::Activate
	);
}

#[test]
fn withdrawal_and_roll_forward_preserve_the_confirmed_floor() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let track = track(&keys);
	let mut state = RolloutState::default();
	let current = version(0);
	let floor = version(2);
	let mut host = Host {
		floor: &floor,
		..host(&current)
	};
	let bad = offer(3);
	let hash = bad.manifest.bundle_hash();

	host.staged_hash = Some(&hash);
	accept(
		&mut state,
		track,
		&bad,
		Rollout {
			status: Status::Withdrawn,
			..policy(1)
		},
	);
	assert_eq!(
		state.decide(track, &bad, &host).unwrap().action,
		Action::WithdrawStaged
	);

	for patch in [1, 2] {
		let old = offer(patch);
		accept(&mut state, track, &old, policy(patch + 1));
		let hash = old.manifest.bundle_hash();
		let mut host = Host {
			staged_hash: Some(&hash),
			..host
		};
		assert_eq!(
			state.decide(track, &old, &host).unwrap().action,
			Action::WithdrawStaged
		);
		host.staged_hash = None;
		assert_eq!(
			state.decide(track, &old, &host).unwrap().action,
			Action::Defer
		);
	}

	let fixed = offer(4);
	accept(&mut state, track, &fixed, policy(4));
	let hash = bad.manifest.bundle_hash();
	host.staged_hash = Some(&hash);
	assert_eq!(
		state.decide(track, &fixed, &host).unwrap().action,
		Action::WithdrawStaged
	);
	let hash = fixed.manifest.bundle_hash();
	host.staged_hash = Some(&hash);
	assert_eq!(
		state.decide(track, &fixed, &host).unwrap().action,
		Action::Activate
	);
}

#[test]
fn optional_stages_during_work_but_never_interrupts_or_repeats_a_prompt() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let track = track(&keys);
	let release = offer(1);
	let current = version(0);
	let mut host = host(&current);
	let mut state = RolloutState::default();
	accept(&mut state, track, &release, policy(1));
	host.work = Work::Unsaved;

	assert_eq!(
		state.decide(track, &release, &host).unwrap(),
		Decision {
			action: Action::StageSilently,
			urgency: Urgency::Optional,
			prompt: false,
		}
	);
	let hash = release.manifest.bundle_hash();
	host.staged_hash = Some(&hash);
	let save = state.decide(track, &release, &host).unwrap();
	assert_eq!(save.action, Action::SaveOrRecover);
	assert!(save.prompt);
	state.snooze_until(30);
	let mut state = restart(&state);

	accept(&mut state, track, &release, policy(2));
	host.work = Work::SafePoint;
	assert_eq!(
		state.decide(track, &release, &host).unwrap().action,
		Action::Defer
	);
	host.now = 30;
	assert_eq!(
		state.decide(track, &release, &host).unwrap(),
		Decision {
			prompt: false,
			..save
		}
	);
	host.work = Work::SavedOrRecovered;
	host.connectivity = Connectivity::Offline;
	assert_eq!(
		state.decide(track, &release, &host).unwrap().action,
		Action::Activate
	);
	host.work = Work::Running;
	assert_eq!(
		state.decide(track, &release, &host).unwrap().action,
		Action::Defer
	);
}

#[test]
fn deadline_ends_grace_and_snooze_but_never_interrupts_a_transaction() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let track = track(&keys);
	let release = offer(2);
	let current = version(0);
	let mut host = host(&current);
	let hash = release.manifest.bundle_hash();
	host.staged_hash = Some(&hash);
	let mut state = RolloutState::default();

	accept(
		&mut state,
		track,
		&release,
		Rollout {
			requirement: Requirement::Security {
				minimum_bundle: Some(version(1)),
				minimum_native: None,
				deadline_unix: 50,
			},
			..policy(1)
		},
	);
	state.snooze_until(99);
	host.now = 49;
	assert_eq!(
		state.decide(track, &release, &host).unwrap(),
		Decision {
			action: Action::Defer,
			urgency: Urgency::Grace { deadline_unix: 50 },
			prompt: false,
		}
	);
	host.now = 50;
	host.work = Work::InFlight;
	let due = state.decide(track, &release, &host).unwrap();
	assert_eq!(due.urgency, Urgency::RestrictNewSensitiveOperations);

	assert_eq!(due.action, Action::Defer);
	assert!(!due.prompt);
	let mut state = restart(&state);
	host.work = Work::SafePoint;
	assert_eq!(
		state.decide(track, &release, &host).unwrap().action,
		Action::SaveOrRecover
	);
	host.work = Work::SavedOrRecovered;
	assert_eq!(
		state.decide(track, &release, &host).unwrap().action,
		Action::Activate
	);
	let supported = version(1);
	host.active = &supported;
	assert_eq!(
		state.decide(track, &release, &host).unwrap().urgency,
		Urgency::Optional
	);
}

#[test]
fn offline_and_unavailable_store_keep_recovery_open_until_an_upgrade_is_safe() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let track = track(&keys);
	let release = offer(1);
	let current = version(0);
	let mut host = host(&current);
	let mut state = RolloutState::default();
	host.connectivity = Connectivity::Offline;
	accept(&mut state, track, &release, policy(1));

	assert_eq!(
		state.decide(track, &release, &host).unwrap().action,
		Action::Recovery
	);
	let hash = release.manifest.bundle_hash();
	host.staged_hash = Some(&hash);
	let required = ReleaseVersion {
		build: 2,
		..current.clone()
	};
	accept(
		&mut state,
		track,
		&release,
		Rollout {
			requirement: Requirement::Security {
				minimum_native: Some(required.clone()),
				minimum_bundle: Some(version(1)),
				deadline_unix: 10,
			},
			..policy(2)
		},
	);

	for connection in [Connectivity::Offline, Connectivity::Online] {
		host.connectivity = connection;
		assert_eq!(
			state.decide(track, &release, &host).unwrap(),
			Decision {
				action: Action::Recovery,
				urgency: Urgency::RestrictNewSensitiveOperations,
				prompt: false,
			}
		);
	}

	host.connectivity = Connectivity::StoreAvailable;
	host.work = Work::InFlight;
	assert_eq!(
		state.decide(track, &release, &host).unwrap().action,
		Action::Defer
	);
	host.work = Work::SavedOrRecovered;
	let upgrade = state.decide(track, &release, &host).unwrap();
	assert_eq!(upgrade.action, Action::UpgradeViaStore);
	assert!(upgrade.prompt);
	assert!(
		!restart(&state)
			.decide(track, &release, &host)
			.unwrap()
			.prompt
	);

	host.native = &required;
	assert_eq!(
		state.decide(track, &release, &host).unwrap().action,
		Action::Activate
	);
}

#[test]
fn a_deadline_never_restricts_or_activates_outside_the_running_cohort() {
	let keys = TrustedKeys::new([key().public_key()]).unwrap();
	let track = track(&keys);
	let release = offer(1);
	let hash = release.manifest.bundle_hash();
	let current = version(0);
	let host = Host {
		staged_hash: Some(&hash),
		..host(&current)
	};
	let mut state = RolloutState::default();

	for (revision, basis_points, status) in [(1, 0, Status::Running), (2, 10_000, Status::Paused)] {
		accept(
			&mut state,
			track,
			&release,
			Rollout {
				basis_points,
				status,
				requirement: Requirement::Security {
					minimum_bundle: Some(version(1)),
					minimum_native: None,
					deadline_unix: 10,
				},
				..policy(revision)
			},
		);
		assert_eq!(
			state.decide(track, &release, &host).unwrap(),
			Decision {
				action: Action::Defer,
				urgency: Urgency::Optional,
				prompt: false,
			}
		);
	}
}
