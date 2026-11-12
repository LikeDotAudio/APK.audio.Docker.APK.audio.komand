// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The live ledger's state — the armed, pending and displaced maps — and the
//! plain verbs on them. Displacement and tick-box adoption are their own
//! `impl ClockLedger` blocks beside this file.

use crate::models::IncomingMessage;
use crate::time_of_day::Tier;
use apkaudio_contracts::komand_clock::{ArmedLedger, ClockArm, Displaced};
use std::collections::HashMap;

/// One armed control: which tier it speaks on, the interval it last spoke in,
/// and the message that armed it — replayed with a fresh value on every fire.
pub(super) struct ArmedControl {
    pub(super) tier: Tier,
    pub(super) slot: i64,
    pub(super) msg: IncomingMessage,
}

/// The agent's live arming state plus whatever it read back off the bus and
/// has not been able to act on yet.
#[derive(Default)]
pub struct ClockLedger {
    /// Armed and ticking, keyed by the GUI topic that armed it.
    pub(super) armed: HashMap<String, ArmedControl>,
    /// Read off the retained ledger and not yet restorable — the handler for
    /// the topic has not arrived and the entry carried no snapshot of it.
    /// Kept rather than dropped: a browser opening the panel later publishes
    /// the config, and the arm comes back then.
    pub(super) pending: HashMap<String, ClockArm>,
    /// WHO LOST, keyed by the loser's GUI topic, valued by the topic that took
    /// the instrument input. This is the agent's answer to the cost
    /// PLAN-1027.01 accepted knowingly: the displaced panel goes on drawing
    /// ticked boxes and the log line was the only place that fact could be put.
    /// It rides the retained ledger now, so the widget can draw it — see the
    /// module docs for why the agent does not simply clear the boxes instead.
    /// PLAN-3303.01.
    pub(super) displaced: HashMap<String, String>,
}

impl ClockLedger {
    pub fn new() -> Self {
        Self::default()
    }

    /// Is there anything to tick for? An idle agent has no business waking
    /// once a second.
    pub fn is_idle(&self) -> bool {
        self.armed.is_empty()
    }

    pub fn armed_count(&self) -> usize {
        self.armed.len()
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Is this intent still waiting? `restore_armed_clocks` walks a SNAPSHOT of
    /// the pending map, and arming one entry can now displace another in it, so
    /// the loop asks before it writes an instrument.
    pub fn is_pending(&self, topic: &str) -> bool {
        self.pending.contains_key(topic)
    }

    /// Arm a control, or move one that is already armed onto a new tier.
    ///
    /// A second panel arming the SAME instrument input under a different GUI
    /// topic replaces the first rather than joining it — see the module docs.
    pub fn arm(&mut self, topic: &str, tier: Tier, now_micro_hz: i64, msg: IncomingMessage) {
        self.pending.remove(topic);
        // A control that arms is following the clock, whatever took it from it
        // last time. Clearing this BEFORE the displacement pass matters: this
        // arm may be the one that displaces the panel that displaced it.
        self.displaced.remove(topic);
        self.displace_same_input(topic, tier, &msg);
        self.armed.insert(
            topic.to_string(),
            ArmedControl { tier, slot: tier.slot(now_micro_hz), msg },
        );
    }

    /// Stop a control following the clock. True when it actually was.
    ///
    /// A DISARM RELEASES EVERY PANEL THIS ONE HAD DISPLACED. Nothing is holding
    /// the instrument input any more, so nobody's boxes are being overridden by
    /// it — and a displacement record left standing would be a retained
    /// statement about a clock nothing is following, which is the exact mirror
    /// bug the ledger exists to avoid. The contract's `displacing` would refuse
    /// to publish it anyway; dropping it here keeps the agent's own map from
    /// growing an entry per disarm for the life of the process.
    pub fn disarm(&mut self, topic: &str) -> bool {
        let was_pending = self.pending.remove(topic).is_some();
        self.displaced.remove(topic);
        self.displaced.retain(|_, by| by != topic);
        self.armed.remove(topic).is_some() || was_pending
    }

    /// Every armed control whose tier has turned over since it last spoke.
    ///
    /// The slot is advanced here rather than by the caller, so a control cannot
    /// be handed back twice for one boundary. A tier fires on a CHANGE of slot
    /// and not on a boundary instant: the agent's 1 Hz interval is free-running
    /// rather than phase-locked, and testing for the instant would miss a
    /// 15-minute boundary the first time the two drifted past each other.
    pub fn due(&mut self, now_micro_hz: i64) -> Vec<IncomingMessage> {
        let mut out = Vec::new();
        for entry in self.armed.values_mut() {
            let slot = entry.tier.slot(now_micro_hz);
            if slot == entry.slot {
                continue;
            }
            entry.slot = slot;
            out.push(entry.msg.clone());
        }
        out
    }

    /// The retained document to publish for whatever is armed now. Empty
    /// clears the topic; the contract owns both that and the retain flag.
    pub fn publication(&self) -> (String, Vec<u8>, bool) {
        ArmedLedger::of(self.armed.iter().map(|(topic, entry)| {
            ClockArm::carrying(
                topic,
                entry.tier.word(),
                serde_json::to_value(&entry.msg).unwrap_or(serde_json::Value::Null),
            )
        }))
        // The word carried is the WINNER'S, read out of the live map rather
        // than remembered beside the displacement: the winner can be moved onto
        // another tier after it took the input, and a remembered word would
        // then have the displaced panel reporting a boundary nothing is on.
        // A winner that is no longer armed drops the row inside `displacing`.
        .displacing(self.displaced.iter().filter_map(|(loser, winner)| {
            let entry = self.armed.get(winner)?;
            Some(Displaced::new(loser, winner, entry.tier.word()))
        }))
        .publication()
    }

    /// Take a ledger read off the bus. Entries for controls this agent has
    /// already armed are dropped: a reconnect replays the retained document,
    /// and re-arming what is already ticking would re-fire at the instrument
    /// every time the broker hiccuped.
    pub fn adopt(&mut self, arms: Vec<ClockArm>) -> usize {
        let mut taken = 0;
        for arm in arms {
            if self.armed.contains_key(&arm.topic) {
                continue;
            }
            self.pending.insert(arm.topic.clone(), arm);
            taken += 1;
        }
        taken
    }

    /// The intents still waiting, as owned clones — the caller needs the map
    /// mutable while it resolves them.
    pub fn awaiting(&self) -> Vec<ClockArm> {
        self.pending.values().cloned().collect()
    }

    /// Give up on an intent: vetoed by the tick boxes, or carrying a word this
    /// agent does not accept.
    pub fn abandon(&mut self, topic: &str) -> bool {
        self.pending.remove(topic).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock_ledger::test_support::*;

    /// The whole point: what was armed is on the bus, retained, and reads back.
    #[test]
    fn what_is_armed_survives_being_written_down_and_read_again() {
        let mut ledger = ClockLedger::new();
        ledger.arm("APK.audio/Gui/Bench/Gen1/Freq", Tier::Hour, 0, msg("tod:1h"));
        let (topic, bytes, retain) = ledger.publication();
        assert_eq!(topic, "APK.audio/Komand/Clock/Armed");
        assert!(retain);

        let mut restarted = ClockLedger::new();
        assert_eq!(restarted.adopt(ArmedLedger::read(&bytes)), 1);
        assert_eq!(restarted.pending_count(), 1);
        assert_eq!(restarted.awaiting()[0].word, "tod:1h");
    }

    /// THE LOAD-BEARING ROUND TRIP: the write that armed the control has to come
    /// back as the same write, or a restore sends an instrument something other
    /// than what the operator armed. `extra` is flattened on the wire and the
    /// folded sibling `Input/*` arguments live in it, so this is where a
    /// serialisation change would show as a generator answering with no
    /// amplitude.
    #[test]
    fn the_arming_write_comes_back_the_same_write() {
        let mut ledger = ClockLedger::new();
        let armed = IncomingMessage {
            handler: String::new(),
            komand_handler: Some(crate::models::KomandHandler {
                enable: true,
                komand_type: "set".to_string(),
                sub_path: String::new(),
                command: "Set_Frequency".to_string(),
                input_name: "freq".to_string(),
                converter: "khz_to_hz".to_string(),
                readback: "Get_Frequency".to_string(),
                target: Some("APK.audio/System/Protocols/visa/Device/GEN/33500B/Dev1/Write".to_string()),
                model: Some("33500B".to_string()),
                params: Default::default(),
                asker: None,
            }),
            model: Some("33500B".to_string()),
            device: Some("33500B".to_string()),
            source_topic: "APK.audio/Gui/Bench/Gen1/Freq".to_string(),
            extra: serde_json::json!({ "value": "tod:1h", "amp": 2, "offset": 0 }),
        };
        ledger.arm("APK.audio/Gui/Bench/Gen1/Freq", Tier::Hour, 0, armed.clone());

        let arms = ArmedLedger::read(&ledger.publication().1);
        let back: IncomingMessage = serde_json::from_value(arms[0].message.clone())
            .expect("the snapshot must deserialise back into the write that armed the control");
        let handler = back.komand_handler.expect("the handler survives the ledger");
        assert_eq!(handler.command, "Set_Frequency");
        assert_eq!(handler.input_name, "freq");
        assert_eq!(handler.target.as_deref(), Some(
            "APK.audio/System/Protocols/visa/Device/GEN/33500B/Dev1/Write"));
        assert_eq!(handler.readback, "Get_Frequency");
        // The folded sibling arguments come back too, or the restored write
        // fills fewer placeholders than the one that armed it.
        assert_eq!(back.extra["amp"], 2);
        assert_eq!(back.extra["offset"], 0);
    }

    /// Nothing armed CLEARS the topic rather than leaving a document standing
    /// that describes a generator nobody put on the clock.
    #[test]
    fn disarming_the_last_control_clears_the_ledger() {
        let mut ledger = ClockLedger::new();
        ledger.arm("APK.audio/Gui/a", Tier::Second, 0, msg("tod:1s"));
        assert!(!ledger.publication().1.is_empty());
        assert!(ledger.disarm("APK.audio/Gui/a"));
        assert!(ledger.publication().1.is_empty(), "an empty ledger must clear the topic");
    }

    /// A reconnect replays the retained ledger. Re-adopting what is already
    /// ticking would re-fire at the instrument on every broker hiccup.
    #[test]
    fn a_replayed_ledger_does_not_re_arm_what_is_already_armed() {
        let mut ledger = ClockLedger::new();
        ledger.arm("APK.audio/Gui/a", Tier::Second, 0, msg("tod:1s"));
        let arms = ArmedLedger::read(&ledger.publication().1);
        assert_eq!(ledger.adopt(arms), 0);
        assert_eq!(ledger.pending_count(), 0);
    }

    /// The defect, as a test: a tier that has turned over speaks, one that has
    /// not stays quiet, and neither speaks twice for one boundary.
    #[test]
    fn a_tier_fires_on_a_change_of_slot_and_never_twice_for_one() {
        let mut ledger = ClockLedger::new();
        // 13:49:33.500 as the encoded quantity the clock hands out.
        let at = 13_049_033_500i64;
        ledger.arm("APK.audio/Gui/a", Tier::Minute, at, msg("tod:1m"));
        assert!(ledger.due(at).is_empty(), "the arming write already spoke for this slot");
        assert!(ledger.due(at + 1_000).is_empty(), "one second later is the same minute");
        assert_eq!(ledger.due(13_050_000_000).len(), 1, "13:50:00 is a new minute");
        assert!(ledger.due(13_050_001_000).is_empty(), "and it does not speak again for it");
    }
}
