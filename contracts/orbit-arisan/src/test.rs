#![cfg(test)]

use super::*;
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, token, Address, Env, MuxedAddress,
};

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

/// Minimal SEP-41-shaped token for payout-failure tests. Transfers *to* a
/// blocked address fail with a typed error, simulating a stablecoin
/// recipient without a trustline or a frozen account. Only the functions
/// OrbitArisan and these tests call are implemented.
#[derive(Clone)]
#[contracttype]
enum MockKey {
    Balance(Address),
    Blocked(Address),
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum MockError {
    BlockedRecipient = 1,
    InsufficientBalance = 2,
}

#[contract]
pub struct MockToken;

#[contractimpl]
impl MockToken {
    pub fn mint(env: Env, to: Address, amount: i128) {
        let bal = Self::balance(env.clone(), to.clone());
        env.storage()
            .persistent()
            .set(&MockKey::Balance(to), &(bal + amount));
    }

    pub fn set_blocked(env: Env, who: Address, blocked: bool) {
        env.storage()
            .persistent()
            .set(&MockKey::Blocked(who), &blocked);
    }

    pub fn balance(env: Env, id: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&MockKey::Balance(id))
            .unwrap_or(0)
    }

    pub fn transfer(
        env: Env,
        from: Address,
        to: MuxedAddress,
        amount: i128,
    ) -> Result<(), MockError> {
        let to = to.address();
        let blocked: bool = env
            .storage()
            .persistent()
            .get(&MockKey::Blocked(to.clone()))
            .unwrap_or(false);
        if blocked {
            return Err(MockError::BlockedRecipient);
        }
        let from_bal = Self::balance(env.clone(), from.clone());
        if from_bal < amount {
            return Err(MockError::InsufficientBalance);
        }
        let to_bal = Self::balance(env.clone(), to.clone());
        env.storage()
            .persistent()
            .set(&MockKey::Balance(from), &(from_bal - amount));
        env.storage()
            .persistent()
            .set(&MockKey::Balance(to), &(to_bal + amount));
        Ok(())
    }
}

struct MockFixture {
    client: OrbitArisanClient<'static>,
    contract_id: Address,
    token: MockTokenClient<'static>,
    token_address: Address,
    organizer: Address,
    members: [Address; 3],
}

fn setup_mock() -> MockFixture {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_700_000_000);

    let organizer = Address::generate(&env);
    let members = [
        organizer.clone(),
        Address::generate(&env),
        Address::generate(&env),
    ];
    let token_address = env.register(MockToken, ());
    let token_client = MockTokenClient::new(&env, &token_address);
    for member in &members {
        token_client.mint(member, &1_000);
    }
    let contract_id = env.register(OrbitArisan, ());
    let client = OrbitArisanClient::new(&env, &contract_id);
    MockFixture {
        client,
        contract_id,
        token: token_client,
        token_address,
        organizer,
        members,
    }
}

fn started_mock_circle(f: &MockFixture) -> u64 {
    let id = f
        .client
        .create_circle(&f.organizer, &f.token_address, &CONTRIBUTION, &0, &3, &INTERVAL);
    f.client.join(&id, &f.members[1]);
    f.client.join(&id, &f.members[2]);
    f.client.start_circle(&id, &f.organizer);
    id
}

fn contribute_all_mock(f: &MockFixture, id: u64) {
    for member in &f.members {
        f.client.contribute(&id, member);
    }
}

fn started_circle_deposit(f: &Fixture, deposit: i128) -> u64 {
    let id = f.client.create_circle(
        &f.organizer,
        &f.token_address,
        &CONTRIBUTION,
        &deposit,
        &3,
        &INTERVAL,
    );
    f.client.join(&id, &f.members[1]);
    f.client.join(&id, &f.members[2]);
    f.client.start_circle(&id, &f.organizer);
    id
}

fn started_circle(f: &Fixture) -> u64 {
    let id = f
        .client
        .create_circle(&f.organizer, &f.token_address, &CONTRIBUTION, &0, &3, &INTERVAL);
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
        .create_circle(&f.organizer, &f.token_address, &CONTRIBUTION, &0, &2, &INTERVAL);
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
            .try_create_circle(&f.organizer, &f.token_address, &0, &0, &3, &INTERVAL),
        Err(Ok(Error::InvalidContribution))
    );
    assert_eq!(
        f.client
            .try_create_circle(&f.organizer, &f.token_address, &CONTRIBUTION, &0, &1, &INTERVAL),
        Err(Ok(Error::InvalidMemberCount))
    );
    assert_eq!(
        f.client
            .try_create_circle(&f.organizer, &f.token_address, &CONTRIBUTION, &0, &3, &0),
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
            &0,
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
            &0,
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
        &0,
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

#[test]
fn failing_payout_becomes_pending_round_advances_then_claims() {
    // v3 regression: a payout transfer that cannot land (blocked
    // recipient) must not revert payout_round or lock the round. The pot
    // becomes a pending payout for exactly that recipient, later rounds
    // proceed, and the recipient claims once they can receive.
    let f = setup_mock();
    let id = started_mock_circle(&f);

    // Organizer (round-0 recipient) cannot receive.
    f.token.set_blocked(&f.members[0], &true);
    contribute_all_mock(&f, id);
    let recipient = f.client.payout_round(&id);
    assert_eq!(recipient, f.members[0]);

    // Round advanced, pot escrowed as pending, nothing marked paid out.
    let circle = f.client.get_circle(&id);
    assert_eq!(circle.current_round, 1);
    assert_eq!(circle.status, CircleStatus::Active);
    assert_eq!(circle.total_contributed, 300);
    assert_eq!(circle.total_paid_out, 0);
    assert_eq!(circle.total_pending_payouts, 300);
    assert_eq!(circle.round_collected, 0);
    assert_eq!(f.client.get_pending_payout(&id, &f.members[0]), 300);
    assert_eq!(f.token.balance(&f.members[0]), 900);
    assert_eq!(f.token.balance(&f.contract_id), 300);
    assert!(!f.client.get_member_stats(&id, &f.members[0]).received_pot);

    // Claiming while still blocked fails with a typed error and the
    // pending amount survives untouched.
    assert_eq!(
        f.client.try_claim_payout(&id, &f.members[0]),
        Err(Ok(Error::PayoutTransferFailed))
    );
    assert_eq!(f.client.get_pending_payout(&id, &f.members[0]), 300);
    assert_eq!(f.token.balance(&f.members[0]), 900);
    assert_eq!(f.client.get_circle(&id).total_paid_out, 0);

    // Nobody else can take it: members without a pending payout are
    // rejected, and there is no destination argument to redirect funds.
    assert_eq!(
        f.client.try_claim_payout(&id, &f.members[1]),
        Err(Ok(Error::NoPendingPayout))
    );

    // Round 1 proceeds normally while the pending pot sits in escrow.
    contribute_all_mock(&f, id);
    let recipient = f.client.payout_round(&id);
    assert_eq!(recipient, f.members[1]);
    assert_eq!(f.token.balance(&f.members[1]), 1_100);
    assert_eq!(f.client.get_pending_payout(&id, &f.members[1]), 0);
    let circle = f.client.get_circle(&id);
    assert_eq!(circle.total_contributed, 600);
    assert_eq!(circle.total_paid_out, 300);
    assert_eq!(circle.total_pending_payouts, 300);
    // Invariant: contributed == paid out + pending + current round.
    assert_eq!(
        circle.total_contributed,
        circle.total_paid_out + circle.total_pending_payouts + circle.round_collected
    );
    assert_eq!(f.token.balance(&f.contract_id), 300);

    // Recipient can receive again: claim pays exactly the pending pot.
    f.token.set_blocked(&f.members[0], &false);
    assert_eq!(f.client.claim_payout(&id, &f.members[0]), 300);
    assert_eq!(f.token.balance(&f.members[0]), 1_100);
    assert_eq!(f.client.get_pending_payout(&id, &f.members[0]), 0);
    assert!(f.client.get_member_stats(&id, &f.members[0]).received_pot);
    let circle = f.client.get_circle(&id);
    assert_eq!(circle.total_paid_out, 600);
    assert_eq!(circle.total_pending_payouts, 0);
    assert_eq!(f.token.balance(&f.contract_id), 0);

    // Double claim is rejected.
    assert_eq!(
        f.client.try_claim_payout(&id, &f.members[0]),
        Err(Ok(Error::NoPendingPayout))
    );

    // Final round completes the circle with exact totals.
    contribute_all_mock(&f, id);
    f.client.payout_round(&id);
    let circle = f.client.get_circle(&id);
    assert_eq!(circle.status, CircleStatus::Completed);
    assert_eq!(circle.total_contributed, 900);
    assert_eq!(circle.total_paid_out, 900);
    assert_eq!(circle.total_pending_payouts, 0);
    for member in &f.members {
        assert_eq!(f.token.balance(member), 1_000);
    }
    assert_eq!(f.token.balance(&f.contract_id), 0);
}

#[test]
fn pending_payout_claimable_after_circle_completed() {
    // The last round's recipient being blocked must not strand the pot:
    // the circle completes with the pot pending, claimable afterwards.
    let f = setup_mock();
    let id = started_mock_circle(&f);
    f.token.set_blocked(&f.members[2], &true);

    for _ in 0..3 {
        contribute_all_mock(&f, id);
        f.client.payout_round(&id);
    }
    let circle = f.client.get_circle(&id);
    assert_eq!(circle.status, CircleStatus::Completed);
    assert_eq!(circle.current_round, 3);
    assert_eq!(circle.total_contributed, 900);
    assert_eq!(circle.total_paid_out, 600);
    assert_eq!(circle.total_pending_payouts, 300);
    assert_eq!(f.client.get_pending_payout(&id, &f.members[2]), 300);
    assert!(!f.client.get_member_stats(&id, &f.members[2]).received_pot);

    assert_eq!(
        f.client.try_claim_payout(&id, &f.members[2]),
        Err(Ok(Error::PayoutTransferFailed))
    );
    f.token.set_blocked(&f.members[2], &false);
    assert_eq!(f.client.claim_payout(&id, &f.members[2]), 300);
    assert_eq!(f.token.balance(&f.members[2]), 1_000);
    let circle = f.client.get_circle(&id);
    assert_eq!(circle.total_paid_out, 900);
    assert_eq!(circle.total_pending_payouts, 0);
    assert_eq!(f.token.balance(&f.contract_id), 0);
}

#[test]
fn claim_without_pending_or_circle_rejected() {
    let f = setup_mock();
    let id = started_mock_circle(&f);
    assert_eq!(f.client.get_pending_payout(&id, &f.members[0]), 0);
    assert_eq!(
        f.client.try_claim_payout(&id, &f.members[0]),
        Err(Ok(Error::NoPendingPayout))
    );
    assert_eq!(
        f.client.try_claim_payout(&999, &f.members[0]),
        Err(Ok(Error::CircleNotFound))
    );
    assert_eq!(f.client.get_pending_payout(&999, &f.members[0]), 0);
}

#[test]
fn claim_requires_recipient_auth() {
    // Without mocked auths, claim_payout must fail at require_auth before
    // any state check: only the recipient can pull their pending pot.
    let env = Env::default();
    let contract_id = env.register(OrbitArisan, ());
    let client = OrbitArisanClient::new(&env, &contract_id);
    let someone = Address::generate(&env);
    let result = client.try_claim_payout(&0, &someone);
    assert!(result.is_err());
    assert_ne!(result, Err(Ok(Error::NoPendingPayout)));
}

#[test]
fn never_payer_last_member_deposit_makes_everyone_whole() {
    // Hermes review regression: last member never contributes. With a
    // (n-1)*contribution deposit the pots stay whole and, after deposit
    // refunds, nobody profits from defaulting.
    let f = setup();
    let id = started_circle_deposit(&f, 200);
    for round in 0..3 {
        f.client.contribute(&id, &f.members[0]);
        f.client.contribute(&id, &f.members[1]);
        f.env
            .ledger()
            .set_timestamp(1_700_000_000 + INTERVAL * (round as u64 + 1) + 1);
        f.client.payout_round(&id);
    }
    let circle = f.client.get_circle(&id);
    assert_eq!(circle.status, CircleStatus::Completed);
    // Pots: 300, 300, 200 (third round deposit exhausted).
    assert_eq!(circle.total_paid_out, 800);
    let stats = f.client.get_member_stats(&id, &f.members[2]);
    assert_eq!(stats.rounds_paid, 0);
    assert_eq!(stats.rounds_missed, 3);
    assert_eq!(stats.deposit_drawn, 200);
    assert_eq!(stats.uncovered_amount, 100);
    // Honest members reclaim their full deposits; defaulter has none left.
    assert_eq!(f.client.claim_deposit(&id, &f.members[0]), 200);
    assert_eq!(f.client.claim_deposit(&id, &f.members[1]), 200);
    assert_eq!(
        f.client.try_claim_deposit(&id, &f.members[2]),
        Err(Ok(Error::NoDeposit))
    );
    for member in &f.members {
        assert_eq!(f.token.balance(member), 1_000);
    }
    assert_eq!(f.client.get_circle(&id).total_deposits_held, 0);
}

#[test]
fn organizer_defaults_after_first_pot_deposit_covers() {
    let f = setup();
    let id = started_circle_deposit(&f, 200);
    // Round 0: everyone pays, organizer takes the 300 pot.
    for member in &f.members {
        f.client.contribute(&id, member);
    }
    f.client.payout_round(&id);
    assert_eq!(f.token.balance(&f.members[0]), 1_000);
    // Rounds 1-2: organizer never pays again; deposit fills both pots.
    for round in 1..3 {
        f.client.contribute(&id, &f.members[1]);
        f.client.contribute(&id, &f.members[2]);
        f.env
            .ledger()
            .set_timestamp(1_700_000_000 + INTERVAL * (round as u64 + 1) + 1);
        f.client.payout_round(&id);
    }
    assert_eq!(f.client.claim_deposit(&id, &f.members[1]), 200);
    assert_eq!(f.client.claim_deposit(&id, &f.members[2]), 200);
    for member in &f.members {
        assert_eq!(f.token.balance(member), 1_000);
    }
}

#[test]
fn small_deposit_exhausted_pot_withheld_split_paid_up() {
    // Deposit covers only one miss. The defaulter's pot is withheld and
    // split among paid-up members; honest members end whole.
    let f = setup();
    let id = started_circle_deposit(&f, 100);
    for round in 0..3 {
        f.client.contribute(&id, &f.members[0]);
        f.client.contribute(&id, &f.members[1]);
        f.env
            .ledger()
            .set_timestamp(1_700_000_000 + INTERVAL * (round as u64 + 1) + 1);
        f.client.payout_round(&id);
    }
    let stats = f.client.get_member_stats(&id, &f.members[2]);
    assert!(stats.pot_withheld);
    assert!(stats.received_pot); // remainder after withholding
    assert_eq!(stats.uncovered_amount, 200);
    assert_eq!(f.client.claim_deposit(&id, &f.members[0]), 100);
    assert_eq!(f.client.claim_deposit(&id, &f.members[1]), 100);
    assert_eq!(f.token.balance(&f.members[0]), 1_000);
    assert_eq!(f.token.balance(&f.members[1]), 1_000);
    assert_eq!(f.token.balance(&f.members[2]), 1_000);
}

#[test]
fn deposit_refund_rules_and_cancel() {
    let f = setup();
    let id = f.client.create_circle(
        &f.organizer,
        &f.token_address,
        &CONTRIBUTION,
        &200,
        &3,
        &INTERVAL,
    );
    f.client.join(&id, &f.members[1]);
    // Not refundable while open/active.
    assert_eq!(
        f.client.try_claim_deposit(&id, &f.members[1]),
        Err(Ok(Error::DepositNotRefundable))
    );
    f.client.cancel_circle(&id, &f.organizer);
    assert_eq!(f.client.claim_deposit(&id, &f.organizer), 200);
    assert_eq!(f.client.claim_deposit(&id, &f.members[1]), 200);
    assert_eq!(
        f.client.try_claim_deposit(&id, &f.organizer),
        Err(Ok(Error::NoDeposit))
    );
    assert_eq!(f.token.balance(&f.organizer), 1_000);
    assert_eq!(f.token.balance(&f.members[1]), 1_000);
}

#[test]
fn invalid_deposit_rejected() {
    let f = setup();
    // Above (max_members - 1) * contribution.
    assert_eq!(
        f.client.try_create_circle(
            &f.organizer,
            &f.token_address,
            &CONTRIBUTION,
            &201,
            &3,
            &INTERVAL
        ),
        Err(Ok(Error::InvalidDeposit))
    );
    assert_eq!(
        f.client.try_create_circle(
            &f.organizer,
            &f.token_address,
            &CONTRIBUTION,
            &-1,
            &3,
            &INTERVAL
        ),
        Err(Ok(Error::InvalidDeposit))
    );
    assert_eq!(f.client.circle_count(), 0);
}
