// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! What the four verbs share: substitution, dispatch, and saying so out loud.
//!
//! Each verb resolves a command name to a template; everything after that
//! happens here. Per-instance constants are substituted BEFORE the widget's
//! value, or a `<volt>` lands in the `INST:NSEL <chan>` that precedes it and
//! the wrong module is commanded. A template with an unfilled placeholder is
//! refused rather than sent — refusing is recoverable, a malformed write to
//! real hardware is not.
//!
//! `dispatch` publishes RAW SCPI to a panel's per-device VISA topic and the
//! correlation envelope only to the legacy global one: the daemon executes
//! whatever lands verbatim, so an envelope there reaches the instrument as a
//! command. Every verb also narrates to `<topic>/Activity`, non-retained,
//! because `eprintln!` reaches nobody who is pressing the button.
//!
//! A REFUSAL narrates there too, and that is `refuse` — one wording, one topic,
//! one level (`error`), shared by all four verbs and by the readback. Three
//! things can refuse a komand and they are told apart rather than merged: the
//! command is declared nowhere, its donors disagree, or a placeholder went
//! unfilled. PLAN-1045.01.

pub mod nab;
pub mod rig;
pub mod set;
pub mod do_cmd;

use crate::mqtt::{Publisher, Qos};
use crate::config::Config;
use crate::models::KomandHandler;

/// Send one translated SCPI command on its way, and mirror it to the monitor.
///
/// Two destinations, and the difference matters:
///
/// * `komand_handler.target` — a per-device VISA Write topic, stamped onto
///   generated instrument panels. The VISA daemon executes whatever payload
///   lands there verbatim, so this path publishes the RAW SCPI string. Wrapping
///   it in the correlation-id envelope would send `{"correlation_id":…}` to the
///   instrument as a command.
/// * `config.topic_publish` — the legacy global topic, used by hand-authored
///   panels that name no device. The envelope is preserved there because that
///   is the shape anything listening on it was written against.
/// Say what KOMAND just did, on a topic the browser subscribes to.
///
/// `eprintln!` reaches the agent's own stdout and nothing else, which is
/// invisible to whoever is actually pressing the button — the same gap the VISA
/// scan log was opened to close. Every verb narrates here so a press produces
/// visible dialog in the browser console: the command, the model, the SCPI that
/// went out, and the instrument it went to.
///
/// Non-retained, QoS 0: this is an event stream. A page opened an hour from now
/// must not be shown a `*RST` as though it were happening right then.
pub async fn narrate(client: &impl Publisher, config: &Config, level: &str, message: String) {
    narrate_about(client, config, level, message, None).await;
}

/// `narrate`, plus the address of the control the line is ABOUT.
///
/// The activity feed is a scrolling log, and a log line is enough for narration
/// — a scan reports on nothing in particular. A REFUSAL is different: it is
/// about one control, and the panel cannot act on it while the only thing
/// naming that control is English inside `message`. `control_topic` carries the
/// GUI topic the press arrived on, which is what a widget binds to, so a
/// listener can match the refusal to the widget that caused it without parsing
/// prose. Omitted entirely when there is nothing to name, so every existing
/// consumer of this payload reads exactly what it read before. PLAN-1113.01.
pub async fn narrate_about(
    client: &impl Publisher,
    config: &Config,
    level: &str,
    message: String,
    control_topic: Option<&str>,
) {
    let topic = format!("{}/Activity", config.topic);
    let servername = std::env::var("SERVER_NAME").unwrap_or_else(|_| "APK-Shop".to_string());
    let root = std::env::var("TOPIC_ROOT").unwrap_or_else(|_| "APK.audio/System".to_string());
    let mut line = serde_json::json!({
        "servername": servername,
        "root": root,
        "topic": topic,
        "level": level,          // "info" | "ok" | "warn" | "error"
        "message": message,
        "source": "komand",
        "ts": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
    });
    if let Some(control) = control_topic.filter(|t| !t.is_empty()) {
        if let Some(obj) = line.as_object_mut() {
            obj.insert("control_topic".to_string(), serde_json::Value::from(control));
        }
    }
    let _ = client
        .send(&topic, Qos::AtMostOnce, false, line.to_string().into_bytes())
        .await;
}

/// Why a verb could not be carried out — the three refusals, kept apart.
///
/// They are not one fault with one cure. "Nobody declares it" is a table that
/// was never written; "the donors disagree" is a table that exists twice and
/// spells the command two ways; "the placeholder is unfilled" is a panel whose
/// sibling `Input/*` widgets did not arrive. A bench engineer fixes each of
/// them somewhere else, so the message that reaches the panel says which it was.
pub enum Refusal<'a> {
    /// No command table in the repository declares this name, for any model.
    Undeclared,
    /// Some model declares it, and `repository::donor` refused to borrow it
    /// because the donors that carry it do not write the same SCPI (rule 3 of
    /// `donor`, added by PLAN-811.01). 44 (family, command) pairs are here.
    /// The donors and their spellings ride along, because "they disagree" with
    /// nothing named is a sentence a bench engineer cannot act on.
    Ambiguous { donors: Vec<String>, spellings: Vec<String> },
    /// The template resolved, and `fill_placeholders` could not fill these.
    Unfilled(&'a [String]),
}

/// The repository's refusal, as the panel's refusal — they are the same fact.
///
/// This replaced a caller-side classifier that walked `repo.models` a SECOND
/// time to re-derive an answer `donor` had already computed and discarded one
/// call earlier. It is not named here: its absence is the close condition of
/// the plan that removed it, and a note explaining a deleted symbol must not
/// become the last mention that keeps failing the grep. That reconstruction was correct only while `get` had exactly
/// two ways to answer `None`: a coupling to another module's internal invariant,
/// asserted in a comment and held by nothing. It also could not carry the
/// detail, because it never had it. PLAN-1114.01.
impl From<crate::repository::LookupRefusal> for Refusal<'static> {
    fn from(why: crate::repository::LookupRefusal) -> Self {
        match why {
            crate::repository::LookupRefusal::Undeclared => Refusal::Undeclared,
            crate::repository::LookupRefusal::Ambiguous { donors, spellings } =>
                Refusal::Ambiguous { donors, spellings },
        }
    }
}

/// The sentence a refusal reads as, on the panel and in the log alike.
///
/// Pure, and separate from the publish, so what lands on the bus can be
/// asserted in a test without a broker — and so all four verbs are literally
/// incapable of wording the same refusal differently.
pub fn refusal_line(verb: &str, command: &str, target_model: &str, why: &Refusal<'_>) -> String {
    // A panel that names no model reaches here with "" (see `target_model`),
    // and "not declared for ''" reads as a bug in KOMAND rather than as a
    // panel that was stamped without one.
    let model = if target_model.is_empty() { "no named model" } else { target_model };
    match why {
        Refusal::Undeclared => format!(
            "{verb} {command} refused — no command table in the repository declares it, \
             so nothing was sent. Declare '{command}' in {model}'s table."
        ),
        Refusal::Ambiguous { donors, spellings } => format!(
            "{verb} {command} refused — {model} does not declare it and the models that do \
             disagree on the SCPI, so it cannot be borrowed and nothing was sent: {}. \
             Declare '{command}' in {model}'s own table.",
            // Each donor beside the bytes it would have sent. That pairing is
            // the finding: two models named alone say "look somewhere", two
            // spellings shown say which of the two tables is wrong.
            donors
                .iter()
                .zip(spellings.iter())
                .map(|(m, scpi)| format!("{m} says {scpi:?}"))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        Refusal::Unfilled(missing) => format!(
            "{verb} {command} refused — {} still unfilled: {}. The payload and its sibling \
             Input widgets supplied none of it, and a half-built command is not sent.",
            if missing.len() == 1 { "placeholder" } else { "placeholders" },
            missing.join(", "),
        ),
    }
}

/// Refuse out loud: say it on stderr for the agent log AND on the bus for the panel.
///
/// The whole of PLAN-1045.01. Every verb used to end a failed lookup with
/// `eprintln!` and `return` — nothing published, no reply of any kind — so on
/// the panel the control moved, held its new position, and the instrument did
/// not follow. That is the one failure mode a bench operator cannot tell apart
/// from a dead instrument.
///
/// **It joins `narrate`'s Activity stream rather than opening a second error
/// channel**, and that was the decision to make. `<topic>/Activity` is already
/// the path by which the panel is told anything: `MqttProvider.jsx` subscribes
/// to `APK.audio/System/Protocols/komand/Activity` by name and routes it into
/// the activity store, and the payload already carries a `level`, of which
/// `error` is one. The device's `/Read` topic was the alternative and is wrong
/// — `komand_readout` binds there and `readings.rs` splits whatever lands into
/// named readings, so a refusal published there would arrive as a reading the
/// instrument never gave. A refusal is narration, not a measurement.
///
/// `do_cmd` already did this for one of the three refusals; the other three
/// verbs did it for none. Now all four go through here.
///
/// It also carries `control_topic` — the GUI topic the press arrived on. The
/// sentence names the komand, but as prose; a panel that wants to mark or
/// revert the control that just failed needs it as an addressable field, and
/// the press payload's `full_id` is not it (one GUID per page load, the same on
/// every widget in the tab). PLAN-1113.01. What the widget then DOES about it
/// is not decided here.
pub async fn refuse(
    client: &impl Publisher,
    config: &Config,
    verb: &str,
    command: &str,
    target_model: &str,
    why: Refusal<'_>,
    control_topic: Option<&str>,
) {
    let line = refusal_line(verb, command, target_model, &why);
    eprintln!("   ❌ [KOMAND {verb}] {line}");
    narrate_about(client, config, "error", line, control_topic).await;
}

/// Fire a control's declared readback query, if it declared one.
///
/// Runs after the write has been dispatched, so the instrument answers with the
/// value that actually took effect rather than the one it was mid-way through
/// applying. Silent when no readback is named — the overwhelmingly common case.
pub async fn dispatch_readback(
    client: &impl Publisher,
    config: &Config,
    komand: &KomandHandler,
    repo: &crate::repository::KomandRepository,
    target_model: &str,
    control_topic: Option<&str>,
) {
    if komand.readback.is_empty() {
        return;
    }
    // A comma-separated LIST, because one write can change more than one kind of
    // thing. All Markers ON/OFF alters both which markers are enabled and what
    // they read, and those live in two different queries — asking only one back
    // leaves half the panel showing what it believed before the press.
    //
    // Sent as separate queries rather than one longer chain on purpose: a single
    // unanswerable statement kills an entire chained reply, so combining them
    // would let one bad node take the other's values down with it.
    for name in komand.readback.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let template = match repo.get_scpi_form(target_model, name, config.prefer_short_scpi) {
            Ok(t) => t,
            Err(why) => {
            // Said on the bus, not only on stderr — see `refuse`. A readback
            // that cannot resolve is the quietest failure of the lot: the write
            // went out, so the operator saw the control move, and the readout
            // beside it sits at its authored default for ever with nothing
            // anywhere saying why.
            refuse(client, config, "READBACK", name, target_model,
                   why.into(), control_topic).await;
            continue;
            }
        };
        // Instance constants only: a query takes no widget value.
        let scpi = apply_params(&template, komand);
        eprintln!("   🔄 [KOMAND READBACK] {} -> {}", name, scpi);
        // Narrated under ITS OWN name, not the one that triggered it.
        //
        // `dispatch` reads the command out of the handler, so passing this
        // control's handler through unchanged put the caller's name on every
        // follow-up: GET ALL TRACES reported four queries all called
        // `waveform_1` while the SCPI beside them plainly said CHANnel1 then
        // CHANnel2, and a generator's readback appeared as a NAB called
        // `Set_Output_State`. The readings were never affected — mqtt.rs
        // attributes replies by matching the SCPI back to a template, not by
        // this name — but an activity log that misnames what it just sent is
        // the one place an operator has to look when something goes wrong.
        let mut as_itself = komand.clone();
        as_itself.command = name.to_string();
        dispatch(client, config, &as_itself, &scpi, &scpi, "NAB").await;
    }
}

pub async fn dispatch(
    client: &impl Publisher,
    config: &Config,
    komand: &KomandHandler,
    scpi: &str,
    enveloped: &str,
    verb: &str,
) {
    let target = komand.target.as_deref().filter(|t| !t.is_empty());
    // A VISA unit's /Write carries its asker's id (ROAD-3684, asker.rs).
    let asker = komand.asker.as_deref().filter(|a| !a.is_empty()).unwrap_or(crate::asker::KOMAND);
    let (topic, payload) = match target {
        Some(t) => (t, crate::asker::write_payload(t, scpi, asker)),
        None => (config.topic_publish.as_str(), enveloped.as_bytes().to_vec()),
    };

    if target.is_some() {
        eprintln!("   🎯 [KOMAND MQTT] ⮞ {} -> {}", verb, topic);
    }

    // The instrument this actually reaches, as the operator would name it: the
    // device segment of the Write topic, not the whole path.
    let instrument = target
        .and_then(|t| t.strip_suffix("/Write"))
        .and_then(|t| t.rsplit("/Device/").next())
        .unwrap_or("the global publish topic");
    narrate(
        client,
        config,
        "ok",
        format!("{verb} {} -> {scpi}  →  {instrument}", komand.command),
    )
    .await;
    if let Err(e) = client
        .send(topic, Qos::AtMostOnce, false, payload)
        .await
    {
        eprintln!("   ❌ [KOMAND MQTT] Failed to relay {} command: {}", verb, e);
    }

    // The mirror's location is the contract's `komandMonitor` leaf, not a
    // suffix on `config.topic` (BM-06).
    if let Ok((_, monitor_out)) = crate::self_test::monitor_topics() {
        let _ = client
            .send(monitor_out, Qos::AtMostOnce, false, scpi.as_bytes())
            .await;
    }
}

/// Drop a decimal point that carries no information.
///
/// `1.0` is not how a number is written to an instrument — the widget said
/// "one", the table declares NPLC as `kind: integer`, and the meter should be
/// sent `1`. A GUI knob emits whatever its `value_default` string says and
/// JSON renders a whole f64 as `1.0`, so both routes produce a decimal point
/// nobody asked for.
///
/// Deliberately conservative: only trailing zeros after a decimal point are
/// removed, and only when what remains is still the same number. Genuine
/// fractions are left exactly as written, because plenty of this bench's
/// commands need them — a DS1104Z takes 0.001 V/div and a channel calibration
/// of -1e-07, and "no decimal points" applied literally would send those as 0.
/// Exponent forms are never touched.
fn scpi_number(text: &str) -> String {
    let s = text.trim();
    // Only plain decimal numbers; anything with an exponent, unit or keyword is
    // somebody else's business.
    let body = s.strip_prefix('-').unwrap_or(s);
    let mut parts = body.split('.');
    let (Some(int), Some(frac), None) = (parts.next(), parts.next(), parts.next()) else {
        return s.to_string();
    };
    if int.is_empty()
        || !int.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return s.to_string();
    }
    let trimmed = frac.trim_end_matches('0');
    let sign = if s.starts_with('-') { "-" } else { "" };
    if trimmed.is_empty() {
        format!("{sign}{int}")
    } else {
        format!("{sign}{int}.{trimmed}")
    }
}

/// Fill in the per-instance constants a panel was stamped with (`<chan>`, …).
///
/// Must run BEFORE the widget's value is injected. Value injection falls back
/// to "replace the first `<…>` in the template" whenever the template has no
/// `<input_name>` placeholder, so on `INST:NSEL <chan>;VOLT <volt>` it would
/// otherwise write the voltage into the slot selector — quietly commanding the
/// wrong module rather than failing.
pub fn apply_params(template: &str, komand: &KomandHandler) -> String {
    let mut out = template.to_string();
    for (name, value) in &komand.params {
        out = out.replace(&format!("<{}>", name), value);
    }
    out
}

/// Fill every `<placeholder>` in a SCPI template, or say which ones are missing.
///
/// A command like `APPLy:SINusoid <freq>, <amp>, <offset>` has three arguments
/// living in three sibling widgets. The old substitution filled exactly one —
/// `<input_name>`, else the first `<…>` — and sent the rest to the instrument
/// verbatim, so a three-argument command arrived as
/// `APPLy:SINusoid 1000, <amp>, <offset>`. That is a syntax error the panel has
/// no way to show you, which is why templates carrying multi-argument commands
/// were never bound to anything.
///
/// Resolution order per placeholder:
///   1. a same-named key in the payload — sibling `Input/*` widgets are folded
///      in by mqtt.rs before dispatch, and a named argument always beats the
///      actuator's own press value
///   2. the primary value (converted) when the name matches `input_name`
///   3. the primary value when it is the ONLY placeholder, preserving the old
///      "first `<…>` wins" behaviour for handlers that name no input
///
/// Returns Err with the unresolved names rather than sending a half-built
/// command: refusing is recoverable, a malformed write to an instrument is not.
pub fn fill_placeholders(
    template: &str,
    msg: &crate::models::IncomingMessage,
    komand: &KomandHandler,
    primary: &serde_json::Value,
) -> Result<String, Vec<String>> {
    let as_text = |v: &serde_json::Value| match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => scpi_number(s),
        serde_json::Value::Number(n) => scpi_number(&n.to_string()),
        other => other.to_string(),
    };

    let names: Vec<String> = template
        .match_indices('<')
        .filter_map(|(start, _)| {
            template[start..].find('>').map(|end| template[start + 1..start + end].to_string())
        })
        .collect();

    let single = names.len() == 1;
    let mut out = template.to_string();
    let mut missing = Vec::new();

    for name in &names {
        // A NAMED value wins over the primary, and that order matters: the
        // handler sits on the actuator, so its own payload is the button press
        // (`value: 1`), never the argument. `<freq>` must come from the sibling
        // `Input/freq` widget even though the handler declares freq as its
        // input_name — otherwise every command reads "1".
        let resolved = if let Some(v) = msg.extra.get(name) {
            Some(as_text(v))
        } else if !komand.input_name.is_empty() && *name == komand.input_name {
            Some(as_text(primary))
        } else if single {
            Some(as_text(primary))
        } else {
            None
        };
        match resolved {
            Some(text) if !text.is_empty() => {
                out = out.replace(&format!("<{name}>"), &text);
            }
            _ => missing.push(name.clone()),
        }
    }

    if missing.is_empty() { Ok(out) } else { Err(missing) }
}

/// Which model's command table to look SCPI up in.
///
/// Instance binding first (the panel knows what it was stamped for), then
/// whatever the payload claimed, then "" — which sends `get_scpi` into its
/// search-every-model fallback.
pub fn target_model(msg: &crate::models::IncomingMessage, komand: &KomandHandler) -> String {
    komand.model
        .as_deref()
        .filter(|m| !m.is_empty())
        .or(msg.model.as_deref())
        .or(msg.device.as_deref())
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod number_tests {
    use super::scpi_number;

    #[test]
    fn a_whole_number_is_written_without_a_decimal_point() {
        // What the log showed going to a 34401A whose table declares NPLC as an
        // integer: `:SENSe:VOLTage:DC:NPLC 1.0`.
        assert_eq!(scpi_number("1.0"), "1");
        assert_eq!(scpi_number("10.000"), "10");
        assert_eq!(scpi_number("-5.00"), "-5");
        assert_eq!(scpi_number("1"), "1");
    }

    #[test]
    fn a_real_fraction_survives_intact() {
        // This bench needs these: 1 mV/div on a DS1104Z, 0.02 NPLC on a meter.
        assert_eq!(scpi_number("0.001"), "0.001");
        assert_eq!(scpi_number("0.02"), "0.02");
        assert_eq!(scpi_number("1.50"), "1.5");
        assert_eq!(scpi_number("-0.10"), "-0.1");
    }

    #[test]
    fn anything_that_is_not_a_plain_decimal_is_left_alone() {
        // Exponents, keywords and units are not ours to rewrite.
        assert_eq!(scpi_number("1e-07"), "1e-07");
        assert_eq!(scpi_number("MAX"), "MAX");
        assert_eq!(scpi_number("ON"), "ON");
        assert_eq!(scpi_number("1.2.3"), "1.2.3");
        assert_eq!(scpi_number("10 V"), "10 V");
    }
}

/// Does a refusal actually reach the bus, or only stderr? PLAN-1045.01.
///
/// Asserted against a real MQTT connection rather than against the source,
/// because "a message was produced for the bus" is exactly the claim that was
/// false before and exactly the one a reading of the code kept getting wrong:
/// `do_cmd` looked like it narrated, and the other three looked like they did
/// too because they sat beside it. So these tests stand up a socket, let
/// `rumqttc` connect to it for real, and read the bytes back off the wire.
#[cfg(test)]
mod refusal_tests {
    use super::*;
    use crate::models::IncomingMessage;
    use crate::repository::KomandRepository;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// The first PUBLISH in a buffer of MQTT 3.1.1 bytes, as (topic, payload).
    ///
    /// Hand-decoded rather than borrowed from `rumqttc::mqttbytes`, which is
    /// not re-exported at the crate root — and it is nine lines: fixed header,
    /// varint remaining length, two-byte topic length, topic, then the rest is
    /// the payload because QoS 0 carries no packet id. `None` means "not a
    /// whole packet yet", which is the normal answer on a short read.
    fn first_publish(buf: &[u8]) -> Option<(String, String)> {
        let mut i = 0usize;
        while i < buf.len() {
            let header = buf[i];
            let mut len = 0usize;
            let mut shift = 0;
            let mut j = i + 1;
            loop {
                let byte = *buf.get(j)?;
                len |= ((byte & 0x7F) as usize) << shift;
                j += 1;
                if byte & 0x80 == 0 {
                    break;
                }
                shift += 7;
                if shift > 21 {
                    return None;
                }
            }
            let body = buf.get(j..j + len)?;
            if header >> 4 == 3 {
                let topic_len = u16::from_be_bytes([body[0], body[1]]) as usize;
                return Some((
                    String::from_utf8_lossy(&body[2..2 + topic_len]).into_owned(),
                    String::from_utf8_lossy(&body[2 + topic_len..]).into_owned(),
                ));
            }
            i = j + len;
        }
        None
    }

    fn config(port: u16) -> Config {
        Config {
            enabled: true,
            topic: format!("APK.audio/Test/komand/{port}"),
            topic_listen: String::new(),
            topic_publish: format!("APK.audio/Test/komand/{port}/pub"),
            topic_ignore: String::new(),
            prefer_short_scpi: false,
            utc_offset_minutes: 0,
            refresh_seconds: 0,
            refresh_min_gap_ms: 1000,
            refresh_never: String::new(),
            hour: crate::the_hour::Settings::default(),
            sweep: crate::sweep::Settings::default(),
            sweep_record: false,
            sweep_record_dir: String::new(),
            sweep_record_max_mb: 64,
        }
    }

    /// The GUI topic every press in these tests arrives on — one real widget's
    /// address, so an assertion about it cannot pass by accident.
    const PRESS_TOPIC: &str = "APK.audio/Gui/Bench/Gen1/Frequency";

    fn message(verb: &str, command: &str, model: &str, extra: serde_json::Value) -> IncomingMessage {
        let mut body = serde_json::json!({
            "source_topic": PRESS_TOPIC,
            "komand_handler": {
                "enable": true,
                "komand_type": verb,
                "command": command,
                "model": model,
            }
        });
        if let (Some(base), Some(more)) = (body.as_object_mut(), extra.as_object()) {
            for (k, v) in more {
                base.insert(k.clone(), v.clone());
            }
        }
        serde_json::from_value(body).expect("the test payload is the wire shape")
    }

    /// Run one verb handler against a live socket and hand back what it published.
    ///
    /// `None` when it published nothing inside the timeout — which is the whole
    /// old behaviour, and what this must be able to observe in order for a pass
    /// to mean anything.
    async fn published(
        verb: &str,
        repository: &KomandRepository,
        press: &IncomingMessage,
    ) -> Option<(String, String)> {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a loopback port");
        let port = listener.local_addr().unwrap().port();

        // The broker, in the only two packets this needs: acknowledge the
        // CONNECT, then return the first PUBLISH that arrives.
        let broker = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.ok()?;
            let mut seen = Vec::new();
            let mut chunk = [0u8; 2048];
            let mut acked = false;
            loop {
                let n = sock.read(&mut chunk).await.ok()?;
                if n == 0 {
                    return None;
                }
                if !acked {
                    // CONNACK: no session present, connection accepted.
                    sock.write_all(&[0x20, 0x02, 0x00, 0x00]).await.ok()?;
                    acked = true;
                }
                seen.extend_from_slice(&chunk[..n]);
                if let Some(found) = first_publish(&seen) {
                    return Some(found);
                }
            }
        });

        let mut options = rumqttc::MqttOptions::new(format!("komand-test-{port}"), "127.0.0.1", port);
        options.set_keep_alive(Duration::from_secs(30));
        let (client, mut eventloop) = rumqttc::AsyncClient::new(options, 16);
        let pump = tokio::spawn(async move { while eventloop.poll().await.is_ok() {} });

        let config = config(port);
        match verb {
            "set" => super::set::handle(&client, &config, press, repository).await,
            "nab" => super::nab::handle(&client, &config, press, repository).await,
            "rig" => super::rig::handle(&client, &config, press, repository).await,
            "do" => super::do_cmd::handle(&client, &config, press, repository).await,
            other => panic!("no such verb: {other}"),
        }

        let out = tokio::time::timeout(Duration::from_secs(5), broker).await.ok().and_then(|j| j.ok()).flatten();
        pump.abort();
        out
    }

    /// A model table on disk, because `KomandRepository`'s fields are private
    /// and `new` is the only door in. Written under the OS temp dir and removed
    /// on the way out.
    struct Bench(std::path::PathBuf);

    impl Bench {
        fn new(name: &str, tables: &[(&str, &str, serde_json::Value)]) -> Bench {
            let root = std::env::temp_dir()
                .join(format!("komand-refusal-{}-{}", std::process::id(), name));
            let _ = std::fs::remove_dir_all(&root);
            for (family, model, table) in tables {
                let folder = root.join(family).join(model);
                std::fs::create_dir_all(&folder).expect("a writable temp folder");
                std::fs::write(folder.join(format!("{model}.komand")), table.to_string())
                    .expect("a writable table");
            }
            Bench(root)
        }
        fn repository(&self) -> KomandRepository {
            KomandRepository::new(self.0.to_str().unwrap())
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The plan's own close condition, for all four verbs at once.
    ///
    /// An empty repository declares nothing, so every command is unresolvable —
    /// which is the state 44 (family, command) pairs on this bench are already
    /// in for a different reason, and the state in which every one of these
    /// four handlers used to return without publishing a byte.
    #[tokio::test]
    async fn every_verb_refuses_an_unresolvable_komand_on_the_bus_and_not_only_on_stderr() {
        let bench = Bench::new("empty", &[]);
        let repository = bench.repository();
        for verb in ["set", "nab", "rig", "do"] {
            let press = message(verb, "Set_Nothing_At_All", "SMB100A", serde_json::json!({"value": 1}));
            let (topic, payload) = published(verb, &repository, &press)
                .await
                .unwrap_or_else(|| panic!("{verb} published nothing — the panel is still not told"));

            assert!(topic.ends_with("/Activity"),
                    "{verb} refused on {topic}, which is not the topic the panel subscribes to");
            let line: serde_json::Value = serde_json::from_str(&payload)
                .unwrap_or_else(|e| panic!("{verb} published something the activity store cannot read: {e}"));
            assert_eq!(line["level"], "error", "{verb} refused at the wrong level");
            assert_eq!(line["source"], "komand");
            let message = line["message"].as_str().unwrap_or_default();
            assert!(message.contains("Set_Nothing_At_All"),
                    "{verb}'s refusal does not name the command: {message}");
            assert!(message.contains("no command table in the repository declares it"),
                    "{verb} did not say WHICH refusal it was: {message}");
        }
    }

    /// The second refusal, and the one PLAN-811.01 made reachable on purpose.
    ///
    /// Two Generators spell `Set_Frequency` differently, so `donor` refuses to
    /// rank them and `get_scpi_form` answers None — the same None as "nobody
    /// declares it", with a completely different cure. The panel is told the
    /// difference.
    #[tokio::test]
    async fn donors_that_disagree_are_refused_as_ambiguous_and_not_as_missing() {
        let bench = Bench::new("disagree", &[
            ("Generator", "33220A", serde_json::json!({
                "model": "33220A",
                "set": { "Set_Frequency": { "scpi": "FREQuency <hz_value>" } }
            })),
            ("Generator", "Porta_one", serde_json::json!({
                "model": "Porta_one",
                "set": { "Set_Frequency": { "scpi": ":GFREquency <hz_value>" } }
            })),
            ("Generator", "SMB100A", serde_json::json!({ "model": "SMB100A" })),
        ]);
        let repository = bench.repository();
        assert!(repository.get_scpi_form("SMB100A", "Set_Frequency", false).is_err(),
                "the fixture no longer reproduces the disagreement this test is about");

        let press = message("set", "Set_Frequency", "SMB100A", serde_json::json!({"value": 1000}));
        let (_, payload) = published("set", &repository, &press).await.expect("a refusal on the bus");
        let line: serde_json::Value = serde_json::from_str(&payload).unwrap();
        let message = line["message"].as_str().unwrap_or_default();
        assert!(message.contains("disagree on the SCPI"),
                "an ambiguous command was reported as simply missing: {message}");
        assert!(message.contains("SMB100A"), "the refusal does not name the asking model: {message}");
        // WHICH models, and WHAT each of them writes. "They disagree" sends a
        // bench engineer to 540 tables; the two names and the two spellings send
        // them to the two lines that differ. This is the half the panel never
        // saw, because it was on the agent's stderr. PLAN-1114.01.
        for named in ["33220A", "Porta_one", "FREQuency <hz_value>", ":GFREquency <hz_value>"] {
            assert!(message.contains(named),
                    "the refusal does not name {named}, so the disagreement cannot be acted on: {message}");
        }
    }

    /// The third refusal: the template resolved and the arguments did not arrive.
    ///
    /// RIG is the multi-argument verb, so this is its characteristic failure —
    /// and `fill_placeholders` already knew exactly which names were missing
    /// and told only stderr.
    #[tokio::test]
    async fn an_unfilled_placeholder_names_itself_on_the_bus() {
        let bench = Bench::new("unfilled", &[
            ("Generator", "33220A", serde_json::json!({
                "model": "33220A",
                "rig": { "Rig_Sine": { "scpi": "APPLy:SINusoid <freq>, <amp>, <offset>" } }
            })),
        ]);
        let repository = bench.repository();
        // Only `freq` is supplied, so `amp` and `offset` cannot be filled and
        // the command must not go out half-built.
        let press = message("rig", "Rig_Sine", "33220A", serde_json::json!({"freq": 1000}));
        let (topic, payload) = published("rig", &repository, &press).await.expect("a refusal on the bus");
        assert!(topic.ends_with("/Activity"));
        let line: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(line["level"], "error");
        let message = line["message"].as_str().unwrap_or_default();
        assert!(message.contains("placeholders still unfilled"), "{message}");
        assert!(message.contains("amp") && message.contains("offset"),
                "the refusal does not name the arguments that are missing: {message}");
        assert!(!message.contains("freq,"), "freq was supplied and should not be listed: {message}");
    }

    /// A command that DOES resolve still dispatches — the refusal path did not
    /// swallow the working one.
    #[tokio::test]
    async fn a_resolvable_komand_is_still_sent_rather_than_refused() {
        let bench = Bench::new("resolves", &[
            ("Generator", "33220A", serde_json::json!({
                "model": "33220A",
                "do": { "Do_Reset": { "scpi": "*RST" } }
            })),
        ]);
        let repository = bench.repository();
        let press = message("do", "Do_Reset", "33220A", serde_json::json!({}));
        let (_, payload) = published("do", &repository, &press).await.expect("something on the bus");
        let line: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(line["level"], "ok", "a command that resolved was narrated as a failure");
        assert!(line["message"].as_str().unwrap_or_default().contains("*RST"));
    }

    /// A refusal says WHICH control it is about, as a field.
    ///
    /// The line already named the komand in prose, which is enough to read and
    /// not enough to act on: the panel cannot mark or revert the slider that
    /// caused a refusal while the only thing identifying it is English. The
    /// press payload's `full_id` is not the answer — `MqttProvider.jsx` mints
    /// one GUID per page load and stamps it on every widget in the tab, so it
    /// names the browser, never the control. The GUI topic is what a widget
    /// binds to, so that is what rides along. PLAN-1113.01.
    #[tokio::test]
    async fn a_refusal_names_the_control_it_is_about_and_not_only_the_command() {
        let bench = Bench::new("addressed", &[]);
        let repository = bench.repository();
        for verb in ["set", "nab", "rig", "do"] {
            let press = message(verb, "Set_Nothing_At_All", "SMB100A", serde_json::json!({
                "value": 1,
                // The self-echo GUID rides on every real press. It must not be
                // mistaken for the control's identity.
                "full_id": "DEADBEEFDEADBEEF:WEB:1757000000000",
            }));
            assert_eq!(press.source_topic, PRESS_TOPIC,
                       "the fixture no longer carries the press topic this test is about");
            let (_, payload) = published(verb, &repository, &press).await
                .expect("a refusal on the bus");
            let line: serde_json::Value = serde_json::from_str(&payload).unwrap();
            assert_eq!(line["control_topic"], PRESS_TOPIC,
                       "{verb}'s refusal does not address the control that caused it: {payload}");
            assert_ne!(line["control_topic"], line["full_id"],
                       "{verb} put the session GUID where the control's address belongs");
        }
    }

    /// Narration that is about nothing in particular still reads exactly as it
    /// did — the field is added, never substituted for something, and never
    /// present as an empty string a listener would have to test for.
    #[tokio::test]
    async fn an_ordinary_narration_carries_no_control_and_no_empty_one() {
        let bench = Bench::new("plain", &[
            ("Generator", "33220A", serde_json::json!({
                "model": "33220A",
                "do": { "Do_Reset": { "scpi": "*RST" } }
            })),
        ]);
        let repository = bench.repository();
        let press = message("do", "Do_Reset", "33220A", serde_json::json!({}));
        let (_, payload) = published("do", &repository, &press).await.expect("something on the bus");
        let line: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(line["level"], "ok");
        assert!(line.get("control_topic").is_none(),
                "a plain narration grew a control address it has no business carrying: {payload}");
    }

    /// The three refusals do not read the same, and none of them reads as the
    /// others' cure. Pure, so it costs no socket.
    #[test]
    fn the_three_refusals_each_name_their_own_cure() {
        let missing = vec!["amp".to_string(), "offset".to_string()];
        let undeclared = refusal_line("SET", "Set_Gain", "N9340B", &Refusal::Undeclared);
        let ambiguous = refusal_line("SET", "Set_Gain", "N9340B", &Refusal::Ambiguous {
            donors: vec!["33220A".to_string(), "Porta_one".to_string()],
            spellings: vec!["FREQuency <hz_value>".to_string(), ":GFREquency <hz_value>".to_string()],
        });
        let unfilled = refusal_line("RIG", "Rig_Sine", "33220A", &Refusal::Unfilled(&missing));

        assert!(undeclared.contains("no command table in the repository declares it"));
        assert!(ambiguous.contains("disagree on the SCPI"));
        assert!(unfilled.contains("amp, offset"));
        assert_ne!(undeclared, ambiguous);
        for line in [&undeclared, &ambiguous, &unfilled] {
            assert!(line.contains("refused"), "a refusal that does not say it refused: {line}");
        }
        // A panel stamped with no model must not be reported as a KOMAND bug.
        let anonymous = refusal_line("NAB", "Nab_Reading", "", &Refusal::Undeclared);
        assert!(anonymous.contains("no named model"), "{anonymous}");

        // One missing placeholder is not "placeholders".
        let one = vec!["amp".to_string()];
        assert!(refusal_line("RIG", "Rig_Sine", "33220A", &Refusal::Unfilled(&one))
                    .contains("placeholder still unfilled"));
    }
}

/// The verbs are driven through `crate::mqtt::Publisher`, so one is tested here
/// with an in-memory recorder and no broker (audit 2026-10-30 #3).
#[cfg(test)]
mod publisher_seam {
    use crate::mqtt::{Publisher, Qos};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<(String, Qos, bool, Vec<u8>)>>);

    impl Publisher for Recorder {
        async fn send(&self, topic: impl Into<String> + Send, qos: Qos, retain: bool, payload: impl Into<Vec<u8>> + Send) -> Result<(), String> {
            self.0.lock().unwrap().push((topic.into(), qos, retain, payload.into()));
            Ok(())
        }
    }

    #[tokio::test]
    async fn narration_is_one_unretained_event_with_no_client() {
        let rec = Recorder::default();
        let config = crate::config::Config {
            enabled: true,
            topic: "APK.audio/System/Protocols/komand".into(),
            topic_listen: "APK.audio/Gui/#".into(),
            topic_publish: "APK.audio/System/Protocols/komand/pub".into(),
            topic_ignore: "APK.audio/System/Protocols/komand/ignore".into(),
            prefer_short_scpi: false,
            utc_offset_minutes: 0,
            refresh_seconds: 0,
            refresh_min_gap_ms: 1000,
            refresh_never: String::new(),
            hour: crate::the_hour::Settings::default(),
            sweep: crate::sweep::Settings::default(),
            sweep_record: false,
            sweep_record_dir: String::new(),
            sweep_record_max_mb: 64,
        };
        super::narrate(&rec, &config, "ok", "hello".into()).await;
        let sent = rec.0.lock().unwrap();
        assert_eq!(sent.len(), 1);
        let (_, qos, retain, body) = &sent[0];
        assert_eq!((*qos, *retain), (Qos::AtMostOnce, false));
        assert!(String::from_utf8_lossy(body).contains("hello"));
        drop(sent);

        // ROAD-3684: a press on a VISA unit's /Write carries its asker's id —
        // the handler's own (the OS panel-live loop names itself), else `komand`.
        let w = "APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB0/Write";
        let mut h: crate::models::KomandHandler = serde_json::from_value(serde_json::json!({
            "enable": true, "komand_type": "nab", "command": "Read_Voltage", "target": w})).unwrap();
        super::dispatch(&rec, &config, &h, ":READ?", ":READ?", "NAB").await;
        h.asker = Some("panel-live:tab-7".into());
        super::dispatch(&rec, &config, &h, ":READ?", ":READ?", "NAB").await;
        let writes: Vec<serde_json::Value> = rec.0.lock().unwrap().iter()
            .filter(|(topic, ..)| topic == w)
            .map(|(_, _, _, body)| serde_json::from_slice(body).unwrap())
            .collect();
        assert_eq!(writes, vec![
            serde_json::json!({"command": ":READ?", "correlation_id": "komand"}),
            serde_json::json!({"command": ":READ?", "correlation_id": "panel-live:tab-7"}),
        ]);
    }
}
