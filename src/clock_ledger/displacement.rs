// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! One instrument input follows one clock: the arm-side displacement and the
//! `displaced` record that names the loser (PLAN-1027.01, PLAN-3303.01).

use super::instrument_input::{instrument_input, owned_input, snapshot_instrument_input};
use super::ledger::ClockLedger;
use crate::models::IncomingMessage;
use crate::time_of_day::Tier;

impl ClockLedger {
    /// Drop every OTHER arm and intent that writes the same instrument input,
    /// and say so on the log.
    ///
    /// This is where "one instrument input follows one clock" is enforced, and
    /// it is enforced at ARM rather than at `due()` on purpose: collapsing at
    /// fire time would leave the ledger publishing two arms for one knob and the
    /// operator with no way to tell which of them the instrument is obeying.
    ///
    /// PENDING INTENTS GO TOO. A restart adopts both panels' entries off the
    /// retained ledger, and resolving them one at a time would write the
    /// instrument once per panel and then settle on whichever the map happened
    /// to hand back last. Displacing the sibling intent the moment the first one
    /// arms makes the connect path write once. An intent whose snapshot this
    /// build cannot read, and one adopted from tick boxes alone (which carries
    /// no snapshot at all), cannot be attributed to an instrument yet and
    /// survives — it is displaced when it arms, one write later.
    pub(super) fn displace_same_input(&mut self, topic: &str, tier: Tier, msg: &IncomingMessage) {
        let Some((target, command, input)) = instrument_input(msg) else { return };
        let key = Some((target, command, input));

        let displaced: Vec<(String, Tier)> = self
            .armed
            .iter()
            .filter(|(other, entry)| {
                other.as_str() != topic && instrument_input(&entry.msg) == key
            })
            .map(|(other, entry)| (other.clone(), entry.tier))
            .collect();
        for (other, other_tier) in displaced {
            self.armed.remove(&other);
            self.record_displacement(&other, topic);
            eprintln!(
                "   🕰️  [KOMAND TIME] {topic} armed '{}' on {target} {command}/{input} —                  {other} was already following the clock '{}' on the SAME instrument input                  and has been dropped. One input, one clock: that panel's tick boxes are now                  stale and this line is the only place it says so (PLAN-1027.01)",
                tier.word(),
                other_tier.word(),
            );
        }

        let owned = owned_input((target, command, input));
        let stale: Vec<String> = self
            .pending
            .iter()
            .filter(|(other, arm)| {
                other.as_str() != topic
                    && snapshot_instrument_input(&arm.message).as_ref() == Some(&owned)
            })
            .map(|(other, _)| other.clone())
            .collect();
        for other in stale {
            let word = self.pending.remove(&other).map(|a| a.word).unwrap_or_default();
            // A RESTORED INTENT'S PANEL HAS TICKED BOXES TOO. The intent came
            // off the retained ledger, which means a panel armed it and its
            // four booleans are still retained and still ticked; dropping the
            // intent silently leaves exactly the display this plan is about.
            self.record_displacement(&other, topic);
            eprintln!(
                "   🕰️  [KOMAND TIME] {topic} armed '{}' on {target} {command}/{input} —                  the restored intent {other} ('{word}') names the same instrument input and                  has been dropped rather than written a second time (PLAN-1027.01)",
                tier.word(),
            );
        }
    }

    /// Remember that `loser`'s boxes are now over a control `winner` is driving.
    ///
    /// THE CHAIN IS RE-POINTED, NOT LEFT DANGLING. A displaces B, then C
    /// displaces A: B's entry named A, and A is no longer armed, so B's entry
    /// would be dropped by the contract's `displacing` filter and B would go
    /// back to drawing plain ticked boxes over a knob C is driving. Every entry
    /// that named the outgoing winner is moved onto the new one, which is the
    /// same fact restated — the instrument input has not changed hands twice,
    /// it has changed hands once more.
    fn record_displacement(&mut self, loser: &str, winner: &str) {
        for by in self.displaced.values_mut() {
            if by == loser {
                *by = winner.to_string();
            }
        }
        self.displaced.insert(loser.to_string(), winner.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock_ledger::test_support::*;
    use apkaudio_contracts::komand_clock::{ArmedLedger, ClockArm};

    /// PLAN-1027.01, as a test. Every generator is drawn twice from one
    /// template with byte-identical handlers, so both panels could arm one knob
    /// at two tiers and `due()` handed back two writes for one instrument.
    #[test]
    fn two_panels_arming_one_instrument_input_leave_exactly_one_arm() {
        let mut ledger = ClockLedger::new();
        ledger.arm(INSTRUMENTS, Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        ledger.arm(CONSOLE, Tier::Hour, 0, msg_for("tod:1h", GEN1, "Set_Frequency", "freq"));

        assert_eq!(ledger.armed_count(), 1, "one instrument input follows one clock");
        assert!(!ledger.disarm(INSTRUMENTS), "the displaced panel's arm is gone");
        assert!(ledger.disarm(CONSOLE), "the arm that landed last is the one that holds");
    }

    /// The consequence the ledger existed to prevent: one instrument written at
    /// two cadences, with no ordering between the two writes.
    #[test]
    fn one_instrument_input_is_never_handed_back_twice_for_one_tick() {
        let mut ledger = ClockLedger::new();
        let at = 13_049_033_500i64;
        ledger.arm(INSTRUMENTS, Tier::Second, at, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        ledger.arm(CONSOLE, Tier::Second, at, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        assert_eq!(ledger.due(at + 1_000).len(), 1, "one input, one write per boundary");
    }

    /// PLAN-3303.01, as a test: the displaced panel is NAMED on the retained
    /// ledger, and named with the word the winner is actually on.
    #[test]
    fn the_displaced_panel_is_named_on_the_ledger() {
        let mut ledger = ClockLedger::new();
        ledger.arm(INSTRUMENTS, Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        ledger.arm(CONSOLE, Tier::Hour, 0, msg_for("tod:1h", GEN1, "Set_Frequency", "freq"));

        let rows = ArmedLedger::read_displaced(&ledger.publication().1);
        assert_eq!(rows.len(), 1, "the panel that lost is on the document");
        assert_eq!(rows[0].topic, INSTRUMENTS);
        assert_eq!(rows[0].by, CONSOLE);
        assert_eq!(rows[0].word, "tod:1h", "the WINNER's word, so the panel can say what is live");
    }

    /// The winner moving to another tier moves what the displaced panel
    /// reports. The word is read out of the live map on every publication for
    /// exactly this reason.
    #[test]
    fn the_displaced_panel_follows_the_winner_onto_a_new_tier() {
        let mut ledger = ClockLedger::new();
        ledger.arm(INSTRUMENTS, Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        ledger.arm(CONSOLE, Tier::Hour, 0, msg_for("tod:1h", GEN1, "Set_Frequency", "freq"));
        ledger.arm(CONSOLE, Tier::Minute, 0, msg_for("tod:1m", GEN1, "Set_Frequency", "freq"));

        let rows = ArmedLedger::read_displaced(&ledger.publication().1);
        assert_eq!(rows.len(), 1, "re-arming the winner is not a second displacement");
        assert_eq!(rows[0].word, "tod:1m");
    }

    /// Nothing holds the input any more, so nobody's boxes are overridden. A
    /// record left standing here is a retained statement about a clock nothing
    /// is following.
    #[test]
    fn disarming_the_winner_releases_the_panel_it_displaced() {
        let mut ledger = ClockLedger::new();
        ledger.arm(INSTRUMENTS, Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        ledger.arm(CONSOLE, Tier::Hour, 0, msg_for("tod:1h", GEN1, "Set_Frequency", "freq"));
        assert!(ledger.disarm(CONSOLE));

        let (_, bytes, _) = ledger.publication();
        assert!(bytes.is_empty(), "nothing armed clears the topic, displacements included");
        assert!(ArmedLedger::read_displaced(&bytes).is_empty());
    }

    /// The displaced panel arming again is the same panel taking the input
    /// back. It must not be listed as overridden by the control it just took it
    /// from — and the entry that named IT is re-pointed rather than dropped.
    #[test]
    fn taking_the_input_back_clears_the_panel_own_displacement() {
        let mut ledger = ClockLedger::new();
        ledger.arm(INSTRUMENTS, Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        ledger.arm(CONSOLE, Tier::Hour, 0, msg_for("tod:1h", GEN1, "Set_Frequency", "freq"));
        ledger.arm(INSTRUMENTS, Tier::Minute, 0, msg_for("tod:1m", GEN1, "Set_Frequency", "freq"));

        let rows = ArmedLedger::read_displaced(&ledger.publication().1);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].topic, CONSOLE, "the panel that lost this time");
        assert_eq!(rows[0].by, INSTRUMENTS);
    }

    /// An arm this agent cannot attribute to an instrument displaces nothing,
    /// so it puts nobody on the displaced list either.
    #[test]
    fn an_unattributable_arm_displaces_nobody_onto_the_ledger() {
        let mut ledger = ClockLedger::new();
        ledger.arm("APK.audio/Gui/a", Tier::Second, 0, msg("tod"));
        ledger.arm("APK.audio/Gui/b", Tier::Second, 0, msg("tod"));
        assert!(ArmedLedger::read_displaced(&ledger.publication().1).is_empty());
    }

    /// Two inputs on ONE instrument are two knobs and both keep their arm — the
    /// command is part of the key, not just the target.
    #[test]
    fn two_inputs_on_the_same_instrument_both_stay_armed() {
        let mut ledger = ClockLedger::new();
        ledger.arm("APK.audio/Gui/a", Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        ledger.arm("APK.audio/Gui/b", Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Amplitude", "amp"));
        assert_eq!(ledger.armed_count(), 2);
    }

    /// The nineteenth frequency preset arms with a bare `tod` and no handler at
    /// all. An arm this agent cannot attribute to an instrument displaces
    /// nothing — guessing would silently disarm a control it cannot name.
    #[test]
    fn an_arm_with_no_handler_displaces_nothing_and_is_displaced_by_nothing() {
        let mut ledger = ClockLedger::new();
        ledger.arm("APK.audio/Gui/a", Tier::Second, 0, msg("tod"));
        ledger.arm("APK.audio/Gui/b", Tier::Second, 0, msg("tod"));
        ledger.arm("APK.audio/Gui/c", Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        assert_eq!(ledger.armed_count(), 3);
    }

    /// Re-arming the SAME topic onto a new tier is a move, not a displacement,
    /// and must not announce itself as one.
    #[test]
    fn moving_one_control_onto_a_new_tier_is_still_one_arm() {
        let mut ledger = ClockLedger::new();
        ledger.arm(CONSOLE, Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        ledger.arm(CONSOLE, Tier::Hour, 0, msg_for("tod:1h", GEN1, "Set_Frequency", "freq"));
        assert_eq!(ledger.armed_count(), 1);
    }

    /// A restart adopts BOTH panels' entries off the retained ledger. Resolving
    /// them one at a time would write the instrument once per panel; the sibling
    /// intent is dropped the moment the first one arms.
    #[test]
    fn a_restored_intent_naming_the_same_input_is_dropped_when_its_sibling_arms() {
        let mut ledger = ClockLedger::new();
        ledger.arm(INSTRUMENTS, Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        ledger.arm(CONSOLE, Tier::Hour, 0, msg_for("tod:1h", GEN1, "Set_Frequency", "freq"));
        // One arm survives, so the written ledger carries one entry; but a
        // ledger written by an OLDER build carries both.
        let both = vec![
            ClockArm::carrying(INSTRUMENTS, "tod:1s",
                serde_json::to_value(msg_for("tod:1s", GEN1, "Set_Frequency", "freq")).unwrap()),
            ClockArm::carrying(CONSOLE, "tod:1h",
                serde_json::to_value(msg_for("tod:1h", GEN1, "Set_Frequency", "freq")).unwrap()),
        ];
        let mut restarted = ClockLedger::new();
        assert_eq!(restarted.adopt(both), 2, "the old document really does hold two");
        restarted.arm(INSTRUMENTS, Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        assert_eq!(restarted.pending_count(), 0, "the sibling intent went with it");
        assert!(!restarted.is_pending(CONSOLE));
        assert_eq!(restarted.armed_count(), 1);
    }
}
