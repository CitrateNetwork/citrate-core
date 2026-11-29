//! HIC levels and level changes (L2 section 3.1; ADR-2026-11-27 decisions 3, 5 and 6).
//!
//! A session has one level in force. `X` (quarantined) is a state Core detects, never a choice:
//! no setter accepts it. A level change follows authority, not the level number: HIC-2 and HIC-3
//! are not ordered, so [`transition`] never compares the enum's `Ord` (which exists only because
//! the frozen shape derives it).

use serde::{Deserialize, Serialize};

/// A session's HIC level. Serialized `"0" | "1" | "2" | "3" | "X"` (citrate-quorum `HicLevel`).
///
/// The derived `Ord` follows the declaration order only. It is not an order of control or of
/// authority; never use it to decide whether a change raises or lowers control.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum HicLevel {
    #[serde(rename = "0")]
    Observe,
    #[serde(rename = "1")]
    ApproveEach,
    #[serde(rename = "2")]
    Envelope,
    #[serde(rename = "3")]
    Sandboxed,
    /// A detected state; never accepted by any setter.
    #[serde(rename = "X")]
    Quarantined,
}

impl HicLevel {
    /// Every level, `X` included.
    pub const ALL: [HicLevel; 5] = [
        HicLevel::Observe,
        HicLevel::ApproveEach,
        HicLevel::Envelope,
        HicLevel::Sandboxed,
        HicLevel::Quarantined,
    ];

    /// The serialized form.
    pub fn as_str(self) -> &'static str {
        match self {
            HicLevel::Observe => "0",
            HicLevel::ApproveEach => "1",
            HicLevel::Envelope => "2",
            HicLevel::Sandboxed => "3",
            HicLevel::Quarantined => "X",
        }
    }

    /// Whether a member (or the setup question) may choose this level. `X` never.
    pub fn is_settable(self) -> bool {
        self != HicLevel::Quarantined
    }

    /// Parse a level a member asked for. `"X"` is refused as not settable and any other string
    /// as unknown: a setter never maps an unknown value to some level (citrate-quorum's parser
    /// maps unknown values to HIC-2, the fail-open default this rejects).
    pub fn parse_setter(s: &str) -> Result<HicLevel, LevelError> {
        match s {
            "0" => Ok(HicLevel::Observe),
            "1" => Ok(HicLevel::ApproveEach),
            "2" => Ok(HicLevel::Envelope),
            "3" => Ok(HicLevel::Sandboxed),
            "X" => Err(LevelError::NotSettable),
            _ => Err(LevelError::Unknown),
        }
    }
}

/// Why a setter refused a level.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LevelError {
    /// `X` is a detected state, never a configuration.
    NotSettable,
    /// Not one of `"0"`, `"1"`, `"2"`, `"3"`.
    Unknown,
}

/// What the level store said for one session.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LevelRead {
    /// An explicit level for the session (or the member's setup answer).
    Set(HicLevel),
    /// The member has not answered the setup question yet (H-10).
    NoAnswer,
    /// The store could not be read or did not parse (H-9). The text says why.
    Unreadable(String),
}

impl LevelRead {
    /// The level in force: no answer and an unreadable store both mean HIC-1. A permission never
    /// widens on a read error.
    pub fn in_force(&self) -> HicLevel {
        match self {
            LevelRead::Set(level) => *level,
            LevelRead::NoAnswer | LevelRead::Unreadable(_) => HicLevel::ApproveEach,
        }
    }
}

/// How a level change applies (ADR-2026-11-27 decision 5, 04 L-2).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Transition {
    /// Same level: nothing changes.
    Unchanged,
    /// Adds no authority and removes no review gate: applied at once.
    Instant,
    /// Lowers control: needs the member's HIC-1 confirmation bound to a one-shot id.
    NeedsConfirmation,
    /// The target is `X`: no setter accepts it.
    Refused,
}

/// The ADR transition rule. Instant only from HIC-2 or HIC-3 to HIC-1 or HIC-0, or from HIC-1 to
/// HIC-0. Every other change (HIC-0 to HIC-1, either way between HIC-2 and HIC-3, any release
/// from X) needs a confirmation; a change to X is refused.
pub fn transition(from: HicLevel, to: HicLevel) -> Transition {
    use HicLevel::*;
    if to == Quarantined {
        return Transition::Refused;
    }
    if from == to {
        return Transition::Unchanged;
    }
    match (from, to) {
        (Envelope | Sandboxed, ApproveEach | Observe) | (ApproveEach, Observe) => {
            Transition::Instant
        }
        _ => Transition::NeedsConfirmation,
    }
}
