#![cfg(test)]

use super::*;
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::{token, Address, Env};

const CONTRIBUTION: i128 = 100;
const INTERVAL: u64 = 7 * 24 * 60 * 60; // one week

struct Fixture {
    env: Env,
    client: OrbitArisanClient<'static>,
    token: token::Client<'static>,
    token_address: Address,
    organizer: Address,
    members: [Address; 3],
}

fn setup() -> Fixture {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_700_000_000);

    let organizer = Address::generate(&env);
    let members = [
        organizer.clone(),
        Address::generate(&env),
        Address::generate(&env),
    ];

    let sac = env.register_stellar_asset_contract_v2(organizer.clone());
    let token_address = sac.address();
    let token_client = token::Client::new(&env, &token_address);
    let token_admin = token::StellarAssetClient::new(&env, &token_address);
    for member in &members {
        token_admin.mint(member, &1_000);
    }

    let contract_id = env.register(OrbitArisan, ());
    let client = OrbitArisanClient::new(&env, &contract_id);

    Fixture {
        env,
        client,
        token: token_client,
        token_address,
        organizer,
        members,
    }
}

fn started_circle(f: &Fixture) -> u64 {
    let id = f
        .client
        .create_circle(&f.organizer, &f.token_address, &CONTRIBUTION, &3, &INTERVAL);
    f.client.join(&id, &f.members[1]);
    f.client.join(&id, &f.members[2]);
    f.client.start_circle(&id, &f.organizer);
    id
}

#[test]
fn full_rotation_pays_every_member_once() {
    let f = setup();
    let id = started_circle(&f);

    for round in 0..3 {
        assert_eq!(f.client.next_recipient(&id), Some(f.members[round].clone()));
        for member in &f.members {
            f.client.contribute(&id, member);
        }
        let recipient = f.client.payout_round(&id);
        assert_eq!(recipient, f.members[round]);
        // Paid 100 in each of the rounds so far, received one 300 pot:
        // after their own round the balance is 1_000 - 100*(round+1) + 300.
        let expected = 1_000 - CONTRIBUTION * (round as i128 + 1) + 300;
        assert_eq!(f.token.balance(&f.members[round]), expected);
    }

    let circle = f.client.get_circle(&id);
    assert_eq!(circle.status, CircleStatus::Completed);
    assert_eq!(circle.total_contributed, 900);
    assert_eq!(circle.total_paid_out, 900);
    // Everyone contributed 300 and received 300: balances restored.
    for member in &f.members {
        assert_eq!(f.token.balance(member), 1_000);
        let stats = f.client.get_member_stats(&id, member);
        assert_eq!(stats.rounds_paid, 3);
        assert_eq!(stats.rounds_missed, 0);
        assert!(stats.received_pot);
    }
}

#[test]
fn payout_blocked_until_everyone_pays_or_deadline_passes() {
    let f = setup();
    let id = started_circle(&f);
    f.client.contribute(&id, &f.members[0]);
    f.client.contribute(&id, &f.members[1]);

    // Third member has not paid and the deadline has not passed.
    assert_eq!(
        f.client.try_payout_round(&id),
        Err(Ok(Error::RoundNotReady))
    );

    // After the deadline the round pays out what was collected and the
    // non-payer is recorded as having missed the round.
    f.env.ledger().set_timestamp(1_700_000_000 + INTERVAL + 1);
    let recipient = f.client.payout_round(&id);
    assert_eq!(recipient, f.members[0]);
    assert_eq!(f.token.balance(&f.members[0]), 1_000 - 100 + 200);
    let stats = f.client.get_member_stats(&id, &f.members[2]);
    assert_eq!(stats.rounds_missed, 1);
    assert_eq!(stats.rounds_paid, 0);
}

#[test]
fn late_payment_is_recorded() {
    let f = setup();
    let id = started_circle(&f);
    f.env.ledger().set_timestamp(1_700_000_000 + INTERVAL + 10);
    f.client.contribute(&id, &f.members[1]);
    let record = f
        .client
        .get_contribution(&id, &0, &f.members[1])
        .expect("contribution recorded");
    assert!(record.late);
    assert_eq!(record.amount, CONTRIBUTION);
    assert_eq!(f.client.get_member_stats(&id, &f.members[1]).rounds_late, 1);
}

#[test]
fn double_payment_and_non_member_rejected() {
    let f = setup();
    let id = started_circle(&f);
    f.client.contribute(&id, &f.members[0]);
    assert_eq!(
        f.client.try_contribute(&id, &f.members[0]),
        Err(Ok(Error::AlreadyPaidThisRound))
    );
    let outsider = Address::generate(&f.env);
    assert_eq!(
        f.client.try_contribute(&id, &outsider),
        Err(Ok(Error::NotMember))
    );
}

#[test]
fn membership_rules_enforced() {
    let f = setup();
    let id = f
        .client
        .create_circle(&f.organizer, &f.token_address, &CONTRIBUTION, &2, &INTERVAL);
    // Organizer is already a member.
    assert_eq!(
        f.client.try_join(&id, &f.organizer),
        Err(Ok(Error::AlreadyMember))
    );
    f.client.join(&id, &f.members[1]);
    // Circle is now full.
    assert_eq!(
        f.client.try_join(&id, &f.members[2]),
        Err(Ok(Error::CircleFull))
    );
    // Only the organizer can start.
    assert_eq!(
        f.client.try_start_circle(&id, &f.members[1]),
        Err(Ok(Error::NotOrganizer))
    );
    f.client.start_circle(&id, &f.organizer);
    // Membership is frozen once active.
    assert_eq!(
        f.client.try_join(&id, &f.members[2]),
        Err(Ok(Error::CircleNotOpen))
    );
    // An active circle cannot be cancelled to pull escrowed funds back.
    assert_eq!(
        f.client.try_cancel_circle(&id, &f.organizer),
        Err(Ok(Error::CircleNotOpen))
    );
}

#[test]
fn invalid_circle_parameters_rejected() {
    let f = setup();
    assert_eq!(
        f.client
            .try_create_circle(&f.organizer, &f.token_address, &0, &3, &INTERVAL),
        Err(Ok(Error::InvalidContribution))
    );
    assert_eq!(
        f.client
            .try_create_circle(&f.organizer, &f.token_address, &CONTRIBUTION, &1, &INTERVAL),
        Err(Ok(Error::InvalidMemberCount))
    );
    assert_eq!(
        f.client
            .try_create_circle(&f.organizer, &f.token_address, &CONTRIBUTION, &3, &0),
        Err(Ok(Error::InvalidInterval))
    );
    assert_eq!(f.client.circle_count(), 0);
}

#[test]
fn oversized_parameters_rejected() {
    // Regression: unbounded interval/contribution could overflow deadline
    // and accounting arithmetic and lock escrowed funds.
    let f = setup();
    assert_eq!(
        f.client.try_create_circle(
            &f.organizer,
            &f.token_address,
            &(MAX_CONTRIBUTION + 1),
            &3,
            &INTERVAL
        ),
        Err(Ok(Error::InvalidContribution))
    );
    assert_eq!(
        f.client.try_create_circle(
            &f.organizer,
            &f.token_address,
            &CONTRIBUTION,
            &3,
            &(MAX_ROUND_INTERVAL_SECS + 1)
        ),
        Err(Ok(Error::InvalidInterval))
    );
    // Boundary values are accepted.
    f.client.create_circle(
        &f.organizer,
        &f.token_address,
        &MAX_CONTRIBUTION,
        &3,
        &MAX_ROUND_INTERVAL_SECS,
    );
    assert_eq!(f.client.circle_count(), 1);
}

#[test]
fn empty_pot_does_not_mark_received_pot() {
    // Regression: a deadline payout with zero collected must not mark the
    // recipient as having received a pot in the reputation record.
    let f = setup();
    let id = started_circle(&f);
    f.env.ledger().set_timestamp(1_700_000_000 + INTERVAL + 1);
    let recipient = f.client.payout_round(&id);
    assert_eq!(recipient, f.members[0]);
    assert_eq!(f.token.balance(&f.members[0]), 1_000);
    let stats = f.client.get_member_stats(&id, &f.members[0]);
    assert!(!stats.received_pot);
    assert_eq!(stats.rounds_missed, 1);
    let circle = f.client.get_circle(&id);
    assert_eq!(circle.total_paid_out, 0);
    assert_eq!(circle.current_round, 1);
}
