// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The GUI's topics: a control's `/config` (its komand_handler, cached) and
//! its value — remembered always, and executed when it is a live press of a
//! command-bound control. Split out of `start_mqtt_client` (ROAD-3758).

use super::handlers::Agent;
use super::{is_truthy_trigger, send_time_of_day};
use crate::verbs;
use rumqttc::{Publish, QoS};

impl Agent {
    /// Everything else on the bus: the GUI's controls — mirrored to the monitor,
    /// then a `/config` cached or a value remembered and, on a live press, executed.
    pub(super) async fn on_gui(&mut self, p: &Publish, payload_str: &str) {
        let Agent { ref client, ref config, ref repo, ref monitor_in, ref clock, ref mut clocks, ref mut topic_configs, ref mut topic_values, ref settle_at, .. } = *self;
        let payload = payload_str;
        // Dumps the WHOLE config payload for every handler-bearing
        // topic. That is ~150 multi-line messages at boot, which buries
        // the RX CONFIG / Cached lines below that actually say what KOMAND
        // learned. Left in place, commented, because it is the first
        // thing you want back when a handler is not being picked up.
        //
        // if payload_str.contains("komand_handler") {
        //     eprintln!("   🐛 [KOMAND DEBUG] Raw payload with komand_handler on {}: {}", p.topic, payload_str);
        // }

        // 1. Publish incoming command to monitor
        let monitor_in = monitor_in.clone();
        let client_clone = client.clone();
        let payload_clone = payload.to_string();
        tokio::spawn(async move {
            apk_plugin_runner::loopback::published(client_clone.publish(&monitor_in, QoS::AtMostOnce, false, payload_clone.as_bytes()).await.is_ok());
        });

        // 2. Deserialize payload
        let json_val: Result<serde_json::Value, _> = serde_json::from_str(&payload);

        if let Ok(parsed_json) = json_val {
            // Protocol Translation Logic
            if p.topic.ends_with("/config") {
                if let Some(komand_val) = parsed_json.get("komand_handler") {
                    match serde_json::from_value::<crate::models::KomandHandler>(komand_val.clone()) {
                        Ok(komand) => {
                            let base_topic = p.topic.trim_end_matches("/config").to_string();
                            eprintln!("   📡 [KOMAND MQTT] ⮜ RX CONFIG: {}", p.topic);
                            eprintln!("   💾 [KOMAND TRANSLATOR] Cached komand_handler for topic: {}", base_topic);
                            topic_configs.insert(base_topic, komand);
                            // A panel opening is how an intent with no
                            // snapshot finally learns its instrument.
                            // Only once the settle has passed: before
                            // that the timer below owns the decision,
                            // and running it twice would race it.
                            if settle_at.is_none() && clocks.pending_count() > 0
                                && crate::clock_ledger::restore_armed_clocks(client, &config, &repo, &clock,
                                                        &mut *clocks, &topic_configs,
                                                        &topic_values).await
                            {
                                crate::clock_ledger::publish_armed_ledger(client, &clocks).await;
                            }
                        }
                        Err(e) => {
                            eprintln!("   ❌ [KOMAND TRANSLATOR] Failed to parse komand_handler on {}: {}", p.topic, e);
                        }
                    }
                }
            } else {
                // Remember every GUI value, command-bound or not — an argument
                // widget carries no komand_handler of its own, so this is the only
                // place its value is ever seen. Unwrapped: the GUI envelope is
                // {value: X, full_id: …}, and a placeholder wants X.
                {
                    let stored = parsed_json.get("value").cloned()
                        .unwrap_or_else(|| parsed_json.clone());
                    topic_values.insert(p.topic.to_string(), stored);
                }


                // Execution Payload
                if let Some(komand) = topic_configs.get(&p.topic) {
                    // A RETAINED value is state, not a command.
                    //
                    // The GUI publishes control values retained by
                    // default, so every one of them is replayed to this
                    // agent on connect. Acting on that replay means a
                    // reconnect re-fires whatever each panel was last
                    // set to — including, now that instruments have a
                    // Setup page, a `*RST` at every discovered
                    // instrument simply because KOMAND restarted. The
                    // orchestrator applies the same rule to its Rescan
                    // and Clear triggers, and for the same reason.
                    if p.retain {
                        eprintln!("   ⏭️  [KOMAND] retained replay on {} — state, not a command; not firing '{}'",
                                  p.topic, komand.command);
                        return;
                    }
                    // A momentary control reports BOTH edges: true on
                    // press, false on release. That is what a button
                    // physically does, and the GUI is right to say so —
                    // but a DO or a NAB carries no widget value, so both
                    // edges look identical here and the command would run
                    // twice per press, once on the way down and once on
                    // the way up.
                    //
                    // Only the truthy edge is a trigger. SET and RIG are
                    // untouched: there the value IS the payload, and
                    // `false` is a legitimate thing to send.
                    let verb = komand.komand_type.to_lowercase();
                    if matches!(verb.as_str(), "do" | "nab") {
                        if let Some(v) = parsed_json.get("value") {
                            if !is_truthy_trigger(v) {
                                return;
                            }
                        }
                    }
                    eprintln!("   📡 [KOMAND MQTT] ⮜ RX EXECUTE: {} -> {}", p.topic, payload);
                    // A live press taken to execute — not a retained
                    // replay, not a release edge: a packet (ROAD-3478).
                    apk_plugin_runner::loopback::packet_received();

                    if !komand.enable {
                        eprintln!("   ⚠️ [KOMAND] komand_handler is disabled for command '{}'. Skipping.", komand.command);
                        return;
                    }

                    // The model is no longer guessed from the topic path: generated
                    // instrument panels carry it in the komand_handler itself, stamped
                    // from the device that was actually discovered. Hand-authored
                    // panels still carry none, and verbs fall back to get_scpi()'s
                    // search-all-models behaviour as before.
                    let model_str: Option<String> = komand.model.clone();

                    // Fold the sibling `Input/*` widgets into the payload, so a
                    // verb sees {value: 1, freq: 1000, amp: 2, offset: 0} and can
                    // fill every placeholder. Existing keys win: a widget that
                    // published a compound value of its own is more specific than
                    // its neighbours.
                    let mut parsed_json = parsed_json;
                    if let Some(base) = p.topic.rsplit_once('/').map(|(b, _)| b) {
                        let prefix = format!("{base}/Input/");
                        let siblings: Vec<(String, serde_json::Value)> = topic_values
                            .iter()
                            .filter(|(t, _)| t.starts_with(&prefix))
                            .filter_map(|(t, v)| {
                                t.strip_prefix(&prefix)
                                    .filter(|leaf| !leaf.contains('/'))
                                    .map(|leaf| (leaf.to_string(), v.clone()))
                            })
                            .collect();
                        if let Some(obj) = parsed_json.as_object_mut() {
                            for (name, value) in siblings {
                                obj.entry(name).or_insert(value);
                            }
                        }
                    }

                    let msg = crate::models::IncomingMessage {
                        handler: String::new(),
                        komand_handler: Some(komand.clone()),
                        model: model_str.clone(),
                        device: model_str,
                        // The control's address, taken from the packet
                        // rather than from the payload — a refusal that
                        // cannot name the control it is about leaves the
                        // operator correlating prose against whatever
                        // they last touched. PLAN-1113.01.
                        source_topic: p.topic.to_string(),
                        extra: parsed_json,
                    };

                    let komand_type = komand.komand_type.to_lowercase();

                    // TIME OF DAY — the nineteenth preset, which is not
                    // a frequency and must never reach `khz_to_hz`.
                    //
                    // Any OTHER value on a frequency control disarms:
                    // the operator pressing 1 kHz, or moving the knob,
                    // has said what they want the generator to emit, and
                    // a mode that needs a second button to leave is a
                    // mode somebody gets stuck in.
                    if komand_type == "set" {
                        let word = msg.extra.get("value").and_then(|v| v.as_str());
                        match word.and_then(crate::time_of_day::read_arm) {
                            Some(crate::time_of_day::Arm::On(tier)) => {
                                // WHAT THE CLOCK WOULD SAY TO THIS INPUT,
                                // asked before arming rather than after.
                                // `tod` on an amplitude control is a
                                // control this agent has no answer for,
                                // and arming it anyway would put the time
                                // on the bench as VOLTS once a second.
                                let input = komand.input_name.clone();
                                if clock.value_for_input(&input).is_none() {
                                    eprintln!("   🕰️  [KOMAND TIME] {} armed '{}' on input '{}' — \
                                               the clock has nothing to say to that input; refused",
                                              p.topic, tier.word(), input);
                                    return;
                                }
                                eprintln!("   🕰️  [KOMAND TIME] {} is now reading the clock out loud \
                                           every {} on '{}' (offset {} min, clock {})",
                                          p.topic, tier.word(), input, config.utc_offset_minutes,
                                          if clock.measured() { "measured" } else { "unmeasured" });
                                // The arming write carries its readback, so
                                // the panel gets one honest answer about
                                // what actually stuck. The ticks after it do
                                // not: a query per second per instrument
                                // doubles the traffic on a shared GPIB bus
                                // to confirm a number this agent computed.
                                send_time_of_day(client, &config, &repo, &clock, &msg, true).await;
                                clocks.arm(&p.topic, tier, clock.micro_hz(), msg);
                                // WRITTEN DOWN AT THE MOMENT IT IS
                                // TRUE. The arming word itself cannot
                                // be retained — that is the refusal
                                // above — so this is the only record
                                // that survives the process.
                                crate::clock_ledger::publish_armed_ledger(client, &clocks).await;
                                return;
                            }
                            // DISARMED, AND NOTHING SENT. A checkbox has no
                            // other value to publish: unticking it would
                            // otherwise have to name a frequency, and the
                            // instrument would go there.
                            Some(crate::time_of_day::Arm::Off) => {
                                let dropped = clocks.disarm_same_input(&p.topic, &msg);
                                if !dropped.is_empty() {
                                    report_disarm(&p.topic, &dropped);
                                    crate::clock_ledger::publish_armed_ledger(client, &clocks).await;
                                }
                                return;
                            }
                            // Any OTHER value disarms too: the operator
                            // pressing 1 kHz, or moving the knob, has said
                            // what they want the generator to emit, and a
                            // mode that needs a second button to leave is a
                            // mode somebody gets stuck in. That write then
                            // goes on to be sent, which is the point of it.
                            None => {
                                // NOT `disarm(&p.topic)`. The press lands on the
                                // presets' own topic and the arm is on the tick
                                // boxes' — three widgets, one knob, three topics
                                // (PLAN-955.02). Keyed by the topic, this dropped
                                // an arm that was never there and left the clock
                                // writing over the number the operator had just
                                // asked for, once a second, for ever.
                                let dropped = clocks.disarm_same_input(&p.topic, &msg);
                                if !dropped.is_empty() {
                                    report_disarm(&p.topic, &dropped);
                                    crate::clock_ledger::publish_armed_ledger(client, &clocks).await;
                                }
                            }
                        }
                    }

                    match komand_type.as_str() {
                        "set" => verbs::set::handle(client, &config, &msg, &repo).await,
                        "rig" => verbs::rig::handle(client, &config, &msg, &repo).await,
                        "nab" => verbs::nab::handle(client, &config, &msg, &repo).await,
                        "do"  => verbs::do_cmd::handle(client, &config, &msg, &repo).await,
                        other => eprintln!("   ⚠️ [KOMAND] Unknown komand_type: {}", other),
                    }
                }
            }
        }
    }
}


/// Say what a disarm actually dropped, one line per topic.
///
/// The topic the write landed on is not necessarily the topic that was armed —
/// three widgets over one knob is the ordinary case on a generator panel — so
/// the line has to name both, or a bench log reads as though a control the
fn report_disarm(pressed: &str, dropped: &[String]) {
    for topic in dropped {
        if topic == pressed {
            eprintln!("   🕰️  [KOMAND TIME] {topic} has stopped telling the time");
        } else {
            eprintln!(
                "   🕰️  [KOMAND TIME] {topic} has stopped telling the time — the write that \
                 stopped it arrived on {pressed}, a sibling widget driving the same instrument \
                 input (PLAN-955.02)"
            );
        }
    }
}
