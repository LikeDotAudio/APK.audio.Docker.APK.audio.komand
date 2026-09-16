// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! What is following the clock, and how it survives this process ending.
//!
//! OWNS the live map of armed controls, the intents restored off the bus at
//! connect, and the rule that decides whether a restored intent is still what
//! the operator wants. It holds no MQTT client and sends no SCPI: `mqtt.rs`
//! subscribes, publishes and fires; `time_of_day.rs` owns the vocabulary and
//! the clock; this decides who is due and who may come back.
//!
//! WHY A RESTORE NEEDS A VETO. The ledger is the AGENT's record. The tick
//! boxes are the OPERATOR's, retained on `<topic>/Tick/<tier>` — their own
//! topics, bound to no `komand_handler`, which is why KOMAND may read them
//! without the retained-command question arising at all. The two can disagree
//! exactly once: the operator unticks while the agent is down, the arming word
//! goes out non-retained and is lost, and the ledger comes back saying armed.
//! Restoring on the ledger alone would put an instrument back on the clock
//! after somebody took it off, which is the reported defect with its sign
//! flipped. So the boxes veto, and ABSENCE OF BOXES IS NOT A VETO — the
//! nineteenth frequency preset arms with a bare `tod` and has no tick boxes at
//! all, so a veto needs positive evidence of unticking rather than an absence
//! of evidence of ticking.
//!
//! ONE INSTRUMENT INPUT FOLLOWS ONE CLOCK, AND THE LAST ARM IS THE ONE THAT
//! HOLDS. Every generator on this bench is drawn TWICE from one template — once
//! under `1_Instruments/` and once under `7_Device_Consoles/` — with byte-identical
//! `komand_handler` blocks and two different GUI topics. The map below is keyed
//! by topic, so before PLAN-1027.01 both panels could arm the same knob at two
//! different tiers, `due()` handed back two writes for one instrument at two
//! cadences with no ordering between them, and neither `Arm::Off` could reach
//! the other because `disarm` is by topic too.
//!
//! The ruling is that the SECOND ARM REPLACES THE FIRST, whichever panel it came
//! from: the hardware has one frequency, so the ledger is a map of INSTRUMENT
//! INPUTS wearing topics as keys, not a map of widgets. The cost is that a
//! displaced panel goes on drawing ticked boxes at a tier that is no longer
//! live, and the replacement is ANNOUNCED by name on both topics in the
//! `🕰️  [KOMAND TIME]` line `arm` prints. `PLAN-955.02` is the same keying
//! defect reached from the other side.
//!
//! AND THE LOSER IS NAMED ON THE LEDGER, BECAUSE THE AGENT MUST NOT CLEAR THE
//! OPERATOR'S BOXES. PLAN-1027.01 accepted the stale boxes knowingly, putting
//! the fact in the log because the log was the only place it could go; a log
//! line on a headless agent is not something an operator reads, so the fact now
//! rides the retained `ArmedLedger` as `displaced` and `ClockSync.jsx` draws it
//! (PLAN-3303.01).
//!
//! The other opening was for this agent to publish `false` over the displaced
//! panel's four tick topics, and it is REJECTED. The boxes are the OPERATOR's
//! record, bound to no `komand_handler` — which is precisely the property that
//! lets KOMAND read them without the retained-command refusal applying — and an
//! agent that writes them becomes an author of the state it is supposed to be
//! obeying. The veto above would then be asking a question it had answered
//! itself, and the ticks-only restore of PLAN-810.01 would re-arm from the
//! agent's own erasure. Saying who lost costs a field; clearing the boxes costs
//! the only independent record on the bus.
//!
//! A DISPLACEMENT IS TRUE ONLY WHILE SOMETHING ELSE HOLDS THE INPUT. It is
//! dropped when the winner disarms, re-pointed when the winner is itself
//! displaced, and cleared for a control the moment that control arms again —
//! and the contract refuses to publish one whose winner is not in `armed`, so a
//! record that outlived its cause cannot reach the bus even if this map grew
//! one.
//!
//! WHAT COUNTS AS THE SAME INPUT is `instrument_input`: the VISA `Write` target,
//! the command on it, and the placeholder the value fills. A write carrying no
//! handler or no target is not attributed to any instrument and displaces
//! nothing — guessing would silently disarm a control this agent cannot even
//! name.

use crate::models::IncomingMessage;
use crate::time_of_day::{read_arm, Arm, Tier};
use apkaudio_contracts::komand_clock::{ArmedLedger, ClockArm, Displaced};
use std::collections::HashMap;

/// How long to let the broker's retained replay land before deciding whether a
/// restored arm is still wanted.
///
/// THE VETO NEEDS A COMPLETE VIEW OR IT IS A COIN TOSS. A control has four tick
/// boxes, each retained on its own topic, and they arrive from the broker in no
/// order at all beside the ledger itself. Asking *is any box ticked* halfway
/// through that burst can see one `false` and none of the `true`s — and would
/// then drop an arm the operator never touched, which is the reported defect
/// wearing the opposite sign. So the intents are taken at connect and SETTLED
/// once, after the flood.
///
/// Three seconds: long enough for a retained `APK.audio/Gui/#` replay of a few
/// thousand messages on a broker beside the agent, short enough that a
/// generator is not visibly stale before it comes back. It is a settle window
/// and not a poll — nothing repeats on it.
pub const RESTORE_SETTLE: std::time::Duration = std::time::Duration::from_secs(3);

/// The leaf a `ClockSync` tick box publishes its retained boolean under —
/// `<control topic>/Tick/<tier id>`.
///
/// THE ONE STRING THIS MODULE SHARES WITH THE WIDGET, and it is deliberately
/// the only one: the tier ids below it (`second`, `minute`, `quarter`, `hour`)
/// and the rule that the finest ticked tier wins are the widget's, and a copy
/// of them here would be a fifth statement of a vocabulary that already has
/// four and a lane holding them together. This asks one question — *is ANY box
/// under this control still ticked* — which needs the prefix and nothing else.
/// `check.sh clocksync` holds it to `ClockSync.jsx`.
pub const TICK_LEAF: &str = "Tick";

/// WHICH INSTRUMENT INPUT A WRITE LANDS ON — the VISA `Write` topic, the command
/// sent on it, and the placeholder the value fills. Two controls agreeing on all
/// three are the same knob on the same box, whatever panel drew them and
/// whatever GUI topic they arrived under.
///
/// `None` when the write carries no `komand_handler`, or a handler with no
/// `target`. Such an arm cannot be attributed to an instrument, so it displaces
/// nothing and is displaced by nothing — it stays keyed by its topic alone,
/// exactly as every arm was before PLAN-1027.01.
///
/// The three fields are the ones `Generator.json` duplicates verbatim across the
/// two panels; `converter` and `readback` are deliberately not in the key,
/// because two panels disagreeing about those are still writing one knob and the
/// second arm's whole message is what gets replayed anyway.
fn instrument_input(msg: &IncomingMessage) -> Option<(&str, &str, &str)> {
    handler_input(msg.komand_handler.as_ref()?)
}

/// The same three fields taken straight off a cached `/config`, for the connect
/// path — which knows the handler for a control long before any write for it
/// exists.
fn handler_input(handler: &crate::models::KomandHandler) -> Option<(&str, &str, &str)> {
    let target = handler.target.as_deref()?;
    Some((target, handler.command.as_str(), handler.input_name.as_str()))
}

/// An owned copy of an input key, for the two call sites that have to hold one
/// across a mutation of the maps it was read from.
fn owned_input(key: (&str, &str, &str)) -> (String, String, String) {
    (key.0.to_string(), key.1.to_string(), key.2.to_string())
}

/// The same question asked of a ledger entry read back off the bus, whose write
/// is still an un-deserialised snapshot. A snapshot this build cannot read is
/// `None` — the same answer a missing handler gets, and for the same reason.
fn snapshot_instrument_input(message: &serde_json::Value) -> Option<(String, String, String)> {
    let msg: IncomingMessage = serde_json::from_value(message.clone()).ok()?;
    instrument_input(&msg).map(owned_input)
}

/// One armed control: which tier it speaks on, the interval it last spoke in,
/// and the message that armed it — replayed with a fresh value on every fire.
pub struct ArmedControl {
    tier: Tier,
    slot: i64,
    msg: IncomingMessage,
}

/// What to do with an arm read back off the bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restore {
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

/// Is any tick box under this control still ticked?
///
/// `None` when the control has no tick boxes on the bus at all — no opinion,
/// which is not the same as unticked and must not be read as one.
///
/// The truthiness test is `is_truthy_trigger`'s, the agent's one reader of a
/// two-state payload, and not a second list beside it: a broker really does
/// retain a bare `on`, and the widget's own `oaClockTicked` reads exactly those
/// words (PLAN-11.04, PLAN-727.01).
pub fn any_box_ticked<'a, I>(topic: &str, gui_values: I) -> Option<bool>
where
    I: IntoIterator<Item = (&'a String, &'a serde_json::Value)>,
{
    ticked_leaves(topic, gui_values).map(|on| !on.is_empty())
}

/// WHICH TIER THE BOXES ARE ASKING FOR — the finest one that is ticked.
///
/// `None` when the control has no tick boxes on the bus, when every box is
/// clear, and when the only ticked leaves are not tiers this build knows. The
/// last of those is the same refusal `read_arm` makes of a word it never
/// learned, taken one layer earlier: guessing a tier from a leaf spelled by a
/// newer widget would arm an instrument on a boundary nobody asked for.
///
/// THE RANKING IS `Tier::ALL`'s ORDER and not a number here, so there is one
/// place to get it wrong rather than two. `armFor` in `ClockSync.jsx` is the
/// same reduction over the same set; `check.sh clocksync` holds the two to each
/// other.
pub fn finest_ticked_tier<'a, I>(topic: &str, gui_values: I) -> Option<Tier>
where
    I: IntoIterator<Item = (&'a String, &'a serde_json::Value)>,
{
    let on = ticked_leaves(topic, gui_values)?;
    Tier::ALL.into_iter().find(|tier| on.iter().any(|leaf| *leaf == tier.id()))
}

/// IS THIS PARTICULAR TIER'S BOX TICKED — which is a different question from
/// which tier won, and the difference is the whole of `PLAN-810.02`.
///
/// `finest_ticked_tier` answers what the control's own topic is armed with. A
/// tier with a [`Tier::companion_input`] arms a second leaf as well, and it does
/// so whether or not it won: an hour box ticked beside a second box gives the
/// frequency to the second and the waveform to the hour. Asking the finest here
/// would leave the waveform standing still on exactly the bench that ticked
/// both.
///
/// `None` when the control has no tick boxes on the bus at all, on the same
/// terms as [`any_box_ticked`] — no opinion is not the same as unticked.
pub fn tier_ticked<'a, I>(topic: &str, tier: Tier, gui_values: I) -> Option<bool>
where
    I: IntoIterator<Item = (&'a String, &'a serde_json::Value)>,
{
    ticked_leaves(topic, gui_values).map(|on| on.iter().any(|leaf| *leaf == tier.id()))
}

/// The leaves of this control's ticked boxes, or `None` when it has no boxes.
///
/// The empty vector and `None` are DIFFERENT ANSWERS and both callers depend on
/// it: every box clear is a veto, and no boxes at all is no opinion — the
/// nineteenth frequency preset arms with a bare `tod` and publishes none.
fn ticked_leaves<'a, I>(topic: &str, gui_values: I) -> Option<Vec<&'a str>>
where
    I: IntoIterator<Item = (&'a String, &'a serde_json::Value)>,
{
    let prefix = format!("{topic}/{TICK_LEAF}/");
    let mut seen = false;
    let mut on = Vec::new();
    for (t, v) in gui_values {
        let Some(leaf) = t.strip_prefix(&prefix) else { continue };
        if leaf.is_empty() || leaf.contains('/') {
            continue;
        }
        seen = true;
        if crate::mqtt::is_truthy_trigger(v) {
            on.push(leaf);
        }
    }
    if seen {
        Some(on)
    } else {
        None
    }
}

/// The whole restore decision, as one pure function so it can be tested
/// without a broker, a browser or an instrument.
pub fn verdict(word: &str, boxes_ticked: Option<bool>) -> Restore {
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

/// The agent's live arming state plus whatever it read back off the bus and
/// has not been able to act on yet.
#[derive(Default)]
pub struct ClockLedger {
    /// Armed and ticking, keyed by the GUI topic that armed it.
    armed: HashMap<String, ArmedControl>,
    /// Read off the retained ledger and not yet restorable — the handler for
    /// the topic has not arrived and the entry carried no snapshot of it.
    /// Kept rather than dropped: a browser opening the panel later publishes
    /// the config, and the arm comes back then.
    pending: HashMap<String, ClockArm>,
    /// WHO LOST, keyed by the loser's GUI topic, valued by the topic that took
    /// the instrument input. This is the agent's answer to the cost
    /// PLAN-1027.01 accepted knowingly: the displaced panel goes on drawing
    /// ticked boxes and the log line was the only place that fact could be put.
    /// It rides the retained ledger now, so the widget can draw it — see the
    /// module docs for why the agent does not simply clear the boxes instead.
    /// PLAN-3303.01.
    displaced: HashMap<String, String>,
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
    fn displace_same_input(&mut self, topic: &str, tier: Tier, msg: &IncomingMessage) {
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

    /// Take the intents the LEDGER cannot carry: a box ticked while this agent
    /// was not running.
    ///
    /// THE SYMMETRIC HALF OF PLAN-736.01, and the one nobody had said out loud.
    /// The arming word is published NON-retained — it has to be, because KOMAND
    /// refuses a retained value on a bound topic as state rather than a command
    /// — so a tick made while this process was down was shouted at nobody. The
    /// box is retained and comes back ticked; the ledger has no entry for that
    /// control, because the agent that would have written one was not there.
    /// The result is the exact face of the reported defect reached by the other
    /// road: a ticked box over a generator that is not following the clock, and
    /// an instrument emitting a perfectly valid frequency that has stopped
    /// changing.
    ///
    /// A CONFIG IS REQUIRED AND A LEDGER ENTRY IS DISQUALIFYING. Without a
    /// config this agent does not know which instrument the box is about, and a
    /// pending intent it can never resolve is a leak; with a ledger entry the
    /// restore path already owns the decision, and `verdict` is where the
    /// operator's boxes get their VETO rather than a second vote.
    ///
    /// IT READS THE BOXES AND NEVER THE CONTROL'S OWN RETAINED VALUE. The
    /// boxes are bound to no `komand_handler`, which is why they may be read at
    /// all; the control's own topic carries commands, and reading a retained
    /// one — even only to disagree with it — is the rule this whole agent is
    /// built around.
    ///
    /// Called ONCE per connect, after the retained flood has settled, for the
    /// reason `RESTORE_SETTLE` gives: half the boxes is a coin toss.
    pub fn adopt_ticked_boxes(
        &mut self,
        topic_configs: &HashMap<String, crate::models::KomandHandler>,
        topic_values: &HashMap<String, serde_json::Value>,
    ) -> usize {
        let marker = format!("/{TICK_LEAF}/");
        // The controls that have boxes at all, derived from the retained values
        // rather than from a list: a panel this agent has never seen still
        // publishes its boxes, and a list would have to be kept in step with
        // every frame in the tree.
        let mut controls: Vec<&str> = Vec::new();
        for topic in topic_values.keys() {
            let Some(cut) = topic.rfind(&marker) else { continue };
            let leaf = &topic[cut + marker.len()..];
            if leaf.is_empty() || leaf.contains('/') || cut == 0 {
                continue;
            }
            let base = &topic[..cut];
            if !controls.contains(&base) {
                controls.push(base);
            }
        }
        // SORTED, because the retained values arrive in a HashMap and both
        // panels' boxes are in it. With the collapse below, the order decides
        // WHICH panel's tier survives a restart, and a restart that lands on a
        // different answer each time is not a bench anybody can debug.
        controls.sort_unstable();

        // The instrument inputs already spoken for, so a box-derived intent
        // cannot become the second arm on a knob (PLAN-1027.01). Read from the
        // CONFIG rather than from a write, because a box ticked while the agent
        // was down has no write behind it at all.
        let mut claimed: Vec<(String, String, String)> = self
            .armed
            .values()
            .filter_map(|entry| instrument_input(&entry.msg))
            .map(owned_input)
            .collect();
        claimed.extend(
            self.pending.values().filter_map(|arm| snapshot_instrument_input(&arm.message)),
        );

        let mut taken = 0;
        for base in &controls {
            let base = *base;
            if self.armed.contains_key(base) || self.pending.contains_key(base) {
                continue;
            }
            let Some(handler) = topic_configs.get(base) else { continue };
            let Some(tier) = finest_ticked_tier(base, topic_values.iter()) else { continue };
            let key = handler_input(handler).map(owned_input);
            if let Some(key) = &key {
                if claimed.contains(key) {
                    eprintln!(
                        "   🕰️  [KOMAND TIME] {base} has ticked boxes asking for '{}' on {} {}/{},                          and that instrument input is already following the clock from another                          panel — not arming it a second time. Its boxes are stale (PLAN-1027.01)",
                        tier.word(), key.0, key.1, key.2,
                    );
                    continue;
                }
            }
            self.pending.insert(base.to_string(), ClockArm::new(base, tier.word()));
            if let Some(key) = key {
                claimed.push(key);
            }
            taken += 1;
        }

        // THE SECOND ARM ONE TICK BOX CARRIES (PLAN-810.02).
        //
        // The hour box arms the control's frequency AND a waveform on a leaf
        // below it, and the leaf has no boxes of its own — so the loop above,
        // which finds controls BY their boxes, could never see it. Before this,
        // a bench that ticked the hour while the agent was down came back with
        // the frequency stepping and the waveform frozen, under a caption that
        // said it rotates: a partial restore, which is worse than none because
        // nothing about it looks wrong.
        //
        // The leaf is not named here and no constant crosses the seam for it.
        // A cached config one level under the control whose `input_name` is the
        // tier's companion IS that arm, which is a fact already on the bus.
        for base in &controls {
            let base = *base;
            for tier in Tier::ALL {
                let Some(input) = tier.companion_input() else { continue };
                // This tier's OWN box, not the finest — see `tier_ticked`.
                if tier_ticked(base, tier, topic_values.iter()) != Some(true) {
                    continue;
                }
                let mut leaves: Vec<&String> = topic_configs
                    .iter()
                    .filter(|(topic, cfg)| {
                        topic
                            .strip_prefix(base)
                            .and_then(|rest| rest.strip_prefix('/'))
                            .is_some_and(|leaf| !leaf.is_empty() && !leaf.contains('/'))
                            && cfg.input_name == input
                    })
                    .map(|(topic, _)| topic)
                    .collect();
                // Sorted for the same reason `controls` is: a HashMap's order
                // must not decide what a restart arms.
                leaves.sort_unstable();
                for topic in leaves {
                    if self.armed.contains_key(topic) || self.pending.contains_key(topic) {
                        continue;
                    }
                    let handler = &topic_configs[topic];
                    let key = handler_input(handler).map(owned_input);
                    if key.as_ref().is_some_and(|key| claimed.contains(key)) {
                        eprintln!(
                                "   🕰️  [KOMAND TIME] {topic} is the {} arm of {base} and that instrument                                  input is already following the clock from another panel — not arming                                  it a second time (PLAN-1027.01)",
                            input,
                        );
                        continue;
                    }
                    self.pending.insert(topic.clone(), ClockArm::new(topic, tier.word()));
                    if let Some(key) = key {
                        claimed.push(key);
                    }
                    taken += 1;
                }
            }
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

/// Write down what is armed, retained, so this process ending does not undo it.
///
/// Called on EVERY change and never on a timer: the document is small, the
/// broker keeps the last one, and a ledger republished on a schedule would be
/// a second thing that can be stale. The topic and the retain flag are the
/// contract's — an empty ledger clears the topic rather than leaving a
/// document standing that describes a generator nobody put on the clock.
pub async fn publish_armed_ledger(client: &rumqttc::AsyncClient, clocks: &ClockLedger) {
    let (topic, bytes, retain) = clocks.publication();
    let n = clocks.armed_count();
    // QoS 1, not 0: this is the record that survives the process, and losing
    // the write that clears it leaves the bus asserting an arm nobody holds.
    if client.publish(&topic, rumqttc::QoS::AtLeastOnce, retain, bytes).await.is_err() {
        eprintln!("   ⚠️  [KOMAND TIME] could not write the armed ledger to {topic} — \
                   the broker is down or reconnecting; the next change rewrites it");
        return;
    }
    if n == 0 {
        eprintln!("   🕰️  [KOMAND TIME] nothing is following the clock — {topic} cleared");
    } else {
        eprintln!("   🕰️  [KOMAND TIME] {n} control(s) following the clock, written to {topic}");
    }
}

/// Put every restorable intent back on the instrument it came from.
///
/// Returns true when the ledger changed and must be rewritten. Cheap and
/// idempotent: on a bench where nothing was armed there is nothing pending and
/// this returns on the first line.
///
/// THE ORDER THINGS ARRIVE IN IS NOT KNOWN, which is why this is called from
/// three places rather than once at connect. The retained ledger, the retained
/// tick boxes and a panel's `/config` all land in whatever order the broker
/// sends them, and a panel that is not open publishes no config at all — so an
/// intent that cannot be resolved yet WAITS rather than being dropped, and a
/// browser opening the panel an hour later completes it.
pub async fn restore_armed_clocks(
    client: &rumqttc::AsyncClient,
    config: &crate::config::Config,
    repo: &crate::repository::KomandRepository,
    clock: &crate::time_of_day::Clock,
    clocks: &mut ClockLedger,
    topic_configs: &HashMap<String, crate::models::KomandHandler>,
    topic_values: &HashMap<String, serde_json::Value>,
) -> bool {
    if clocks.pending_count() == 0 {
        return false;
    }
    let mut changed = false;
    for arm in clocks.awaiting() {
        // The list was taken before the loop, and arming one intent can now drop
        // a sibling in it — the same instrument input adopted twice, once per
        // panel (PLAN-1027.01). Writing that instrument again would be the
        // double write the collapse exists to prevent.
        if !clocks.is_pending(&arm.topic) {
            continue;
        }
        let ticked = any_box_ticked(&arm.topic, topic_values.iter());
        let tier = match verdict(&arm.word, ticked) {
            Restore::Rearm(tier) => tier,
            // THE OPERATOR'S BOXES OUTRANK THE AGENT'S LEDGER. Unticking while
            // this agent was down published an arming word non-retained, which
            // is gone; the retained boxes are what the operator can still see.
            Restore::Unticked => {
                eprintln!("   🕰️  [KOMAND TIME] {} was armed '{}' before the restart and its \
                           tick boxes are all clear now — not re-arming",
                          arm.topic, arm.word);
                changed |= clocks.abandon(&arm.topic);
                continue;
            }
            Restore::UnknownWord => {
                eprintln!("   🕰️  [KOMAND TIME] {} was armed '{}', which this build does not \
                           accept — not re-arming",
                          arm.topic, arm.word);
                changed |= clocks.abandon(&arm.topic);
                continue;
            }
        };

        // A LIVE CONFIG BEATS THE SNAPSHOT. The ledger's copy was written
        // before the restart; a `/config` cached since is what the panel says
        // about the control today, target and model included.
        let mut msg: crate::models::IncomingMessage =
            match serde_json::from_value(arm.message.clone()) {
                Ok(m) => m,
                // No snapshot, or one this build cannot read. A live config can
                // still supply everything except the arming envelope, so an
                // empty one is built around it below.
                Err(_) => crate::models::IncomingMessage {
                    handler: String::new(),
                    komand_handler: None,
                    model: None,
                    device: None,
                    source_topic: String::new(),
                    extra: serde_json::json!({ "value": arm.word.clone() }),
                },
            };
        // The armed control's own topic, whether the snapshot round-tripped or
        // was rebuilt: a clock tick that refuses must name the control it is
        // ticking for, exactly as a press does. PLAN-1113.01.
        msg.source_topic = arm.topic.clone();
        if let Some(live) = topic_configs.get(&arm.topic) {
            msg.model = live.model.clone();
            msg.device = live.model.clone();
            msg.komand_handler = Some(live.clone());
        }
        let Some(handler) = msg.komand_handler.clone() else {
            // Nothing on this bench knows what instrument this control drives
            // yet. Left pending on purpose — see the header.
            continue;
        };

        // THE SAME REFUSAL THE ARMING WRITE MAKES, made again on the way back.
        // `tod` on an amplitude control has no answer, and a ledger is not a
        // way round a rule the operator could not get round.
        if clock.value_for_input(&handler.input_name).is_none() {
            eprintln!("   🕰️  [KOMAND TIME] {} was armed on input '{}' — the clock has \
                       nothing to say to that input; refused",
                      arm.topic, handler.input_name);
            changed |= clocks.abandon(&arm.topic);
            continue;
        }

        // WITH ITS READBACK, like the arming write and for the same reason: the
        // panel gets one honest answer about what actually stuck. And it FIRES
        // rather than waiting for the next boundary — an hour-tier control that
        // came back silent would be a ticked box over a stale tone, which is
        // the defect this whole path exists to end.
        // IT DOES NOT NAME A SOURCE, because it now has two. An intent reaches
        // here off the retained ledger OR off a tick box made while this agent
        // was down and named in no ledger at all (PLAN-810.01); the line that
        // adopted it already said which, and a restore line asserting "from the
        // ledger" was wrong for half of them.
        eprintln!("   🕰️  [KOMAND TIME] {} is following the clock again every {} on '{}' — \
                   restored at connect, without anybody touching the box",
                  arm.topic, tier.word(), handler.input_name);
        crate::mqtt::send_time_of_day(client, config, repo, clock, &msg, true).await;
        clocks.arm(&arm.topic, tier, clock.micro_hz(), msg);
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(word: &str) -> IncomingMessage {
        IncomingMessage {
            handler: String::new(),
            komand_handler: None,
            model: None,
            device: None,
            source_topic: String::new(),
            extra: serde_json::json!({ "value": word }),
        }
    }

    /// A write that names an instrument input, the way both panels' copies of
    /// `Generator.json` do — identical handler, different GUI topic.
    fn msg_for(word: &str, target: &str, command: &str, input: &str) -> IncomingMessage {
        IncomingMessage {
            komand_handler: Some(crate::models::KomandHandler {
                enable: true,
                komand_type: "set".to_string(),
                sub_path: String::new(),
                command: command.to_string(),
                input_name: input.to_string(),
                converter: String::new(),
                readback: String::new(),
                target: Some(target.to_string()),
                model: Some("33500B".to_string()),
                params: Default::default(),
            }),
            ..msg(word)
        }
    }

    const GEN1: &str = "APK.audio/System/Protocols/visa/Device/GEN/33500B/Dev1/Write";
    const INSTRUMENTS: &str =
        "APK.audio/Gui/Gui_Frames/1_Instruments/left_100/3_Generator/33500B_Dev1/0_output/Time_Of_Day";
    const CONSOLE: &str =
        "APK.audio/Gui/Gui_Frames/7_Device_Consoles/33500B_Dev1/0_output/Time_Of_Day";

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

    /// The boxes are read by prefix, one level deep, and a neighbouring control
    /// whose topic merely starts the same way is not this control's evidence.
    #[test]
    fn the_boxes_are_this_controls_own_and_one_level_deep() {
        let t = |s: &str| s.to_string();
        let on = serde_json::json!(true);
        let off = serde_json::json!(false);

        let values = [
            (t("APK.audio/Gui/Gen1/Freq/Tick/second"), off.clone()),
            (t("APK.audio/Gui/Gen1/Freq/Tick/hour"), on.clone()),
        ];
        let borrowed: Vec<(&String, &serde_json::Value)> = values.iter().map(|(k, v)| (k, v)).collect();
        assert_eq!(any_box_ticked("APK.audio/Gui/Gen1/Freq", borrowed.clone()), Some(true));

        // A sibling's boxes are not this control's.
        assert_eq!(any_box_ticked("APK.audio/Gui/Gen1/Amp", borrowed.clone()), None);

        // Anything deeper than one leaf is not a tick box.
        let deep = [(t("APK.audio/Gui/Gen1/Freq/Tick/second/extra"), on.clone())];
        let deep: Vec<(&String, &serde_json::Value)> = deep.iter().map(|(k, v)| (k, v)).collect();
        assert_eq!(any_box_ticked("APK.audio/Gui/Gen1/Freq", deep), None);
    }

    fn handler() -> crate::models::KomandHandler {
        crate::models::KomandHandler {
            enable: true,
            komand_type: "set".to_string(),
            sub_path: String::new(),
            command: "Set_Frequency".to_string(),
            input_name: "freq".to_string(),
            converter: "khz_to_hz".to_string(),
            readback: "Get_Frequency".to_string(),
            target: None,
            model: None,
            params: Default::default(),
        }
    }

    fn values(pairs: &[(&str, serde_json::Value)]) -> HashMap<String, serde_json::Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    /// THE FINEST TICKED TIER WINS, which is `armFor`'s rule stated on this
    /// side. A control meant to move every second is not also standing still
    /// for an hour.
    #[test]
    fn the_finest_ticked_box_is_the_tier_that_wins() {
        let v = values(&[
            ("APK.audio/Gui/a/Tick/hour", serde_json::json!(true)),
            ("APK.audio/Gui/a/Tick/quarter", serde_json::json!(true)),
            ("APK.audio/Gui/a/Tick/second", serde_json::json!(false)),
        ]);
        assert_eq!(finest_ticked_tier("APK.audio/Gui/a", v.iter()), Some(Tier::Quarter));
    }

    /// Every box clear is not a tier, and neither is no boxes at all — the two
    /// differ for `any_box_ticked`'s veto and agree here.
    #[test]
    fn no_ticked_box_asks_for_no_tier() {
        let clear = values(&[("APK.audio/Gui/a/Tick/hour", serde_json::json!(false))]);
        assert_eq!(finest_ticked_tier("APK.audio/Gui/a", clear.iter()), None);
        assert_eq!(finest_ticked_tier("APK.audio/Gui/a", HashMap::new().iter()), None);
    }

    /// A leaf this build does not know is refused rather than guessed at — the
    /// same answer `read_arm` gives a word it never learned.
    #[test]
    fn a_box_under_a_tier_this_build_never_learned_arms_nothing() {
        let v = values(&[("APK.audio/Gui/a/Tick/fortnight", serde_json::json!(true))]);
        assert_eq!(finest_ticked_tier("APK.audio/Gui/a", v.iter()), None);
    }

    /// THE WHOLE PLAN, AS A TEST. The operator ticked a box while the agent was
    /// down: the arming word went out non-retained and was lost, the retained
    /// box came back ticked, and the ledger has no entry at all for the control
    /// because the agent that would have written one was not there.
    #[test]
    fn a_box_ticked_while_the_agent_was_down_becomes_a_pending_arm() {
        let mut ledger = ClockLedger::new();
        let configs: HashMap<String, crate::models::KomandHandler> =
            [("APK.audio/Gui/Gen1/Freq".to_string(), handler())].into_iter().collect();
        let v = values(&[
            ("APK.audio/Gui/Gen1/Freq/Tick/minute", serde_json::json!(true)),
            ("APK.audio/Gui/Gen1/Freq/Tick/second", serde_json::json!(false)),
        ]);

        assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 1);
        assert_eq!(ledger.awaiting()[0].word, "tod:1m");
        // And the intent it produced survives the veto it is about to be asked
        // for: the boxes that made it are the boxes that judge it.
        assert_eq!(verdict("tod:1m", any_box_ticked("APK.audio/Gui/Gen1/Freq", v.iter())),
                   Restore::Rearm(Tier::Minute));
    }

    fn shape_handler() -> crate::models::KomandHandler {
        crate::models::KomandHandler {
            command: "Set_Function_Shape".to_string(),
            input_name: "shape".to_string(),
            converter: String::new(),
            readback: "Get_Function_Shape".to_string(),
            ..handler()
        }
    }

    /// THE OTHER HALF OF THE SAME TICK BOX (PLAN-810.02). The waveform arm hangs
    /// on a leaf that has no boxes of its own, so the control-finding loop —
    /// which finds controls BY their boxes — can never see it. Before this it
    /// came back frozen while the frequency stepped, under a caption saying it
    /// rotates.
    #[test]
    fn the_hour_box_also_arms_the_waveform_leaf_below_the_control() {
        let mut ledger = ClockLedger::new();
        let configs: HashMap<String, crate::models::KomandHandler> = [
            ("APK.audio/Gui/Gen1/Freq".to_string(), handler()),
            ("APK.audio/Gui/Gen1/Freq/Shape".to_string(), shape_handler()),
        ]
        .into_iter()
        .collect();
        let v = values(&[("APK.audio/Gui/Gen1/Freq/Tick/hour", serde_json::json!(true))]);

        assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 2);
        let mut words: Vec<(String, String)> = ledger
            .awaiting()
            .into_iter()
            .map(|arm| (arm.topic, arm.word))
            .collect();
        words.sort();
        assert_eq!(
            words,
            vec![
                ("APK.audio/Gui/Gen1/Freq".to_string(), "tod:1h".to_string()),
                ("APK.audio/Gui/Gen1/Freq/Shape".to_string(), "tod:1h".to_string()),
            ]
        );
    }

    /// THE HOUR BOX CARRIES THE WAVEFORM WHETHER OR NOT IT WON, which is the
    /// sentence beside `toggle` in `ClockSync.jsx` and the reason this asks
    /// `tier_ticked` and never `finest_ticked_tier`. A second box beside the
    /// hour takes the frequency and leaves the shape exactly where it was.
    #[test]
    fn an_hour_box_that_lost_the_frequency_still_owns_the_waveform() {
        let mut ledger = ClockLedger::new();
        let configs: HashMap<String, crate::models::KomandHandler> = [
            ("APK.audio/Gui/Gen1/Freq".to_string(), handler()),
            ("APK.audio/Gui/Gen1/Freq/Shape".to_string(), shape_handler()),
        ]
        .into_iter()
        .collect();
        let v = values(&[
            ("APK.audio/Gui/Gen1/Freq/Tick/hour", serde_json::json!(true)),
            ("APK.audio/Gui/Gen1/Freq/Tick/second", serde_json::json!(true)),
        ]);

        assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 2);
        let words: HashMap<String, String> = ledger
            .awaiting()
            .into_iter()
            .map(|arm| (arm.topic, arm.word))
            .collect();
        assert_eq!(words["APK.audio/Gui/Gen1/Freq"], "tod:1s");
        assert_eq!(words["APK.audio/Gui/Gen1/Freq/Shape"], "tod:1h");
    }

    /// A LEAF IS NOT A SECOND ARM JUST FOR BEING A LEAF. The pairing is stated
    /// once, as `Tier::companion_input`, and a config below the control whose
    /// input the clock does not answer is left alone — `value_for_input` would
    /// refuse it later, and an intent that can only be refused is the leak
    /// `a_ticked_box_with_no_config_is_not_adopted` is about.
    #[test]
    fn a_leaf_the_hour_does_not_arm_is_not_adopted() {
        let mut ledger = ClockLedger::new();
        let amp = crate::models::KomandHandler {
            command: "Set_Amplitude".to_string(),
            input_name: "amp".to_string(),
            ..handler()
        };
        let configs: HashMap<String, crate::models::KomandHandler> = [
            ("APK.audio/Gui/Gen1/Freq".to_string(), handler()),
            ("APK.audio/Gui/Gen1/Freq/Amp".to_string(), amp),
        ]
        .into_iter()
        .collect();
        let v = values(&[("APK.audio/Gui/Gen1/Freq/Tick/hour", serde_json::json!(true))]);

        assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 1);
        assert_eq!(ledger.awaiting()[0].topic, "APK.audio/Gui/Gen1/Freq");
        // And the clock agrees: `shape` is answered, `amp` is not.
        assert!(crate::time_of_day::Tier::Hour.companion_input().is_some());
    }

    /// Only the tier that has one gets a second arm, and only when its own box
    /// is ticked. A minute box arms the frequency and nothing else.
    #[test]
    fn a_tier_with_no_companion_arms_only_the_control() {
        let mut ledger = ClockLedger::new();
        let configs: HashMap<String, crate::models::KomandHandler> = [
            ("APK.audio/Gui/Gen1/Freq".to_string(), handler()),
            ("APK.audio/Gui/Gen1/Freq/Shape".to_string(), shape_handler()),
        ]
        .into_iter()
        .collect();
        let v = values(&[("APK.audio/Gui/Gen1/Freq/Tick/minute", serde_json::json!(true))]);

        assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 1);
        assert_eq!(ledger.awaiting()[0].topic, "APK.audio/Gui/Gen1/Freq");
        assert_eq!(tier_ticked("APK.audio/Gui/Gen1/Freq", Tier::Hour, v.iter()), Some(false));
    }

    /// NO CONFIG, NO INTENT. Without one this agent does not know which
    /// instrument the box is about, and a pending entry it can never resolve is
    /// a leak rather than a restore.
    #[test]
    fn a_ticked_box_with_no_config_is_not_adopted() {
        let mut ledger = ClockLedger::new();
        let v = values(&[("APK.audio/Gui/Gen1/Freq/Tick/hour", serde_json::json!(true))]);
        assert_eq!(ledger.adopt_ticked_boxes(&HashMap::new(), &v), 0);
        assert_eq!(ledger.pending_count(), 0);
    }

    /// THE LEDGER OUTRANKS THE BOXES WHERE IT HAS AN OPINION. An entry already
    /// pending owns the restore decision — `verdict` is where the boxes get a
    /// VETO, and adopting the same control twice would give them a second vote
    /// that cannot be vetoed at all.
    #[test]
    fn a_control_the_ledger_already_names_is_not_adopted_again() {
        let configs: HashMap<String, crate::models::KomandHandler> =
            [("APK.audio/Gui/a".to_string(), handler())].into_iter().collect();
        let v = values(&[("APK.audio/Gui/a/Tick/second", serde_json::json!(true))]);

        let mut pending = ClockLedger::new();
        pending.adopt(vec![ClockArm::new("APK.audio/Gui/a", "tod:1h")]);
        assert_eq!(pending.adopt_ticked_boxes(&configs, &v), 0);
        assert_eq!(pending.awaiting()[0].word, "tod:1h", "the ledger's word, not the box's");

        // And one that is already ticking is not re-armed either: that would
        // re-fire at the instrument on every reconnect.
        let mut live = ClockLedger::new();
        live.arm("APK.audio/Gui/a", Tier::Hour, 0, msg("tod:1h"));
        assert_eq!(live.adopt_ticked_boxes(&configs, &v), 0);
    }

    /// The boxes are found by the same one-level rule `any_box_ticked` reads
    /// them by, so a topic that merely contains the leaf is not a control.
    #[test]
    fn adoption_finds_controls_by_the_same_one_level_rule() {
        let mut ledger = ClockLedger::new();
        let configs: HashMap<String, crate::models::KomandHandler> =
            [("APK.audio/Gui/a".to_string(), handler()),
             ("APK.audio/Gui/a/Tick".to_string(), handler())].into_iter().collect();
        let v = values(&[
            ("APK.audio/Gui/a/Tick/second/extra", serde_json::json!(true)),
            ("APK.audio/Gui/a/Tick/hour", serde_json::json!(true)),
        ]);
        assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 1);
        assert_eq!(ledger.awaiting()[0].topic, "APK.audio/Gui/a");
    }

    /// A broker really does retain a bare `on`, and reading it as untrue is the
    /// mirror bug — the reason this asks `is_truthy_trigger` rather than a list
    /// of its own. PLAN-727.01 is the same defect on the widget's side.
    #[test]
    fn a_retained_bare_on_is_a_ticked_box() {
        let values = [("APK.audio/Gui/a/Tick/second".to_string(), serde_json::json!("on"))];
        let borrowed: Vec<(&String, &serde_json::Value)> = values.iter().map(|(k, v)| (k, v)).collect();
        assert_eq!(any_box_ticked("APK.audio/Gui/a", borrowed), Some(true));
    }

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

    /// Step 4 of PLAN-1027.01: the connect path CAN reach the same pair on its
    /// own. Both panels' tick boxes are retained on the bus with no browser
    /// open, so a restart adopts two intents for one knob unless the config
    /// says they are one knob.
    #[test]
    fn two_panels_ticked_boxes_adopt_one_intent_for_one_instrument_input() {
        let handler = crate::models::KomandHandler {
            enable: true,
            komand_type: "set".to_string(),
            sub_path: String::new(),
            command: "Set_Frequency".to_string(),
            input_name: "freq".to_string(),
            converter: String::new(),
            readback: String::new(),
            target: Some(GEN1.to_string()),
            model: Some("33500B".to_string()),
            params: Default::default(),
        };
        let configs = HashMap::from([
            (INSTRUMENTS.to_string(), handler.clone()),
            (CONSOLE.to_string(), handler),
        ]);
        let values = HashMap::from([
            (format!("{INSTRUMENTS}/Tick/second"), serde_json::json!(true)),
            (format!("{CONSOLE}/Tick/hour"), serde_json::json!(true)),
        ]);

        let mut ledger = ClockLedger::new();
        assert_eq!(ledger.adopt_ticked_boxes(&configs, &values), 1,
                   "one instrument input, one restored intent");
        // Sorted control order makes it the same panel every restart.
        assert!(ledger.is_pending(INSTRUMENTS));
        assert!(!ledger.is_pending(CONSOLE));
    }

    /// And a control already armed from the ledger is not adopted a second time
    /// under its sibling's topic.
    #[test]
    fn a_ticked_box_on_the_other_panel_does_not_re_arm_a_live_instrument_input() {
        let handler = crate::models::KomandHandler {
            enable: true,
            komand_type: "set".to_string(),
            sub_path: String::new(),
            command: "Set_Frequency".to_string(),
            input_name: "freq".to_string(),
            converter: String::new(),
            readback: String::new(),
            target: Some(GEN1.to_string()),
            model: Some("33500B".to_string()),
            params: Default::default(),
        };
        let configs = HashMap::from([(CONSOLE.to_string(), handler)]);
        let values = HashMap::from([
            (format!("{CONSOLE}/Tick/hour"), serde_json::json!(true)),
        ]);

        let mut ledger = ClockLedger::new();
        ledger.arm(INSTRUMENTS, Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
        assert_eq!(ledger.adopt_ticked_boxes(&configs, &values), 0);
        assert_eq!(ledger.pending_count(), 0);
    }
}
