#![no_std]
//! OrbitArisan — rotating savings circles (arisan) escrowed by a Soroban contract.
//!
//! An organizer creates a circle with a fixed contribution, a member cap and a
//! round interval. Members join while the circle is open; once it starts, every
//! member contributes the fixed amount each round into this contract, and each
//! round the whole pot is released to the next member in rotation. The
//! organizer never holds the money: the contract escrows contributions and is
//! the only party that can release a pot, strictly in join order.
//!
//! Missed payments cannot lock a circle forever. A round can be paid out once
//! everyone has contributed, or once the round deadline has passed — in that
//! case the recipient receives whatever was collected and every non-payer is
//! recorded on-chain as having missed that round.
//!
//! Default is enforced with a deposit (v4). Every member escrows a
//! deposit at create/join. When a member misses a round deadline, the
//! contract draws the contribution from their deposit so the recipient's
//! pot stays whole. If a recipient's deposit ran out and they still owe
//! uncovered contributions, the shortfall they caused is withheld from their pot
//! and split among the paid-up members who bore it. Remaining deposit is refundable via
//! `claim_deposit` after completion or cancellation. A deposit of
//! `(members - 1) * contribution` fully covers a first recipient who then
//! defaults; a smaller deposit leaves the exposure the withhold rule
//! compensates, and the organizer chooses that trade-off at creation.
//!
//! A failing payout transfer cannot lock a circle either (v3). If the token
//! transfer to the round's recipient fails (e.g. a stablecoin recipient
//! without a trustline, or a frozen account), the round still advances and
//! the pot is recorded as a pending payout owed to exactly that recipient,
//! who can pull it later with `claim_payout` once they can receive. There
//! is still no way to withdraw escrowed funds to an arbitrary address:
//! a pending payout can only ever be claimed by, and paid to, its recipient.

use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, token, Address, Env,
    Vec,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[contracttype]
pub enum CircleStatus {
    Open = 0,
    Active = 1,
    Completed = 2,
    Cancelled = 3,
}

#[derive(Clone, Debug)]
#[contracttype]
pub struct Circle {
    pub id: u64,
    pub organizer: Address,
    /// Stellar Asset Contract (SAC) address of the contribution asset,
    /// e.g. the native XLM SAC.
    pub token: Address,
    /// Fixed contribution per member per round, in the asset's smallest unit
    /// (stroops for XLM).
    pub contribution: i128,
    /// Deposit escrowed by every member at create/join (v4); drawn on
    /// missed rounds, remainder refundable after completion/cancel.
    pub deposit_amount: i128,
    /// Deposits still held by the contract for this circle.
    pub total_deposits_held: i128,
    pub max_members: u32,
    pub round_interval_secs: u64,
    /// Members in payout rotation order. The organizer is member zero.
    pub members: Vec<Address>,
    /// Index into `members` of the next recipient; also the current round.
    pub current_round: u32,
    pub round_started_at: u64,
    /// Amount collected so far in the current round.
    pub round_collected: i128,
    pub round_paid_count: u32,
    pub total_contributed: i128,
    /// Pots actually transferred to recipients (directly in `payout_round`
    /// or later via `claim_payout`). A pot whose transfer failed is not
    /// counted here until it is claimed.
    pub total_paid_out: i128,
    /// Pots owed to recipients whose payout transfer failed and who have
    /// not claimed yet. Invariant at all times:
    /// `total_contributed == total_paid_out + total_pending_payouts
    ///     + round_collected`.
    pub total_pending_payouts: i128,
    pub status: CircleStatus,
}

#[derive(Clone, Debug)]
#[contracttype]
pub struct ContributionRecord {
    pub amount: i128,
    pub paid_at: u64,
    pub late: bool,
}

#[derive(Clone, Debug)]
#[contracttype]
pub struct MemberStats {
    pub rounds_paid: u32,
    pub rounds_late: u32,
    pub rounds_missed: u32,
    pub total_contributed: i128,
    pub received_pot: bool,
    /// Amount drawn from this member's deposit to cover missed rounds.
    pub deposit_drawn: i128,
    /// Missed contribution amount the deposit could not cover. While
    /// this is positive the member is not paid-up and their pot is
    /// withheld (split among paid-up members).
    pub uncovered_amount: i128,
    pub pot_withheld: bool,
}

#[derive(Clone)]
#[contracttype]
enum DataKey {
    CircleCount,
    Circle(u64),
    Contribution(u64, u32, Address),
    Stats(u64, Address),
    /// Pot owed to a recipient whose payout transfer failed (v3).
    PendingPayout(u64, Address),
    /// Remaining deposit balance of a member (v4).
    Deposit(u64, Address),
    /// Uncovered shortfall a debtor caused a specific round recipient.
    Debt(u64, Address, Address),
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    CircleNotFound = 1,
    InvalidContribution = 2,
    InvalidMemberCount = 3,
    InvalidInterval = 4,
    CircleNotOpen = 5,
    CircleNotActive = 6,
    CircleFull = 7,
    AlreadyMember = 8,
    NotMember = 9,
    NotOrganizer = 10,
    AlreadyPaidThisRound = 11,
    RoundNotReady = 12,
    TooFewMembers = 13,
    NoPendingPayout = 14,
    PayoutTransferFailed = 15,
    InvalidDeposit = 16,
    NoDeposit = 17,
    DepositNotRefundable = 18,
}

const MAX_MEMBERS_LIMIT: u32 = 50;
/// Upper bound on a round interval (366 days). Without it, a huge interval
/// could overflow `round_started_at + round_interval_secs` and panic every
/// later contribute/payout call, locking escrowed funds.
const MAX_ROUND_INTERVAL_SECS: u64 = 366 * 24 * 60 * 60;
/// Upper bound on a single contribution (10^18 smallest units; for XLM that
/// is 10^11 XLM in stroops, above total supply). With at most 50 members the
/// pot and running totals stay far from i128 overflow.
const MAX_CONTRIBUTION: i128 = 1_000_000_000_000_000_000;
/// Persistent-entry TTL management. Arisan circles run for months, so every
/// write extends the entry lifetime well past a monthly round; without this
/// an entry can be archived mid-circle and the escrow state becomes
/// unreachable until restored. ~17,280 ledgers/day at 5s close time.
const TTL_THRESHOLD_LEDGERS: u32 = 30 * 17_280;
const TTL_EXTEND_TO_LEDGERS: u32 = 90 * 17_280;

#[contractevent]
pub struct CircleCreated {
    #[topic]
    pub circle_id: u64,
    pub organizer: Address,
}

#[contractevent]
pub struct MemberJoined {
    #[topic]
    pub circle_id: u64,
    pub member: Address,
}

#[contractevent]
pub struct CircleStarted {
    #[topic]
    pub circle_id: u64,
    pub organizer: Address,
}

#[contractevent]
pub struct CircleCancelled {
    #[topic]
    pub circle_id: u64,
    pub organizer: Address,
}

#[contractevent]
pub struct ContributionPaid {
    #[topic]
    pub circle_id: u64,
    #[topic]
    pub round: u32,
    pub member: Address,
    pub amount: i128,
    pub late: bool,
}

#[contractevent]
pub struct RoundPaidOut {
    #[topic]
    pub circle_id: u64,
    #[topic]
    pub round: u32,
    pub recipient: Address,
    pub pot: i128,
}

/// The round advanced but the pot could not be transferred; it is now a
/// pending payout claimable by `recipient` via `claim_payout`.
#[contractevent]
pub struct PayoutPending {
    #[topic]
    pub circle_id: u64,
    #[topic]
    pub round: u32,
    pub recipient: Address,
    pub pot: i128,
}

#[contractevent]
pub struct DepositPaid {
    #[topic]
    pub circle_id: u64,
    pub member: Address,
    pub amount: i128,
}

#[contractevent]
pub struct DepositDrawn {
    #[topic]
    pub circle_id: u64,
    #[topic]
    pub round: u32,
    pub member: Address,
    pub amount: i128,
    pub uncovered: i128,
}

#[contractevent]
pub struct PotWithheld {
    #[topic]
    pub circle_id: u64,
    #[topic]
    pub round: u32,
    pub recipient: Address,
    pub pot: i128,
    pub split_recipients: u32,
}

#[contractevent]
pub struct DepositRefunded {
    #[topic]
    pub circle_id: u64,
    pub member: Address,
    pub amount: i128,
}

#[contractevent]
pub struct PayoutClaimed {
    #[topic]
    pub circle_id: u64,
    pub recipient: Address,
    pub amount: i128,
}

#[contract]
pub struct OrbitArisan;

#[contractimpl]
impl OrbitArisan {
    /// Create a circle. The organizer automatically becomes the first member
    /// and therefore the first recipient in the rotation.
    pub fn create_circle(
        env: Env,
        organizer: Address,
        token: Address,
        contribution: i128,
        deposit_amount: i128,
        max_members: u32,
        round_interval_secs: u64,
    ) -> Result<u64, Error> {
        organizer.require_auth();
        if contribution <= 0 || contribution > MAX_CONTRIBUTION {
            return Err(Error::InvalidContribution);
        }
        if !(2..=MAX_MEMBERS_LIMIT).contains(&max_members) {
            return Err(Error::InvalidMemberCount);
        }
        if round_interval_secs == 0 || round_interval_secs > MAX_ROUND_INTERVAL_SECS {
            return Err(Error::InvalidInterval);
        }
        // Deposit cap: (max_members - 1) contributions fully covers a
        // first recipient who then defaults; more is never needed.
        let max_deposit = contribution
            .checked_mul((max_members - 1) as i128)
            .ok_or(Error::InvalidDeposit)?;
        if deposit_amount < 0 || deposit_amount > max_deposit {
            return Err(Error::InvalidDeposit);
        }

        let id: u64 = env
            .storage()
            .instance()
            .get(&DataKey::CircleCount)
            .unwrap_or(0);
        env.storage()
            .instance()
            .set(&DataKey::CircleCount, &(id + 1));
        env.storage()
            .instance()
            .extend_ttl(TTL_THRESHOLD_LEDGERS, TTL_EXTEND_TO_LEDGERS);

        let mut members = Vec::new(&env);
        members.push_back(organizer.clone());

        let circle = Circle {
            id,
            organizer: organizer.clone(),
            token,
            contribution,
            deposit_amount,
            total_deposits_held: deposit_amount,
            max_members,
            round_interval_secs,
            members,
            current_round: 0,
            round_started_at: 0,
            round_collected: 0,
            round_paid_count: 0,
            total_contributed: 0,
            total_paid_out: 0,
            total_pending_payouts: 0,
            status: CircleStatus::Open,
        };
        Self::save_circle(&env, &circle);
        if deposit_amount > 0 {
            Self::save_deposit(&env, id, &organizer, deposit_amount);
            token::Client::new(&env, &circle.token).transfer(
                &organizer,
                &env.current_contract_address(),
                &deposit_amount,
            );
            DepositPaid {
                circle_id: id,
                member: organizer.clone(),
                amount: deposit_amount,
            }
            .publish(&env);
        }
        CircleCreated {
            circle_id: id,
            organizer,
        }
        .publish(&env);
        Ok(id)
    }

    /// Join an open circle. Join order is the payout rotation order.
    pub fn join(env: Env, circle_id: u64, member: Address) -> Result<(), Error> {
        member.require_auth();
        let mut circle = Self::load_circle(&env, circle_id)?;
        if circle.status != CircleStatus::Open {
            return Err(Error::CircleNotOpen);
        }
        if circle.members.contains(&member) {
            return Err(Error::AlreadyMember);
        }
        if circle.members.len() >= circle.max_members {
            return Err(Error::CircleFull);
        }
        circle.members.push_back(member.clone());
        circle.total_deposits_held = circle
            .total_deposits_held
            .checked_add(circle.deposit_amount)
            .ok_or(Error::InvalidDeposit)?;
        Self::save_circle(&env, &circle);
        if circle.deposit_amount > 0 {
            Self::save_deposit(&env, circle_id, &member, circle.deposit_amount);
            token::Client::new(&env, &circle.token).transfer(
                &member,
                &env.current_contract_address(),
                &circle.deposit_amount,
            );
            DepositPaid {
                circle_id,
                member: member.clone(),
                amount: circle.deposit_amount,
            }
            .publish(&env);
        }
        MemberJoined { circle_id, member }.publish(&env);
        Ok(())
    }

    /// Start the rotation. Only the organizer can start, and only before any
    /// money has moved. Once active, membership is frozen.
    pub fn start_circle(env: Env, circle_id: u64, organizer: Address) -> Result<(), Error> {
        organizer.require_auth();
        let mut circle = Self::load_circle(&env, circle_id)?;
        if circle.organizer != organizer {
            return Err(Error::NotOrganizer);
        }
        if circle.status != CircleStatus::Open {
            return Err(Error::CircleNotOpen);
        }
        if circle.members.len() < 2 {
            return Err(Error::TooFewMembers);
        }
        circle.status = CircleStatus::Active;
        circle.round_started_at = env.ledger().timestamp();
        Self::save_circle(&env, &circle);
        CircleStarted {
            circle_id,
            organizer,
        }
        .publish(&env);
        Ok(())
    }

    /// Cancel a circle that has not started yet. An active circle can never be
    /// cancelled, so escrowed contributions cannot be pulled back by anyone.
    pub fn cancel_circle(env: Env, circle_id: u64, organizer: Address) -> Result<(), Error> {
        organizer.require_auth();
        let mut circle = Self::load_circle(&env, circle_id)?;
        if circle.organizer != organizer {
            return Err(Error::NotOrganizer);
        }
        if circle.status != CircleStatus::Open {
            return Err(Error::CircleNotOpen);
        }
        circle.status = CircleStatus::Cancelled;
        Self::save_circle(&env, &circle);
        CircleCancelled {
            circle_id,
            organizer,
        }
        .publish(&env);
        Ok(())
    }

    /// Contribute this round's fixed amount. Funds move from the member into
    /// this contract's escrow; the payment (and whether it was late) is
    /// recorded on-chain.
    pub fn contribute(env: Env, circle_id: u64, member: Address) -> Result<(), Error> {
        member.require_auth();
        let mut circle = Self::load_circle(&env, circle_id)?;
        if circle.status != CircleStatus::Active {
            return Err(Error::CircleNotActive);
        }
        if !circle.members.contains(&member) {
            return Err(Error::NotMember);
        }
        let key = DataKey::Contribution(circle_id, circle.current_round, member.clone());
        if env.storage().persistent().has(&key) {
            return Err(Error::AlreadyPaidThisRound);
        }

        let now = env.ledger().timestamp();
        let late = now > circle.round_started_at.saturating_add(circle.round_interval_secs);

        // Checks-effects-interactions: record the payment and update all
        // accounting before the external token transfer. If the transfer
        // fails the whole invocation rolls back, so state can never claim a
        // payment that did not arrive.
        env.storage().persistent().set(
            &key,
            &ContributionRecord {
                amount: circle.contribution,
                paid_at: now,
                late,
            },
        );
        env.storage().persistent().extend_ttl(
            &key,
            TTL_THRESHOLD_LEDGERS,
            TTL_EXTEND_TO_LEDGERS,
        );

        let mut stats = Self::load_stats(&env, circle_id, &member);
        stats.rounds_paid += 1;
        if late {
            stats.rounds_late += 1;
        }
        stats.total_contributed = stats
            .total_contributed
            .checked_add(circle.contribution)
            .ok_or(Error::InvalidContribution)?;
        Self::save_stats(&env, circle_id, &member, &stats);

        circle.round_collected = circle
            .round_collected
            .checked_add(circle.contribution)
            .ok_or(Error::InvalidContribution)?;
        circle.round_paid_count += 1;
        circle.total_contributed = circle
            .total_contributed
            .checked_add(circle.contribution)
            .ok_or(Error::InvalidContribution)?;
        Self::save_circle(&env, &circle);

        let token_client = token::Client::new(&env, &circle.token);
        token_client.transfer(
            &member,
            &env.current_contract_address(),
            &circle.contribution,
        );

        ContributionPaid {
            circle_id,
            round: circle.current_round,
            member,
            amount: circle.contribution,
            late,
        }
        .publish(&env);
        Ok(())
    }

    /// Release the current round's pot to the next member in rotation.
    ///
    /// Callable by anyone (the recipient is fixed by the rotation, so there
    /// is nothing to gain by calling it early) once either every member has
    /// contributed, or the round deadline has passed. Members who did not pay
    /// by the deadline are recorded as having missed the round.
    ///
    /// If the token transfer to the recipient fails, the round still
    /// advances and the pot becomes a pending payout owed to that recipient
    /// (see `claim_payout`); a recipient who cannot receive today therefore
    /// cannot lock the circle for everyone else.
    pub fn payout_round(env: Env, circle_id: u64) -> Result<Address, Error> {
        let mut circle = Self::load_circle(&env, circle_id)?;
        if circle.status != CircleStatus::Active {
            return Err(Error::CircleNotActive);
        }
        let now = env.ledger().timestamp();
        let everyone_paid = circle.round_paid_count >= circle.members.len();
        let deadline_passed = now >= circle.round_started_at.saturating_add(circle.round_interval_secs);
        if !everyone_paid && !deadline_passed {
            return Err(Error::RoundNotReady);
        }

        // Record misses; draw each missed contribution from the member's
        // deposit so the pot stays whole. Whatever the deposit cannot
        // cover becomes uncovered_amount: that member is no longer
        // paid-up and their own pot will be withheld.
        if !everyone_paid {
            let round_recipient = circle
                .members
                .get(circle.current_round)
                .ok_or(Error::CircleNotActive)?;
            for member in circle.members.iter() {
                let key = DataKey::Contribution(circle_id, circle.current_round, member.clone());
                if !env.storage().persistent().has(&key) {
                    let deposit = Self::load_deposit(&env, circle_id, &member);
                    let drawn = deposit.min(circle.contribution);
                    let uncovered = circle.contribution - drawn;
                    if drawn > 0 {
                        Self::save_deposit(&env, circle_id, &member, deposit - drawn);
                        circle.total_deposits_held = circle
                            .total_deposits_held
                            .checked_sub(drawn)
                            .ok_or(Error::InvalidDeposit)?;
                        circle.round_collected = circle
                            .round_collected
                            .checked_add(drawn)
                            .ok_or(Error::InvalidContribution)?;
                        circle.total_contributed = circle
                            .total_contributed
                            .checked_add(drawn)
                            .ok_or(Error::InvalidContribution)?;
                    }
                    let mut stats = Self::load_stats(&env, circle_id, &member);
                    stats.rounds_missed += 1;
                    stats.deposit_drawn = stats
                        .deposit_drawn
                        .checked_add(drawn)
                        .ok_or(Error::InvalidDeposit)?;
                    stats.uncovered_amount = stats
                        .uncovered_amount
                        .checked_add(uncovered)
                        .ok_or(Error::InvalidContribution)?;
                    Self::save_stats(&env, circle_id, &member, &stats);
                    if uncovered > 0 && member != round_recipient {
                        let debt = Self::load_debt(&env, circle_id, &member, &round_recipient)
                            .checked_add(uncovered)
                            .ok_or(Error::InvalidContribution)?;
                        Self::save_debt(&env, circle_id, &member, &round_recipient, debt);
                    }
                    DepositDrawn {
                        circle_id,
                        round: circle.current_round,
                        member,
                        amount: drawn,
                        uncovered,
                    }
                    .publish(&env);
                }
            }
        }

        let recipient = circle
            .members
            .get(circle.current_round)
            .ok_or(Error::CircleNotActive)?;
        let pot = circle.round_collected;
        let paid_round = circle.current_round;

        // Who gets the pot? Normally the recipient. If the recipient
        // caused uncovered shortfalls in earlier rounds (deposit
        // exhausted, earlier pots came up short), that amount is
        // withheld from their pot and split among the paid-up members
        // who bore the shortfall, making them whole. The current
        // round's own miss is not withheld again: it already shrank
        // this pot. Any remainder goes to the recipient.
        let mut shares: Vec<(Address, i128, bool)> = Vec::new(&env);
        let mut withheld = false;
        if pot > 0 {
            let mut creditors: Vec<(Address, i128)> = Vec::new(&env);
            let mut total_debt: i128 = 0;
            for member in circle.members.iter() {
                if member != recipient {
                    let debt = Self::load_debt(&env, circle_id, &recipient, &member);
                    if debt > 0 {
                        total_debt = total_debt
                            .checked_add(debt)
                            .ok_or(Error::InvalidContribution)?;
                        creditors.push_back((member, debt));
                    }
                }
            }
            let mut remaining_withhold = pot.min(total_debt);
            if remaining_withhold > 0 {
                withheld = true;
                for (creditor, debt) in creditors.iter() {
                    if remaining_withhold == 0 {
                        break;
                    }
                    let share = debt.min(remaining_withhold);
                    Self::save_debt(&env, circle_id, &recipient, &creditor, debt - share);
                    shares.push_back((creditor, share, false));
                    remaining_withhold -= share;
                }
            }
            let recipient_share = pot - pot.min(total_debt);
            if recipient_share > 0 {
                shares.push_back((recipient.clone(), recipient_share, true));
            }
        }

        // Checks-effects-interactions: credit every share as a pending
        // payout and advance the round before any external transfer.
        for (who, share, _) in shares.iter() {
            let pending = Self::load_pending(&env, circle_id, &who)
                .checked_add(share)
                .ok_or(Error::InvalidContribution)?;
            Self::save_pending(&env, circle_id, &who, pending);
        }
        if pot > 0 {
            circle.total_pending_payouts = circle
                .total_pending_payouts
                .checked_add(pot)
                .ok_or(Error::InvalidContribution)?;
        }
        circle.current_round += 1;
        circle.round_collected = 0;
        circle.round_paid_count = 0;
        circle.round_started_at = now;
        if circle.current_round >= circle.members.len() {
            circle.status = CircleStatus::Completed;
        }
        Self::save_circle(&env, &circle);

        if withheld {
            let mut stats = Self::load_stats(&env, circle_id, &recipient);
            stats.pot_withheld = true;
            Self::save_stats(&env, circle_id, &recipient, &stats);
            PotWithheld {
                circle_id,
                round: paid_round,
                recipient: recipient.clone(),
                pot,
                split_recipients: shares.len(),
            }
            .publish(&env);
        }

        if pot == 0 {
            RoundPaidOut {
                circle_id,
                round: paid_round,
                recipient: recipient.clone(),
                pot,
            }
            .publish(&env);
            return Ok(recipient);
        }

        // try_transfer per share: a failing recipient keeps their share
        // as a pending payout; the round has already advanced.
        let token_client = token::Client::new(&env, &circle.token);
        for (who, share, is_pot) in shares.iter() {
            match token_client.try_transfer(&env.current_contract_address(), &who, &share) {
                Ok(_) => {
                    let pending = Self::load_pending(&env, circle_id, &who)
                        .checked_sub(share)
                        .ok_or(Error::InvalidContribution)?;
                    Self::save_pending(&env, circle_id, &who, pending);
                    let mut circle = Self::load_circle(&env, circle_id)?;
                    circle.total_pending_payouts = circle
                        .total_pending_payouts
                        .checked_sub(share)
                        .ok_or(Error::InvalidContribution)?;
                    circle.total_paid_out = circle
                        .total_paid_out
                        .checked_add(share)
                        .ok_or(Error::InvalidContribution)?;
                    Self::save_circle(&env, &circle);
                    if is_pot {
                        let mut stats = Self::load_stats(&env, circle_id, &who);
                        stats.received_pot = true;
                        Self::save_stats(&env, circle_id, &who, &stats);
                    }
                    RoundPaidOut {
                        circle_id,
                        round: paid_round,
                        recipient: who,
                        pot: share,
                    }
                    .publish(&env);
                }
                Err(_) => {
                    PayoutPending {
                        circle_id,
                        round: paid_round,
                        recipient: who,
                        pot: share,
                    }
                    .publish(&env);
                }
            }
        }
        Ok(recipient)
    }

    /// Claim a pending payout: a pot whose `payout_round` transfer failed.
    ///
    /// Only the recipient can claim, the amount is whatever is recorded for
    /// them in this circle, and the funds can only go to the recipient —
    /// there is no destination parameter to redirect. Works while the
    /// circle is Active and after it is Completed (the last round's pot can
    /// be pending too). If the token transfer still fails, this returns
    /// `PayoutTransferFailed` and the pending amount remains claimable.
    pub fn claim_payout(env: Env, circle_id: u64, recipient: Address) -> Result<i128, Error> {
        recipient.require_auth();
        let circle = Self::load_circle(&env, circle_id)?;
        let amount = Self::load_pending(&env, circle_id, &recipient);
        if amount <= 0 {
            return Err(Error::NoPendingPayout);
        }

        // Checks-effects-interactions: clear the pending credit and settle
        // all accounting before the external transfer, so a claim can never
        // be spent twice.
        let stats_before = Self::load_stats(&env, circle_id, &recipient);
        Self::save_pending(&env, circle_id, &recipient, 0);
        let mut circle = circle;
        circle.total_pending_payouts = circle
            .total_pending_payouts
            .checked_sub(amount)
            .ok_or(Error::InvalidContribution)?;
        circle.total_paid_out = circle
            .total_paid_out
            .checked_add(amount)
            .ok_or(Error::InvalidContribution)?;
        Self::save_circle(&env, &circle);
        let mut stats = stats_before.clone();
        stats.received_pot = true;
        Self::save_stats(&env, circle_id, &recipient, &stats);

        let token_client = token::Client::new(&env, &circle.token);
        match token_client.try_transfer(&env.current_contract_address(), &recipient, &amount) {
            Ok(_) => {
                PayoutClaimed {
                    circle_id,
                    recipient,
                    amount,
                }
                .publish(&env);
                Ok(amount)
            }
            Err(_) => {
                // Restore the pending credit exactly as it was. (Returning
                // an error also rolls this invocation back at the host
                // level; restoring explicitly keeps the state correct
                // either way and makes the intent auditable.)
                let pending = Self::load_pending(&env, circle_id, &recipient)
                    .checked_add(amount)
                    .ok_or(Error::InvalidContribution)?;
                Self::save_pending(&env, circle_id, &recipient, pending);
                let mut circle = Self::load_circle(&env, circle_id)?;
                circle.total_pending_payouts = circle
                    .total_pending_payouts
                    .checked_add(amount)
                    .ok_or(Error::InvalidContribution)?;
                circle.total_paid_out = circle
                    .total_paid_out
                    .checked_sub(amount)
                    .ok_or(Error::InvalidContribution)?;
                Self::save_circle(&env, &circle);
                Self::save_stats(&env, circle_id, &recipient, &stats_before);
                Err(Error::PayoutTransferFailed)
            }
        }
    }

    /// Pot currently owed to `recipient` in this circle because its payout
    /// transfer failed; 0 when there is nothing to claim.
    pub fn get_pending_payout(env: Env, circle_id: u64, recipient: Address) -> i128 {
        Self::load_pending(&env, circle_id, &recipient)
    }

    /// Remaining deposit balance of `member` in this circle.
    pub fn get_deposit(env: Env, circle_id: u64, member: Address) -> i128 {
        Self::load_deposit(&env, circle_id, &member)
    }

    /// Refund the caller's remaining deposit after the circle completes
    /// or is cancelled. Only the member can claim, only to themselves.
    /// If the transfer fails the deposit stays claimable.
    pub fn claim_deposit(env: Env, circle_id: u64, member: Address) -> Result<i128, Error> {
        member.require_auth();
        let circle = Self::load_circle(&env, circle_id)?;
        if circle.status != CircleStatus::Completed && circle.status != CircleStatus::Cancelled {
            return Err(Error::DepositNotRefundable);
        }
        let amount = Self::load_deposit(&env, circle_id, &member);
        if amount <= 0 {
            return Err(Error::NoDeposit);
        }
        Self::save_deposit(&env, circle_id, &member, 0);
        let mut circle = circle;
        circle.total_deposits_held = circle
            .total_deposits_held
            .checked_sub(amount)
            .ok_or(Error::InvalidDeposit)?;
        Self::save_circle(&env, &circle);
        let token_client = token::Client::new(&env, &circle.token);
        match token_client.try_transfer(&env.current_contract_address(), &member, &amount) {
            Ok(_) => {
                DepositRefunded {
                    circle_id,
                    member,
                    amount,
                }
                .publish(&env);
                Ok(amount)
            }
            Err(_) => Err(Error::PayoutTransferFailed),
        }
    }

    pub fn get_circle(env: Env, circle_id: u64) -> Result<Circle, Error> {
        Self::load_circle(&env, circle_id)
    }

    pub fn circle_count(env: Env) -> u64 {
        env.storage()
            .instance()
            .get(&DataKey::CircleCount)
            .unwrap_or(0)
    }

    pub fn has_paid(env: Env, circle_id: u64, round: u32, member: Address) -> bool {
        env.storage()
            .persistent()
            .has(&DataKey::Contribution(circle_id, round, member))
    }

    pub fn get_contribution(
        env: Env,
        circle_id: u64,
        round: u32,
        member: Address,
    ) -> Option<ContributionRecord> {
        env.storage()
            .persistent()
            .get(&DataKey::Contribution(circle_id, round, member))
    }

    pub fn get_member_stats(env: Env, circle_id: u64, member: Address) -> MemberStats {
        Self::load_stats(&env, circle_id, &member)
    }

    /// The member who receives the pot in the current round, if active.
    pub fn next_recipient(env: Env, circle_id: u64) -> Option<Address> {
        let circle = Self::load_circle(&env, circle_id).ok()?;
        if circle.status != CircleStatus::Active {
            return None;
        }
        circle.members.get(circle.current_round)
    }

    fn load_circle(env: &Env, circle_id: u64) -> Result<Circle, Error> {
        env.storage()
            .persistent()
            .get(&DataKey::Circle(circle_id))
            .ok_or(Error::CircleNotFound)
    }

    fn save_circle(env: &Env, circle: &Circle) {
        let key = DataKey::Circle(circle.id);
        env.storage().persistent().set(&key, circle);
        env.storage()
            .persistent()
            .extend_ttl(&key, TTL_THRESHOLD_LEDGERS, TTL_EXTEND_TO_LEDGERS);
    }

    fn load_stats(env: &Env, circle_id: u64, member: &Address) -> MemberStats {
        env.storage()
            .persistent()
            .get(&DataKey::Stats(circle_id, member.clone()))
            .unwrap_or(MemberStats {
                rounds_paid: 0,
                rounds_late: 0,
                rounds_missed: 0,
                total_contributed: 0,
                received_pot: false,
                deposit_drawn: 0,
                uncovered_amount: 0,
                pot_withheld: false,
            })
    }

    fn save_stats(env: &Env, circle_id: u64, member: &Address, stats: &MemberStats) {
        let key = DataKey::Stats(circle_id, member.clone());
        env.storage().persistent().set(&key, stats);
        env.storage()
            .persistent()
            .extend_ttl(&key, TTL_THRESHOLD_LEDGERS, TTL_EXTEND_TO_LEDGERS);
    }

    fn load_pending(env: &Env, circle_id: u64, recipient: &Address) -> i128 {
        env.storage()
            .persistent()
            .get(&DataKey::PendingPayout(circle_id, recipient.clone()))
            .unwrap_or(0)
    }

    fn load_debt(env: &Env, circle_id: u64, debtor: &Address, creditor: &Address) -> i128 {
        env.storage()
            .persistent()
            .get(&DataKey::Debt(circle_id, debtor.clone(), creditor.clone()))
            .unwrap_or(0)
    }

    fn save_debt(env: &Env, circle_id: u64, debtor: &Address, creditor: &Address, amount: i128) {
        let key = DataKey::Debt(circle_id, debtor.clone(), creditor.clone());
        if amount == 0 {
            env.storage().persistent().remove(&key);
        } else {
            env.storage().persistent().set(&key, &amount);
            env.storage()
                .persistent()
                .extend_ttl(&key, TTL_THRESHOLD_LEDGERS, TTL_EXTEND_TO_LEDGERS);
        }
    }

    fn load_deposit(env: &Env, circle_id: u64, member: &Address) -> i128 {
        env.storage()
            .persistent()
            .get(&DataKey::Deposit(circle_id, member.clone()))
            .unwrap_or(0)
    }

    fn save_deposit(env: &Env, circle_id: u64, member: &Address, amount: i128) {
        let key = DataKey::Deposit(circle_id, member.clone());
        if amount == 0 {
            env.storage().persistent().remove(&key);
        } else {
            env.storage().persistent().set(&key, &amount);
            env.storage()
                .persistent()
                .extend_ttl(&key, TTL_THRESHOLD_LEDGERS, TTL_EXTEND_TO_LEDGERS);
        }
    }

    fn save_pending(env: &Env, circle_id: u64, recipient: &Address, amount: i128) {
        let key = DataKey::PendingPayout(circle_id, recipient.clone());
        if amount == 0 {
            env.storage().persistent().remove(&key);
        } else {
            env.storage().persistent().set(&key, &amount);
            env.storage()
                .persistent()
                .extend_ttl(&key, TTL_THRESHOLD_LEDGERS, TTL_EXTEND_TO_LEDGERS);
        }
    }
}

mod test;
