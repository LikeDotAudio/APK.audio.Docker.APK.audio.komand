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
mod bus;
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
#[allow(unused_imports)]
pub use bus::*;
