// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Stopping every control that drives one instrument input, whatever GUI
//! topic it armed from (PLAN-955.02).

use super::instrument_input::{instrument_input, owned_input, snapshot_instrument_input};
use super::ledger::ClockLedger;
use crate::models::IncomingMessage;

impl ClockLedger {
    /// STOP EVERY CONTROL DRIVING THIS INSTRUMENT INPUT, whatever GUI topic it
    /// armed from. Returns the topics actually dropped, so the caller can name
    /// each one.
    ///
    /// [`ClockLedger::disarm`] is keyed by the GUI topic the write landed on,
    /// and that is the wrong key for the gesture this serves. A generator panel
    /// draws three widgets over one knob — the dial, the nineteen presets and
    /// the tick boxes — each on a topic of its own, all three carrying the same
    /// `target`, `command` and `input_name`. So the operator ticks *1 sec* on
    /// `…/Time_Of_Day` and presses 1 kHz on `…/Frequency_Presets`, and a
    /// topic-keyed disarm drops an arm on the presets that was never there while
    /// the real one goes on writing the time over the operator's number once a
    /// second, for ever, at an instrument nobody is watching (PLAN-955.02).
    ///
    /// THE INCOMING TOPIC IS DROPPED EVEN WHEN THE WRITE NAMES NO INSTRUMENT.
    /// A write with no `komand_handler`, or a handler with no `target`, cannot
    /// be attributed to an instrument — `instrument_input` says so — and such an
    /// arm has always been keyed by its topic alone. It keeps that behaviour
    /// here rather than losing its disarm to a stricter key.
    ///
    /// THE ANSWER TO THE SAME QUESTION ONE LAYER OVER IS ALREADY YES, and
    /// `PLAN-955.02` asked for it in writing: an `Arm::On` arriving from a
    /// second topic *does* drop the first, and has since `PLAN-1027.01` —
    /// [`ClockLedger::displace_same_input`] is that path, and it keeps a
    /// `displaced` record so the losing panel's boxes can be drawn as stale. A
    /// disarm keeps no such record: nothing is holding the input afterwards, so
    /// there is nobody to say the boxes are being overridden BY.
    ///
    /// Sorted, so a bench log and a test read the same order out of a HashMap.
    pub fn disarm_same_input(&mut self, topic: &str, msg: &IncomingMessage) -> Vec<String> {
        let mut dropped = Vec::new();
        if self.disarm(topic) {
            dropped.push(topic.to_string());
        }
        let Some(key) = instrument_input(msg).map(owned_input) else { return dropped };

        let mut others: Vec<String> = self
            .armed
            .iter()
            .filter(|(other, entry)| {
                other.as_str() != topic
                    && instrument_input(&entry.msg).map(owned_input).as_ref() == Some(&key)
            })
            .map(|(other, _)| other.clone())
            .collect();
        others.extend(
            self.pending
                .iter()
                .filter(|(other, arm)| {
                    other.as_str() != topic
                        && snapshot_instrument_input(&arm.message).as_ref() == Some(&key)
                })
                .map(|(other, _)| other.clone()),
        );
        others.sort_unstable();
        others.dedup();
        for other in others {
            if self.disarm(&other) {
                dropped.push(other);
            }
        }
        dropped.sort_unstable();
        dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock_ledger::test_support::*;
    use crate::time_of_day::Tier;
    use apkaudio_contracts::komand_clock::ClockArm;

    /// THE PRESET IS ON A DIFFERENT TOPIC FROM THE TICK BOXES, AND ALWAYS WAS
    /// (PLAN-955.02). A generator panel draws the dial, the nineteen presets and
    /// the tick boxes as three widgets over one knob, each on a topic of its
    /// own. Keyed by topic, a 1 kHz press dropped an arm on the presets that was
    /// never there and left the real one writing the time over the operator's
    /// number once a second.
    #[test]
    fn a_preset_press_disarms_the_tick_boxes_beside_it() {
        let presets = INSTRUMENTS.replace("Time_Of_Day", "Frequency_Presets");
        let mut ledger = ClockLedger::new();
        ledger.arm(INSTRUMENTS, Tier::Second, 0, msg_for("tod", GEN1, "Set_Frequency", "freq"));
        assert_eq!(ledger.armed_count(), 1);

        // The press: same target, same command, same input — a different widget.
        let pressed = msg_for("1", GEN1, "Set_Frequency", "freq");
        assert_eq!(
            ledger.disarm_same_input(&presets, &pressed),
            vec![INSTRUMENTS.to_string()],
            "the arm on the tick boxes is what the press has to reach"
        );
        assert_eq!(ledger.armed_count(), 0);
    }

    /// A PENDING INTENT GOES TOO. After a restart the arm is an intent read off
    /// the retained ledger rather than an armed control, and an operator who
    /// presses a preset before it resolves must not have it resolve anyway.
    #[test]
    fn a_preset_press_also_drops_a_restored_intent_for_the_same_input() {
        let presets = CONSOLE.replace("Time_Of_Day", "Frequency_Presets");
        let mut ledger = ClockLedger::new();
        ledger.adopt(vec![ClockArm::carrying(
            CONSOLE,
            "tod:1s",
            serde_json::to_value(msg_for("tod", GEN1, "Set_Frequency", "freq")).unwrap(),
        )]);
        assert_eq!(ledger.pending_count(), 1);

        let pressed = msg_for("1", GEN1, "Set_Frequency", "freq");
        assert_eq!(ledger.disarm_same_input(&presets, &pressed), vec![CONSOLE.to_string()]);
        assert_eq!(ledger.pending_count(), 0);
    }

    /// A DIFFERENT KNOB IS NOT THE SAME KNOB. The amplitude preset beside the
    /// frequency one shares a panel, a target and nothing else that matters, and
    /// a disarm that reached it would stop a clock the operator never touched.
    #[test]
    fn a_press_on_another_input_leaves_the_clock_alone() {
        let mut ledger = ClockLedger::new();
        ledger.arm(INSTRUMENTS, Tier::Second, 0, msg_for("tod", GEN1, "Set_Frequency", "freq"));

        let amplitude = msg_for("2.5", GEN1, "Set_Amplitude", "amp");
        let presets = INSTRUMENTS.replace("Time_Of_Day", "Amplitude_Presets");
        assert!(ledger.disarm_same_input(&presets, &amplitude).is_empty());
        assert_eq!(ledger.armed_count(), 1);
    }

    /// A WRITE THAT NAMES NO INSTRUMENT KEEPS THE OLD BEHAVIOUR. It cannot be
    /// attributed to a knob — `instrument_input` says so — so it disarms its own
    /// topic and nothing else, exactly as every disarm did before this.
    #[test]
    fn a_write_with_no_handler_disarms_only_its_own_topic() {
        let mut ledger = ClockLedger::new();
        ledger.arm(INSTRUMENTS, Tier::Second, 0, msg("tod"));
        assert_eq!(ledger.disarm_same_input(INSTRUMENTS, &msg("1")), vec![INSTRUMENTS.to_string()]);
        assert_eq!(ledger.armed_count(), 0);

        // And it does not reach a sibling, because there is no key to reach one by.
        let mut ledger = ClockLedger::new();
        ledger.arm(INSTRUMENTS, Tier::Second, 0, msg("tod"));
        let presets = INSTRUMENTS.replace("Time_Of_Day", "Frequency_Presets");
        assert!(ledger.disarm_same_input(&presets, &msg("1")).is_empty());
        assert_eq!(ledger.armed_count(), 1);
    }
}
