// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The restore decision as one pure function: may an arm read back off the
//! bus come back? The WHY of the veto is in the module docs of `clock_ledger`.

use crate::time_of_day::{read_arm, Arm, Tier};

/// What to do with an arm read back off the bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Restore {
    /// Re-arm it and put the clock back on the instrument.
    Rearm(Tier),
    /// The operator took this control off the clock while the agent was down.
    /// Drop the intent, send nothing, and let the next ledger publish clear it.
    Unticked,
    /// A word this agent does not accept. The vocabulary moved under a ledger
    /// an older build wrote; refusing is what `read_arm` already does to a
    /// widget publishing a word the agent never learned.
    UnknownWord,
}

/// The whole restore decision, as one pure function so it can be tested
/// without a broker, a browser or an instrument.
pub(super) fn verdict(word: &str, boxes_ticked: Option<bool>) -> Restore {
    match read_arm(word) {
        Some(Arm::On(tier)) => match boxes_ticked {
            // Boxes exist and every one of them is clear: the operator
            // unticked while this agent was not listening.
            Some(false) => Restore::Unticked,
            // Ticked, or no boxes at all — nothing contradicts the ledger.
            _ => Restore::Rearm(tier),
        },
        // `tod:off` in a ledger is a document that disagrees with itself: the
        // agent only ever writes armed controls into it. Treated as unticked
        // rather than as an error, which is the same outcome and no panic.
        Some(Arm::Off) => Restore::Unticked,
        None => Restore::UnknownWord,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The veto. The operator unticked while the agent was down; the arming
    /// word went out non-retained and was lost; the ledger still says armed.
    #[test]
    fn every_box_clear_vetoes_the_restore() {
        assert_eq!(verdict("tod:1s", Some(false)), Restore::Unticked);
    }

    #[test]
    fn a_box_still_ticked_restores_the_arm() {
        assert_eq!(verdict("tod:15m", Some(true)), Restore::Rearm(Tier::Quarter));
    }

    /// ABSENCE OF BOXES IS NOT A VETO. The nineteenth frequency preset arms
    /// with a bare `tod` and publishes no tick box at all; reading that silence
    /// as unticked would make the ledger useless to every panel but one.
    #[test]
    fn a_control_with_no_tick_boxes_is_restored_not_vetoed() {
        assert_eq!(verdict("tod", None), Restore::Rearm(Tier::Second));
    }

    /// A word this build does not accept must be refused rather than guessed
    /// at — the same answer `read_arm` gives a widget that publishes one.
    #[test]
    fn a_word_outside_the_vocabulary_is_refused() {
        assert_eq!(verdict("tod:5m", Some(true)), Restore::UnknownWord);
        assert_eq!(verdict("1000", Some(true)), Restore::UnknownWord);
    }

    /// `tod:off` in a ledger is a document disagreeing with itself — the agent
    /// only ever writes armed controls into one. Not a panic, and not an arm.
    #[test]
    fn a_disarming_word_in_the_ledger_restores_nothing() {
        assert_eq!(verdict("tod:off", None), Restore::Unticked);
    }
}
