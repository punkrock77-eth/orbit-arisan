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
    pub total_paid_out: i128,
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
}

#[derive(Clone)]
#[contracttype]
enum DataKey {
    CircleCount,
    Circle(u64),
    Contribution(u64, u32, Address),
    Stats(u64, Address),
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
            max_members,
            round_interval_secs,
            members,
            current_round: 0,
            round_started_at: 0,
            round_collected: 0,
            round_paid_count: 0,
            total_contributed: 0,
            total_paid_out: 0,
            status: CircleStatus::Open,
        };
        Self::save_circle(&env, &circle);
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
        Self::save_circle(&env, &circle);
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

        // Record misses for members who never paid this round.
        if !everyone_paid {
            for member in circle.members.iter() {
                let key = DataKey::Contribution(circle_id, circle.current_round, member.clone());
                if !env.storage().persistent().has(&key) {
                    let mut stats = Self::load_stats(&env, circle_id, &member);
                    stats.rounds_missed += 1;
                    Self::save_stats(&env, circle_id, &member, &stats);
                }
            }
        }

        let recipient = circle
            .members
            .get(circle.current_round)
            .ok_or(Error::CircleNotActive)?;
        let pot = circle.round_collected;

        // Checks-effects-interactions: advance the round and persist all
        // accounting before releasing funds. received_pot is only set when
        // a real pot was paid; an empty round (nobody contributed before
        // the deadline) must not mark the recipient as having received one,
        // because this flag is part of the on-chain reputation record.
        if pot > 0 {
            let mut stats = Self::load_stats(&env, circle_id, &recipient);
            stats.received_pot = true;
            Self::save_stats(&env, circle_id, &recipient, &stats);
        }

        circle.total_paid_out = circle
            .total_paid_out
            .checked_add(pot)
            .ok_or(Error::InvalidContribution)?;
        let paid_round = circle.current_round;
        circle.current_round += 1;
        circle.round_collected = 0;
        circle.round_paid_count = 0;
        circle.round_started_at = now;
        if circle.current_round >= circle.members.len() {
            circle.status = CircleStatus::Completed;
        }
        Self::save_circle(&env, &circle);

        if pot > 0 {
            let token_client = token::Client::new(&env, &circle.token);
            token_client.transfer(&env.current_contract_address(), &recipient, &pot);
        }

        RoundPaidOut {
            circle_id,
            round: paid_round,
            recipient: recipient.clone(),
            pot,
        }
        .publish(&env);
        Ok(recipient)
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
            })
    }

    fn save_stats(env: &Env, circle_id: u64, member: &Address, stats: &MemberStats) {
        let key = DataKey::Stats(circle_id, member.clone());
        env.storage().persistent().set(&key, stats);
        env.storage()
            .persistent()
            .extend_ttl(&key, TTL_THRESHOLD_LEDGERS, TTL_EXTEND_TO_LEDGERS);
    }
}

mod test;
