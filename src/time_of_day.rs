// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The generator that says what time it is.
//!
//! OWNS the agent's idea of the OFFICIAL clock, the arming vocabulary a panel
//! publishes (`read_arm`, `Tier`), and what the clock says to each input it
//! knows — a frequency the way PLAN-458.01 defines it, or the hour's waveform.
//! It holds no MQTT client, sends no SCPI and knows nothing about instruments:
//! `mqtt.rs` subscribes and gates the tiers, `verbs::set` sends, this decides.
//!
//! WHERE THE TIME COMES FROM. `APK:Softapps/TIME/TIME.SynchNTP-NRCtimeSignal` (its `mqttBus` `MARK_SOURCE`) is the only
//! thing on this bench that has measured its own clock against NRC's, and since
//! PLAN-352.01 it publishes that measurement: one retained `APK.audio/Time/Mark`
//! per scheduling pass. This reads ONE field of it — `offsetMs` — and adds it to
//! the local clock.
//!
//! It deliberately does not read `nextMarkEpochMs` or `computedAt`, which are
//! the obvious fields and the wrong ones. Both are INSTANTS, and the mark is
//! RETAINED: a subscriber connecting an hour later is handed an hour-old instant
//! and would discipline itself to it, confidently, and be an hour out. `offsetMs`
//! is a measured quantity rather than a moment, so a stale copy of it is still
//! very nearly true — which is exactly the property a retained topic needs.
//!
//! `measured: false` means the signal never reached `/api/time` and its offset is
//! null: the page was placing every edge perfectly against a browser's own clock
//! and calling it NRC. That is not a discipline and this does not pretend it is
//! — the offset stays `None` and the agent runs on its own clock, saying so.
//!
//! A TICK, NOT A MARK. The frequency is issued on this agent's own one-second
//! interval, never on arrival of a mark. The signal publishes a mark per
//! scheduling pass and stops entirely when its browser tab is closed, and a
//! generator that freezes at 14:31 because somebody shut a laptop is worse than
//! one that drifts.
//!
//! MUST NOT MULTIPLY. The frequency leaves as a DECIMAL STRING and 13.0490335
//! has no exact binary form, so `khz_decimal` shifts a decimal point through an
//! integer count of microhertz. `converters::apply_converter` learned this the
//! hard way: 2057.515 MHz went out as `:FREQuency:CENTer 2057514999.9999998`.

use apkaudio_contracts::time::time_of_day_micro_hz;
use std::time::{SystemTime, UNIX_EPOCH};

/// The Time Signal's retained mark, and the whole `timeMark` family: the
/// contract declares `APK.audio/Time/Mark` with no variable segment and no
/// sibling, retain class `retained-state` (PLAN-452.01). Spelled here rather
/// than built because the family is one constant and `apkaudio_contracts`
/// agrees with this string — `topics::time_mark()`.
pub const MARK_TOPIC: &str = "APK.audio/Time/Mark";

/// The value a `Frequency_Presets` button publishes to ARM this. Not a
/// frequency, so it never reaches `khz_to_hz`; `mqtt.rs` takes it out of the
/// SET path before a converter ever sees it.
///
/// The bare word is the one-second tier, which is what it has always meant and
/// what the nineteenth preset still publishes. `read_arm` below is the whole
/// vocabulary.
pub const ARM_VALUE: &str = "tod";

/// HOW OFTEN THE CLOCK IS SAID OUT LOUD, and it is not always once a second.
///
/// A generator reading the time every second is a control voltage that never
/// settles: a measurement taken across it is taken across a sweep. The coarser
/// tiers exist so the emitted frequency is a CONSTANT between boundaries and
/// the instrument is left alone in between — 15 minutes of one tone, then a
/// step. `Tier::Second` is the original behaviour and stays the default.
///
/// The tier is not a period this module sleeps for. `mqtt.rs` wakes once a
/// second whatever is armed and asks `slot` which interval the instant falls
/// in; a tier fires when that number CHANGES. A 1 Hz `interval` is free-running
/// rather than phase-locked to the wall clock, so testing `second == 0` would
/// miss a minute boundary the first time the two drifted past each other, once,
/// silently, and the tone would then be an hour stale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Second,
    Minute,
    Quarter,
    Hour,
}

/// What a `tod` word on a control means: follow the clock at this tier, or stop.
///
/// STOPPING NEEDS A WORD OF ITS OWN. Any other value already disarms — pressing
/// 1 kHz says what the generator should emit — but a CHECKBOX has no other
/// value to send: unticking it would have to publish some frequency, and the
/// instrument would go there. `tod:off` disarms and emits nothing at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    On(Tier),
    Off,
}

/// THE WAVEFORM THE HOUR IS WEARING, and it is a cycle rather than a count.
///
/// Indexed by the hour itself, so every panel on the bench agrees without any
/// of them keeping a counter: a browser opened at 14:00 knows the shape as well
/// as one that has been watching since midnight, and an agent restart does not
/// put the rotation back to the beginning.
///
/// SCPI function names, because that is what `Set_Function_Shape` sends and
/// what `generator_settings/function` reads back. `RAMP` is the triangle.
pub const SHAPE_CYCLE: [&str; 3] = ["SQU", "SIN", "RAMP"];

/// Read a control's value as an arming instruction, or `None` when it is not
/// one — an ordinary frequency, a preset, anything the operator typed.
pub fn read_arm(value: &str) -> Option<Arm> {
    match value.trim() {
        ARM_VALUE | "tod:1s" => Some(Arm::On(Tier::Second)),
        "tod:1m" => Some(Arm::On(Tier::Minute)),
        "tod:15m" => Some(Arm::On(Tier::Quarter)),
        "tod:1h" => Some(Arm::On(Tier::Hour)),
        "tod:off" => Some(Arm::Off),
        _ => None,
    }
}

impl Tier {
    /// EVERY TIER, FINEST FIRST — AND THE ORDER IS THE RANKING.
    ///
    /// The operator ticks boxes, not tiers: four retained booleans under
    /// `<control>/Tick/<id>`, any number of them true at once. Turning that set
    /// into ONE arming word needs an ordering, and *the finest ticked tier
    /// wins* — a control meant to move every second is not also standing still
    /// for an hour. The widget states that as a `rank` field on
    /// `OA_CLOCK_TIERS`; this states it as the order of this array, which is
    /// the same claim written the way Rust can already hold it.
    ///
    /// A FIFTH STATEMENT OF THE VOCABULARY, AND IT IS DELIBERATE. PLAN-736.01
    /// added `TICK_LEAF` and no more, on the argument that `any_box_ticked`
    /// needs the prefix and nothing else. Arming FROM the boxes — a box ticked
    /// while this agent was down is in no ledger, so nothing else can — is the
    /// question that does need the ranking (PLAN-810.01). `check.sh clocksync`
    /// holds this array, `id()` and `word()` to `ClockSync.jsx`'s `id`, `arm`
    /// and `rank` as one more equality, because a ranking two ways round arms
    /// the wrong tier silently at an instrument nobody is watching.
    pub const ALL: [Tier; 4] = [Tier::Second, Tier::Minute, Tier::Quarter, Tier::Hour];

    /// THE SECOND ARM THIS TIER'S BOX CARRIES, as the instrument input it lands
    /// on — `None` for a tier whose box arms the control and nothing else.
    ///
    /// One tick box publishes TWO arming words when the tier has a companion:
    /// the control's own topic, and a second leaf under it. `ClockSync.jsx`'s
    /// `toggle` sends both, off one `OA_CLOCK_SHAPE_TIER`, and the comment
    /// beside it is the rule this encodes — *the hour box carries the waveform
    /// whether or not it won*. It is **not** the finest ticked tier: an hour box
    /// ticked alongside a second box loses the frequency and still owns the
    /// shape, so a caller asks whether THIS tier's box is ticked and never which
    /// tier won.
    ///
    /// Stated here, once, rather than as an `== Tier::Hour` wherever the
    /// question comes up. The leaf the companion hangs under is deliberately
    /// NOT stated: the frame authors it (`shape_arm.leaf`), so the agent finds
    /// it by looking for a cached config one leaf below the control whose
    /// `input_name` is this — which needs no string across the seam at all
    /// (PLAN-810.02).
    pub fn companion_input(self) -> Option<&'static str> {
        match self {
            Tier::Hour => Some("shape"),
            Tier::Second | Tier::Minute | Tier::Quarter => None,
        }
    }

    /// The leaf the operator's tick box for this tier is retained under —
    /// `<control topic>/Tick/<id>`. The widget's `OA_CLOCK_TIERS[].id`.
    pub fn id(&self) -> &'static str {
        match self {
            Tier::Second => "second",
            Tier::Minute => "minute",
            Tier::Quarter => "quarter",
            Tier::Hour => "hour",
        }
    }

    /// Which interval of this tier the instant falls in, counted from midnight.
    ///
    /// Read back out of the encoded frequency rather than computed from the
    /// epoch a second time: `time_of_day_micro_hz` already places the decimal
    /// fields, and a second copy of that day arithmetic is the drift PLAN-458.01
    /// spent its length avoiding.
    pub fn slot(&self, micro_hz: i64) -> i64 {
        let hour = micro_hz / 1_000_000_000;
        let minute = (micro_hz / 1_000_000) % 1000;
        let second = (micro_hz / 1000) % 1000;
        let of_day = hour * 3600 + minute * 60 + second;
        match self {
            Tier::Second => of_day,
            Tier::Minute => of_day / 60,
            Tier::Quarter => of_day / 900,
            Tier::Hour => of_day / 3600,
        }
    }

    /// The word a panel publishes to ask for this tier.
    pub fn word(&self) -> &'static str {
        match self {
            Tier::Second => "tod:1s",
            Tier::Minute => "tod:1m",
            Tier::Quarter => "tod:15m",
            Tier::Hour => "tod:1h",
        }
    }
}

pub struct Clock {
    /// Official minus local, in milliseconds. `None` until a mark says it was
    /// measured — the agent still runs, on its own clock, and says which.
    offset_ms: Option<i64>,
    /// Minutes east of UTC. Time of day is a WALL-CLOCK reading and the bus is
    /// ISO-8601 UTC by contract; this is where the two meet. An offset rather
    /// than a zone name because the crate that owns the conversion may not
    /// carry a tz database — see `contracts/rust/src/time.rs`.
    utc_offset_minutes: i64,
    marks: u64,
}

impl Clock {
    pub fn new(utc_offset_minutes: i64) -> Self {
        Clock { offset_ms: None, utc_offset_minutes, marks: 0 }
    }

    /// Read a mark. Returns true when it moved the discipline, so the caller
    /// can say so once rather than on every pass.
    pub fn ingest_mark(&mut self, payload: &str) -> bool {
        let mark: serde_json::Value = match serde_json::from_str(payload) {
            Ok(d) => d,
            Err(_) => return false,
        };
        self.marks += 1;
        // Both halves, and both are required: an offset that was never measured
        // is the browser's own clock wearing NRC's name.
        let measured = mark.get("measured").and_then(|v| v.as_bool()).unwrap_or(false);
        let offset = mark.get("offsetMs").and_then(|v| v.as_f64());
        let next = match (measured, offset) {
            (true, Some(ms)) => Some(ms.round() as i64),
            _ => None,
        };
        let moved = next != self.offset_ms;
        self.offset_ms = next;
        moved
    }

    /// Has an offset actually been measured, or is this the local clock?
    pub fn measured(&self) -> bool {
        self.offset_ms.is_some()
    }

    pub fn marks(&self) -> u64 {
        self.marks
    }

    /// Now, on the OFFICIAL clock (the local clock plus NRC's measured offset,
    /// or the local clock alone while unmeasured). THE HOUR is scheduled on it.
    pub fn official_unix_ms(&self) -> i64 {
        self.now_unix_ms()
    }

    fn now_unix_ms(&self) -> i64 {
        let local = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        local + self.offset_ms.unwrap_or(0)
    }

    /// This instant as a frequency, in kHz, as the decimal string the panel's
    /// `khz_to_hz` converter expects — the same units the eighteen constant
    /// presets beside it publish.
    pub fn khz_decimal(&self) -> String {
        khz_from_micro_hz(self.micro_hz())
    }

    /// This instant as the encoded quantity every reader below shares.
    pub fn micro_hz(&self) -> i64 {
        time_of_day_micro_hz(self.now_unix_ms(), self.utc_offset_minutes)
    }

    /// The waveform this hour wears. See `SHAPE_CYCLE`.
    pub fn shape(&self) -> &'static str {
        let hour = self.micro_hz() / 1_000_000_000;
        SHAPE_CYCLE[(hour as usize) % SHAPE_CYCLE.len()]
    }

    /// WHAT THE CLOCK SAYS TO THIS INPUT — and `None` when it has nothing to
    /// say to it.
    ///
    /// The arming word is the same on every control: `tod:1h` means "follow the
    /// clock, hourly". What that MEANS is a property of the input it is armed
    /// on — a frequency input hears the time as a frequency, a shape input
    /// hears the hour's waveform. The alternative was a second vocabulary per
    /// quantity, and a panel author choosing between them.
    ///
    /// AN UNKNOWN INPUT IS REFUSED RATHER THAN GUESSED AT. `tod` on an
    /// amplitude control would otherwise arm something that then sends the time
    /// as VOLTS, once a second, at whatever is plugged into the generator.
    pub fn value_for_input(&self, input: &str) -> Option<String> {
        match input {
            "freq" => Some(self.khz_decimal()),
            "shape" => Some(self.shape().to_string()),
            _ => None,
        }
    }
}

/// Microhertz → kHz as an exact decimal string: the point moves nine places,
/// and nothing is ever divided.
fn khz_from_micro_hz(micro_hz: i64) -> String {
    let whole = micro_hz / 1_000_000_000;
    let frac = micro_hz % 1_000_000_000;
    let s = format!("{whole}.{frac:09}");
    let s = s.trim_end_matches('0');
    s.trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The four readings PLAN-458.01 names, carried all the way to the string
    /// the instrument is actually sent.
    #[test]
    fn a_time_becomes_the_frequency_that_reads_as_that_time() {
        for (micro_hz, khz) in [
            (12_049_000_000i64, "12.049"),      // 12:49:00.000 → 12 049 Hz
            (13_049_033_500, "13.0490335"),     // 13:49:33.500 → 13 049.0335 Hz
            (23_059_059_999, "23.059059999"),   // 23:59:59.999 — the last of the day
            (19_059_999, "0.019059999"),        // 00:19:59.999 — still below hearing
            (0, "0"),                           // midnight is DC
        ] {
            assert_eq!(khz_from_micro_hz(micro_hz), khz, "{micro_hz} µHz");
        }
    }

    /// The seam, end to end: what this module produces must survive the
    /// converter the panel declares and arrive as the Hz the map promised.
    /// Two exact strings, no float anywhere between them.
    #[test]
    fn the_khz_decimal_survives_the_panels_own_converter() {
        for (micro_hz, hz) in [
            (12_049_000_000i64, "12049"),
            (13_049_033_500, "13049.0335"),
            (23_059_059_999, "23059.059999"),
            (19_059_999, "19.059999"),
            (0, "0"),
        ] {
            let khz = khz_from_micro_hz(micro_hz);
            let sent = crate::converters::apply_converter("khz_to_hz", Some(&serde_json::json!(khz)));
            assert_eq!(sent, serde_json::json!(hz), "{micro_hz} µHz went out as {sent}");
        }
    }

    /// The subscription and the contract agree, proved rather than asserted.
    /// `MARK_TOPIC` is a `const` and cannot call a builder, so this is the only
    /// thing standing between the two spellings — and a family declared in one
    /// file and subscribed by a literal in another is exactly the drift the
    /// `timeMark` family was declared to stop (PLAN-452.01).
    #[test]
    fn the_topic_this_subscribes_is_the_one_the_contract_declares() {
        assert_eq!(MARK_TOPIC, apkaudio_contracts::topics::time_mark());
    }

    /// The whole arming vocabulary, including the two words that mean the same
    /// tier: the nineteenth preset publishes the bare `tod` and a checkbox
    /// publishes `tod:1s`, and an agent that armed one and not the other would
    /// leave the older button dead with nothing to say so.
    #[test]
    fn the_arming_words_are_the_ones_the_panels_publish() {
        assert_eq!(read_arm("tod"), Some(Arm::On(Tier::Second)));
        assert_eq!(read_arm("tod:1s"), Some(Arm::On(Tier::Second)));
        assert_eq!(read_arm("tod:1m"), Some(Arm::On(Tier::Minute)));
        assert_eq!(read_arm("tod:15m"), Some(Arm::On(Tier::Quarter)));
        assert_eq!(read_arm("tod:1h"), Some(Arm::On(Tier::Hour)));
        assert_eq!(read_arm("tod:off"), Some(Arm::Off));
        // A frequency is not an arming word, and neither is a near miss.
        assert_eq!(read_arm("1"), None);
        assert_eq!(read_arm("13.0490335"), None);
        assert_eq!(read_arm("tod:2h"), None);
        // Every tier round-trips through the word a panel would publish.
        for tier in [Tier::Second, Tier::Minute, Tier::Quarter, Tier::Hour] {
            assert_eq!(read_arm(tier.word()), Some(Arm::On(tier)), "{:?}", tier);
        }
    }

    /// A TIER FIRES ON A CHANGE OF SLOT, NOT ON `second == 0`.
    ///
    /// The four instants below are one second apart across 14:14:59 → 14:15:00.
    /// Second moves every time, Minute and Quarter move once, Hour not at all —
    /// and the quarter boundary is found without anything having to observe the
    /// exact instant, which is what a free-running 1 Hz interval cannot promise.
    #[test]
    fn a_tier_moves_only_when_its_interval_does() {
        let at = |h: i64, m: i64, s: i64| h * 1_000_000_000 + m * 1_000_000 + s * 1000;
        let before = at(14, 14, 59);
        let after = at(14, 15, 0);
        assert_ne!(Tier::Second.slot(before), Tier::Second.slot(after));
        assert_ne!(Tier::Minute.slot(before), Tier::Minute.slot(after));
        assert_ne!(Tier::Quarter.slot(before), Tier::Quarter.slot(after));
        assert_eq!(Tier::Hour.slot(before), Tier::Hour.slot(after));
        // Within one quarter, the coarse tiers hold still while Second runs.
        let mid = at(14, 7, 30);
        assert_eq!(Tier::Quarter.slot(at(14, 0, 0)), Tier::Quarter.slot(mid));
        assert_ne!(Tier::Second.slot(at(14, 0, 0)), Tier::Second.slot(mid));
        // Midnight is slot zero of every tier, and the milliseconds do not move it.
        assert_eq!(Tier::Hour.slot(at(0, 0, 0) + 999), 0);
        assert_eq!(Tier::Quarter.slot(at(23, 59, 59) + 999), 95);
    }

    /// The clock answers a frequency input and a shape input, and REFUSES
    /// everything else — an arm it cannot answer must not become volts.
    #[test]
    fn the_clock_only_speaks_to_inputs_it_knows() {
        let c = Clock::new(0);
        assert!(c.value_for_input("freq").is_some());
        assert!(SHAPE_CYCLE.contains(&c.value_for_input("shape").unwrap().as_str()));
        assert_eq!(c.value_for_input("amp"), None);
        assert_eq!(c.value_for_input("offset"), None);
        assert_eq!(c.value_for_input(""), None);
    }

    /// The rotation is read off the hour rather than counted, so every panel
    /// agrees the moment it opens and a restart does not rewind it.
    #[test]
    fn the_hour_decides_the_waveform() {
        assert_eq!(SHAPE_CYCLE, ["SQU", "SIN", "RAMP"]);
        // Midnight square, 01:00 sine, 02:00 triangle, 03:00 square again.
        for (hour, shape) in [(0, "SQU"), (1, "SIN"), (2, "RAMP"), (3, "SQU"), (23, "RAMP")] {
            assert_eq!(SHAPE_CYCLE[hour % SHAPE_CYCLE.len()], shape, "{hour}:00");
        }
    }

    /// The retained-mark trap, asserted rather than described: an unmeasured
    /// mark must leave the agent undisciplined rather than confidently wrong.
    #[test]
    fn an_unmeasured_mark_is_not_a_discipline() {
        let mut c = Clock::new(0);
        c.ingest_mark(r#"{"measured": false, "offsetMs": null, "nextMarkEpochMs": 1788698940000}"#);
        assert!(!c.measured());
        c.ingest_mark(r#"{"measured": true, "offsetMs": -37.4}"#);
        assert!(c.measured());
        assert_eq!(c.marks(), 2);
    }
}
