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

#[allow(unused_imports)]
use crate::models::IncomingMessage;
#[allow(unused_imports)]
use crate::time_of_day::{read_arm, Arm, Tier};
#[allow(unused_imports)]
use apkaudio_contracts::komand_clock::{ArmedLedger, ClockArm, Displaced};
#[allow(unused_imports)]
use std::collections::HashMap;

mod adopt_boxes;
mod disarm_by_input;
mod displacement;
mod instrument_input;
mod ledger;
#[cfg(test)]
mod test_support;
mod tick_boxes;
mod verdict;
#[allow(unused_imports)]
use instrument_input::*;
#[allow(unused_imports)]
use tick_boxes::*;
#[allow(unused_imports)]
use verdict::*;
#[allow(unused_imports)]
pub use ledger::*;
#[allow(unused_imports)]
use displacement::*;
#[allow(unused_imports)]
use disarm_by_input::*;
#[allow(unused_imports)]
use adopt_boxes::*;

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
