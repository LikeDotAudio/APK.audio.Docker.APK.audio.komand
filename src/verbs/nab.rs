// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! NAB — ask the instrument something.
//!
//! A query carries no widget value, so nothing is converted here. The instance
//! constants still are, or `INST:NSEL <chan>;MEAS:VOLT?` reaches the instrument
//! with the placeholder still in it.
//!
//! One press may ask several questions, and the readback list is sent as
//! separate messages rather than chained: a write standing between two queries
//! takes the second reply with it, so `:WAV:SOUR CHAN1;:WAV:DATA?;:WAV:SOUR
//! CHAN2;:WAV:DATA?` answers for channel 1 alone. Turning the answers into
//! named readings is mqtt.rs, not this file.

use crate::mqtt::Publisher;
use crate::config::Config;
use crate::models::IncomingMessage;
use crate::repository::KomandRepository;

/// Handles the NAB (Status/Observation) construct
pub async fn handle(client: &impl Publisher, config: &Config, msg: &IncomingMessage, repo: &KomandRepository) {
    let komand = msg.komand_handler.as_ref().unwrap();
    let _raw_val = msg.extra.get("value").or_else(|| msg.extra.get(&komand.input_name));
    eprintln!("   📡 [KOMAND NAB] Handling command: {}", komand.command);
    
    // The instance's own model wins — see verbs::target_model.
    let target_model = super::target_model(msg, komand);
    let target_model = target_model.as_str();
    let template = match repo.get_scpi_form(target_model, &komand.command, config.prefer_short_scpi) {
        Ok(t) => t,
        Err(why) => {
            // On the bus, not only on stderr — see verbs::refuse.
            super::refuse(client, config, "NAB", &komand.command, target_model,
                          why.into(), Some(msg.source_topic.as_str())).await;
            return;
        }
    };
    
    // NAB is usually a query, like `FREQ:SPAN?`, so it takes no widget value —
    // but it still needs its instance constants, or `INST:NSEL <chan>;MEAS:VOLT?`
    // reaches the instrument with the placeholder still in it.
    let scpi_string = super::apply_params(&template, komand);
    eprintln!("   📡 [KOMAND MQTT] ⮞ TX SCPI (Model: {}): {}", target_model, scpi_string);
    
    let payload = if let Some(cid) = msg.extra.get("full_id").and_then(|v| v.as_str()) {
        serde_json::json!({
            "correlation_id": cid,
            "command": scpi_string
        }).to_string()
    } else {
        scpi_string.clone()
    };
    
    super::dispatch(client, config, komand, &scpi_string, &payload, "NAB").await;

    // A query may name FURTHER queries — one press, several answers.
    //
    // GET ALL TRACES is the case that needs it. A scope selects its waveform
    // source with a write, so the four channels cannot be chained into one
    // message: verified on the DS1104Z, a write standing between two queries
    // takes the second reply with it, and `:WAV:SOUR CHAN1;:WAV:DATA?;:WAV:SOUR
    // CHAN2;:WAV:DATA?` answers with channel 1 alone. Sent as four separate
    // messages all four come back — 1.4 s for the set — and each lands on its
    // own reading topic, which is what a four-trace graph binds to.
    //
    // Same field and same splitting rule as a SET's readback, because it is the
    // same act: this is what else to ask while you are here.
    super::dispatch_readback(client, config, komand, repo, target_model,
                             Some(msg.source_topic.as_str())).await;
}
