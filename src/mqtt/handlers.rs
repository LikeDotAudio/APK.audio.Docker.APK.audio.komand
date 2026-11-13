// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The event loop's handlers: the state a broker session keeps between
//! events ([`Agent`]), what each ticker does when it fires, and one function
//! per kind of bus topic. Split out of `start_mqtt_client` (ROAD-3758); the
//! client in `mqtt.rs` keeps the session, every subscription, the
//! resubscribe-on-reconnect and the dispatch.

use super::{send_time_of_day, wall_ms};
use crate::config::Config;
use crate::repository::KomandRepository;
use rumqttc::{AsyncClient, Publish, QoS};
use std::collections::HashMap;
use std::sync::Arc;

/// Everything the event loop remembers between events — the locals
/// `start_mqtt_client` used to hold in its own frame, under the same names.
pub(super) struct Agent {
    pub(super) client: AsyncClient,
    pub(super) config: Config,
    pub(super) repo: Arc<KomandRepository>,
    pub(super) refresh: crate::refresh::Refresh,
    pub(super) refresh_on: bool,
    pub(super) reading_filter: String,
    pub(super) hosts: HashMap<String, String>,
    pub(super) recording: bool,
    pub(super) selftest_register: apkaudio_contracts::self_test::Engagement,
    pub(super) monitor_in: String,
    pub(super) device_root: String,
    pub(super) rehearse_topic: String,
    pub(super) watch_devices: bool,
    pub(super) sweeper: crate::sweep::Sweeper,
    pub(super) recorder: crate::sweep_record::Recorder,
    pub(super) armed_ledger_topic: String,
    pub(super) devices: HashMap<String, (String, bool)>,
    pub(super) topic_configs: HashMap<String, crate::models::KomandHandler>,
    pub(super) clock: crate::time_of_day::Clock,
    pub(super) hour: crate::the_hour::TheHour,
    pub(super) clocks: crate::clock_ledger::ClockLedger,
    pub(super) topic_values: HashMap<String, serde_json::Value>,
    pub(super) settle_at: Option<tokio::time::Instant>,
}

impl Agent {
    /// The retained flood has landed: decide every restored arm once.
    pub(super) async fn on_settled(&mut self) {
        let Agent { ref client, ref config, ref repo, ref clock, ref mut clocks, ref topic_configs, ref topic_values, ref mut settle_at, .. } = *self;
        *settle_at = None;
        // THE BOXES THE LEDGER CANNOT KNOW ABOUT. A tick made while
        // this process was down published its arming word at nobody —
        // the word cannot be retained, which is the refusal below — so
        // the only surviving evidence is the retained box itself and
        // the retained `/config` beside it. Taken here, once, on the
        // same settled view of the flood the veto is decided on.
        let from_boxes = clocks.adopt_ticked_boxes(&topic_configs, &topic_values);
        if from_boxes > 0 {
            eprintln!("   🕰️  [KOMAND TIME] {} control(s) have a tick box set and no ledger \
                       entry — they were ticked while this agent was not running",
                      from_boxes);
        }
        if crate::clock_ledger::restore_armed_clocks(client, &config, &repo, &clock, &mut *clocks,
                                &topic_configs, &topic_values).await {
            crate::clock_ledger::publish_armed_ledger(client, &clocks).await;
        }
        if clocks.pending_count() > 0 {
            eprintln!("   🕰️  [KOMAND TIME] {} restored arm(s) name a control no panel has \
                       declared yet — held until one does",
                      clocks.pending_count());
        }
    }

    /// THE HOUR's quarter-second look at the official clock.
    pub(super) async fn on_hour_tick(&mut self) {
        let Agent { ref client, ref config, ref repo, ref clock, ref mut hour, ref devices, .. } = *self;
        let now = clock.official_unix_ms();
        let actions = hour.tick(now, clock.measured(), || {
            hour_targets(&devices, &repo, &config.hour)
        });
        perform_hour(client, actions).await;
    }

    /// THE SWEEP RECORDER's twentieth-of-a-second look.
    pub(super) async fn on_sweep_tick(&mut self) {
        let Agent { ref client, ref hour, ref mut sweeper, ref mut recorder, .. } = *self;
        let actions = sweeper.tick(wall_ms(), hour.held());
        perform_sweep(client, &mut *recorder, actions).await;
    }

    /// Once a second while something is armed: every due time-of-day write.
    pub(super) async fn on_clock_tick(&mut self) {
        let Agent { ref client, ref config, ref repo, ref clock, ref mut clocks, .. } = *self;
        for msg in clocks.due(clock.micro_hz()) {
            send_time_of_day(client, &config, &repo, &clock, &msg, false).await;
        }
    }

    /// REFRESH: re-ask what is due, paced per host.
    pub(super) async fn on_refresh_tick(&mut self) {
        let Agent { ref client, ref config, ref mut refresh, ref hosts, .. } = *self;
        let due = refresh.paced(wall_ms() as f64 / 1000.0, config.refresh_seconds as f64,
                                config.refresh_min_gap_ms as f64 / 1000.0,
                                apkaudio_contracts::topics::DEVICE_WRITE_LEAF,
                                |base| hosts.get(base).cloned());
        for (topic, scpi) in &due {
            // Not retained: a query is an instant, and a retained one
            // would be asked again by every write daemon that connects.
            apk_plugin_runner::loopback::published(
                client.publish(topic, QoS::AtLeastOnce, false, crate::asker::write_payload(topic, scpi, crate::asker::REFRESH)).await.is_ok());
        }
    }

    /// One incoming publish, by topic. Each handler takes the publish or
    /// passes it on; the first to take it ends it, as the loop's `continue`
    /// did when every arm was inline.
    pub(super) async fn on_publish(&mut self, p: &Publish) {
        let Agent { ref config, ref mut refresh, ref mut recording, .. } = *self;
        if p.topic == config.topic_ignore {
            return;
        }
        if p.topic == crate::refresh::RECORD_TOPIC {
            *recording = crate::refresh::record_on(&String::from_utf8_lossy(&p.payload));
            return;
        }
        if refresh.control(&p.topic, &p.payload) {
            return;
        }

        let payload = String::from_utf8_lossy(&p.payload);
        let payload_str = payload.to_string();

        if self.on_self_test(p, &payload_str).await {
            return;
        }

        // The time signal, and nothing else this agent does. Read
        // before the retained guard below, because this one IS state:
        // the mark is published retained on purpose, and the field
        // taken off it is a measured offset rather than an instant.
        // THE HOUR's inputs: a VISA device record (connected? which
        // model?) and the rehearsal gesture.
        // A device's retained hourly report: where its calibration history continues.
        if self.on_hour_report(p, &payload_str).await {
            return;
        }
        if self.on_device_record(p, &payload_str).await {
            return;
        }
        if self.on_rehearse(p, &payload_str).await {
            return;
        }
        if self.on_mark(p, &payload_str).await {
            return;
        }
        if self.on_armed_ledger(p).await {
            return;
        }
        if self.on_reading(p).await {
            return;
        }

        // An instrument answered. Attribute it, split it, and publish
        // each value under its own name so listeners can bind by name
        // instead of counting separators.
        if self.on_reply(p, &payload_str).await {
            return;
        }
        self.on_gui(p, &payload_str).await;
    }

    /// THE SELF-TEST MAILBOX (self_test.rs, BM-07).
    pub(super) async fn on_self_test(&mut self, p: &Publish, payload_str: &str) -> bool {
        let Agent { ref client, ref mut selftest_register, .. } = *self;
        if let Some(out) = crate::self_test::respond(&mut *selftest_register, &p.topic, &payload_str, p.retain) {
            for (topic, body, retain) in out {
                apk_plugin_runner::loopback::published(client.publish(topic, QoS::AtLeastOnce, retain, body).await.is_ok());
            }
            return true;
        }
        false
    }

    /// A device's retained hourly report: where its calibration history continues.
    pub(super) async fn on_hour_report(&mut self, p: &Publish, payload_str: &str) -> bool {
        let Agent { ref config, ref mut hour, ref device_root, .. } = *self;
        if config.hour.enabled && p.topic.starts_with(&format!("{device_root}/"))
            && p.topic.ends_with(&format!("/{}", crate::the_hour::REPORT_LEAF))
            && p.topic[device_root.len() + 1..].split('/').count() == 4
        {
            let base = p.topic.trim_end_matches(&format!("/{}", crate::the_hour::REPORT_LEAF));
            hour.remember(base, &payload_str);
            return true;
        }
        false
    }

    /// A VISA device record: connected? which model? (the hour, the sweep, REFRESH).
    pub(super) async fn on_device_record(&mut self, p: &Publish, payload_str: &str) -> bool {
        let Agent { ref client, ref repo, ref mut refresh, ref mut hosts, watch_devices, ref device_root, ref mut sweeper, ref mut recorder, ref mut devices, .. } = *self;
        if watch_devices && p.topic.starts_with(&format!("{device_root}/"))
            && p.topic[device_root.len() + 1..].split('/').count() == 3
        {
            if payload_str.trim().is_empty() {
                devices.remove(&p.topic);
                hosts.remove(p.topic.as_ref() as &str);
                refresh.record(&p.topic, None); // reaped: a tombstone, never re-asked
            } else if let Ok(doc) = serde_json::from_str::<serde_json::Value>(&payload_str) {
                if let Some(resource) = doc.get("resource").and_then(|v| v.as_str()) {
                    hosts.insert(p.topic.to_string(), crate::refresh::host_of_resource(resource));
                }
                let connected = doc.get("connected").and_then(|v| v.as_i64().or_else(|| v.as_bool().map(i64::from))) == Some(1);
                let reachable = doc.get("reachable").and_then(|v| v.as_i64().or_else(|| v.as_bool().map(i64::from))) != Some(0);
                refresh.record(&p.topic, Some(connected && reachable));
                if let Some((_, model)) = crate::readings::device_base_and_model(&format!("{}/_", p.topic)) {
                    devices.insert(p.topic.to_string(), (model, connected));
                }
            }
            if sweeper.enabled() {
                let mut connected: Vec<(String, String, Option<crate::sweep::Recipe>)> = Vec::new();
                for (base, (model, on)) in &*devices {
                    if *on {
                        connected.push((base.clone(), model.clone(), sweeper.judge(&repo, model)));
                    }
                }
                let actions = sweeper.sync(&connected, wall_ms());
                perform_sweep(client, &mut *recorder, actions).await;
            }
            return true;
        }
        false
    }

    /// THE HOUR's rehearsal gesture: one cycle now.
    pub(super) async fn on_rehearse(&mut self, p: &Publish, payload_str: &str) -> bool {
        let Agent { ref config, ref clock, ref mut hour, ref rehearse_topic, .. } = *self;
        if config.hour.enabled && p.topic == *rehearse_topic {
            if !p.retain && payload_str.contains("hour_rehearse") {
                let after = serde_json::from_str::<serde_json::Value>(&payload_str).ok()
                    .and_then(|v| v.get("after_seconds").and_then(|a| a.as_f64()))
                    .unwrap_or(2.0);
                let now = clock.official_unix_ms();
                if hour.rehearse(now, (after * 1000.0) as i64) {
                    eprintln!("   🕐 [KOMAND HOUR] REHEARSAL — one cycle, boom in {after}s");
                } else {
                    eprintln!("   🕐 [KOMAND HOUR] rehearsal refused: a cycle is already running");
                }
            }
            return true;
        }
        false
    }

    /// The time signal, and nothing else this agent does.
    pub(super) async fn on_mark(&mut self, p: &Publish, payload_str: &str) -> bool {
        let Agent { ref mut clock, .. } = *self;
        if p.topic == crate::time_of_day::MARK_TOPIC {
            if clock.ingest_mark(&payload_str) {
                eprintln!("   🕰️  [KOMAND TIME] discipline moved on mark {} — official clock is {}",
                          clock.marks(),
                          if clock.measured() { "measured against NRC" } else { "this host's own, unmeasured" });
            }
            return true;
        }
        false
    }

    /// THE ARMED LEDGER: intents handed to `restore_armed_clocks` (PLAN-736.01).
    pub(super) async fn on_armed_ledger(&mut self, p: &Publish) -> bool {
        let Agent { ref mut clocks, ref armed_ledger_topic, ref mut settle_at, .. } = *self;
        // THE ARMED LEDGER, and like the mark above it is read BEFORE
        // the retained guard because this one IS state — it is written
        // retained on purpose, by this agent, and carries no command.
        // Nothing here fires: it hands intents to `restore_armed_clocks`,
        // which asks the operator's tick boxes before putting anything
        // back on an instrument. PLAN-736.01.
        if p.topic == *armed_ledger_topic {
            let arms = apkaudio_contracts::komand_clock::ArmedLedger::read(&p.payload);
            let taken = clocks.adopt(arms);
            if taken > 0 {
                // NOT RESOLVED HERE. The tick boxes that get a veto are
                // retained too and are still arriving; deciding on a
                // half-delivered view of them is a coin toss. See
                // RESTORE_SETTLE.
                eprintln!("   🕰️  [KOMAND TIME] the ledger names {} control(s) that were \
                           following the clock — settling for {}s before re-arming",
                          taken, crate::clock_ledger::RESTORE_SETTLE.as_secs());
                *settle_at = Some(tokio::time::Instant::now()
                    + crate::clock_ledger::RESTORE_SETTLE);
            }
            return true;
        }
        false
    }

    /// A retained reading: learn the query that produced it (refresh.rs).
    pub(super) async fn on_reading(&mut self, p: &Publish) -> bool {
        let Agent { ref config, ref repo, ref mut refresh, refresh_on, ref reading_filter, .. } = *self;
        // A retained reading: learn the query that produced it (refresh.rs).
        if refresh_on && p.topic.contains("/Reading/") && p.topic.starts_with(reading_filter.trim_end_matches('#').split('+').next().unwrap_or("")) {
            if let Some((base, command)) = crate::refresh::reading_command(&p.topic) {
                if let Some((_, model)) = crate::readings::device_base_and_model(&format!("{base}/_")) {
                    if let Ok(scpi) = repo.get_scpi_form(&model, command, config.prefer_short_scpi) {
                        if refresh.remember(base, &scpi) {
                            eprintln!("   🔁 [KOMAND REFRESH] will re-ask {base} {scpi}");
                        }
                    }
                }
            }
            return true;
        }
        false
    }

    /// An instrument answered: the hour's and the sweep's own answers, then a reading per value.
    pub(super) async fn on_reply(&mut self, p: &Publish, payload_str: &str) -> bool {
        let Agent { ref client, ref repo, ref mut refresh, refresh_on, ref clock, ref mut hour, ref mut sweeper, ref mut recorder, .. } = *self;
        if p.topic.ends_with(&format!("/{}", apkaudio_contracts::topics::DEVICE_REPLY_LEAF)) {
            if let Ok(env) = serde_json::from_str::<serde_json::Value>(&payload_str) {
                let scpi = env.get("command").and_then(|v| v.as_str()).unwrap_or("");
                let raw = env.get("raw").and_then(|v| v.as_str()).unwrap_or("");
                // The hour's self-test answers — and a refused one,
                // which carries `error` and no `raw`.
                // ITS OWN ANSWERS ONLY (ROAD-3684): the hour and the
                // sweep take a /Reply by its asker's id, never by its
                // command text — Certify's *TST? is not the hour's.
                if hour.phase() == crate::the_hour::Phase::SelfTest && crate::asker::is_mine(&env, crate::asker::HOUR) {
                    if let Some((base, _)) = crate::readings::device_base_and_model(&p.topic) {
                        let error = env.get("error").and_then(|v| v.as_str());
                        let raw_opt = env.get("raw").and_then(|v| v.as_str());
                        let actions = hour.on_reply(&base, scpi, raw_opt, error,
                                                    clock.official_unix_ms(), clock.measured());
                        perform_hour(client, actions).await;
                    }
                }
                // The sweep recorder's own writes: read here, and by
                // nothing below (its compound is no command of the table).
                if sweeper.driving() > 0 && crate::asker::is_mine(&env, crate::asker::SWEEP) {
                    if let Some((base, _)) = crate::readings::device_base_and_model(&p.topic) {
                        let error = env.get("error").and_then(|v| v.as_str());
                        let raw_opt = env.get("raw").and_then(|v| v.as_str());
                        let (mine, actions) = sweeper.on_reply(&base, scpi, raw_opt, error, wall_ms(), hour.held());
                        perform_sweep(client, &mut *recorder, actions).await;
                        if mine {
                            apk_plugin_runner::loopback::packet_received();
                            return true;
                        }
                    }
                }
                if let Some((base, model)) = crate::readings::device_base_and_model(&p.topic) {
                    match repo.command_for_scpi(&model, scpi) {
                        Some(cmd_name) => {
                            // An instrument reply attributed to one of
                            // its commands: a packet (ROAD-3478).
                            apk_plugin_runner::loopback::packet_received();
                            let cmd_name = cmd_name.to_string();
                            let found = crate::readings::decompose(&repo, &model, &cmd_name, raw);
                            if refresh_on && !found.is_empty() && !raw.trim().is_empty()
                                && refresh.remember(&base, scpi) {
                                eprintln!("   🔁 [KOMAND REFRESH] will re-ask {base} {scpi}");
                            }
                            if found.is_empty() {
                                eprintln!("   ⚠️ [KOMAND READING] {model}/{cmd_name} declares no reply shape — nothing published");
                            }
                            for r in found {
                                let topic = crate::readings::reading_topic(&base, &cmd_name, &r.name);
                                // The contract's envelope (audit
                                // 2026-10-30 #2), not a json! literal:
                                // `{schemaVersion, value, unit?, origin, ts}`
                                // — `ts` is new and lets a reader tell a
                                // late reading from a current one.
                                let at_ms = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_millis() as i64)
                                    .unwrap_or(0);
                                let doc = match crate::readings::envelope(&model, &r, at_ms) {
                                    Ok(doc) => doc,
                                    Err(why) => {
                                        eprintln!("   ⚠️ [KOMAND READING] {model}/{cmd_name}: {why} — not published");
                                        continue;
                                    }
                                };
                                // RETAINED: a reading is state. A panel
                                // opened an hour later must find the
                                // instrument's last answer waiting for
                                // it rather than a blank control.
                                apk_plugin_runner::loopback::published(client
                                    .publish(&topic, QoS::AtMostOnce, true, doc.to_string().as_bytes())
                                    .await
                                    .is_ok());
                                eprintln!("   📥 [KOMAND READING] {} = {}{}", topic, r.value,
                                          r.unit.as_deref().map(|u| format!(" {u}")).unwrap_or_default());
                            }
                        }
                        None => eprintln!("   ⚠️ [KOMAND READING] no command in {model} matches reply to: {scpi}"),
                    }
                }
            }
            return true;
        }
        false
    }
}


/// Say what a disarm actually dropped, one line per topic.
///
/// The topic the write landed on is not necessarily the topic that was armed —
/// three widgets over one knob is the ordinary case on a generator panel — so
/// the line has to name both, or a bench log reads as though a control the
/// operator never touched stopped on its own. PLAN-955.02.
/// Every connected instrument whose model's table has the self-test command.
fn hour_targets(
    devices: &HashMap<String, (String, bool)>,
    repo: &KomandRepository,
    hour: &crate::the_hour::Settings,
) -> Vec<crate::the_hour::Target> {
    let (command, calibration) = (&hour.self_test_command, &hour.calibration_commands);
    let mut out: Vec<crate::the_hour::Target> = devices
        .iter()
        .filter(|(_, (_, connected))| *connected)
        .filter_map(|(base, (model, _))| {
            crate::the_hour::self_test_scpi(repo, model, command).map(|scpi| crate::the_hour::Target {
                base: base.clone(),
                model: model.clone(),
                scpi,
                // the model's OWN table's calibration queries, the same rule as its self-test
                cal: calibration.iter()
                    .filter_map(|c| crate::the_hour::self_test_scpi(repo, model, c).map(|q| (c.clone(), q)))
                    .collect(),
                // the steps after the test: each one's commands this model's own table has, once each
                after: hour.after_steps.iter().map(|(_, names)| {
                    let mut sent: Vec<String> = Vec::new();
                    for q in names.iter().filter_map(|n| crate::the_hour::own_command_scpi(repo, model, n)) {
                        if !sent.iter().any(|s| s.eq_ignore_ascii_case(&q)) {
                            sent.push(q);
                        }
                    }
                    sent
                }).collect(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.base.cmp(&b.base));
    out
}

/// Put the sweep recorder's actions on the bus and in the recording.
async fn perform_sweep(client: &AsyncClient, recorder: &mut crate::sweep_record::Recorder,
                       actions: Vec<crate::sweep::Action>) {
    use crate::sweep::Action;
    for action in actions {
        match action {
            Action::Send { topic, scpi } => {
                let payload = crate::asker::write_payload(&topic, &scpi, crate::asker::SWEEP);
                apk_plugin_runner::loopback::published(client
                    .publish(topic, QoS::AtLeastOnce, false, payload).await.is_ok());
            }
            Action::Sweep { topic, device, body } => {
                // RETAINED: a view opened later draws the last sweep at once.
                apk_plugin_runner::loopback::published(client
                    .publish(&topic, QoS::AtMostOnce, true, body.clone().into_bytes()).await.is_ok());
                let doc: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
                let n = doc["sweep"].as_u64().unwrap_or(0);
                let ts = doc["ts"].as_str().unwrap_or("").to_string();
                let recorded = if recorder.dir().is_some() {
                    match recorder.record(&device, &ts, &body) {
                        Ok(path) => Some(path.display().to_string()),
                        Err(why) => {
                            eprintln!("   ❌ [KOMAND SWEEP] not recorded: {why}");
                            None
                        }
                    }
                } else {
                    None
                };
                // Said for the first few and then every hundredth, not every
                // sweep: going hard is several a second.
                if n <= 3 || n % 100 == 0 {
                    eprintln!("   📈 [KOMAND SWEEP] {topic} #{n}: {} pts {}–{} Hz in {} ms{}",
                              doc["points"], doc["startHz"], doc["stopHz"], doc["sweepMs"],
                              recorded.map(|p| format!(" → {p}")).unwrap_or_default());
                }
            }
            Action::Say(line) => eprintln!("   📈 [KOMAND SWEEP] {line}"),
        }
    }
}

/// Put the hour's actions on the bus, and say each one.
async fn perform_hour(client: &AsyncClient, actions: Vec<crate::the_hour::Action>) {
    use crate::the_hour::Action;
    for action in actions {
        match action {
            Action::Announce(doc) => {
                eprintln!("   🕐 [KOMAND HOUR] {} → {}", crate::the_hour::HOUR_TOPIC, doc);
                apk_plugin_runner::loopback::published(client
                    .publish(crate::the_hour::HOUR_TOPIC, QoS::AtLeastOnce, true, doc.into_bytes()).await.is_ok());
            }
            Action::Send { topic, scpi } => {
                eprintln!("   🧪 [KOMAND HOUR] self-test: {topic} ← {scpi}");
                let payload = crate::asker::write_payload(&topic, &scpi, crate::asker::HOUR);
                apk_plugin_runner::loopback::published(client
                    .publish(topic, QoS::AtLeastOnce, false, payload).await.is_ok());
            }
            Action::Report { topic, body } => {
                eprintln!("   🧪 [KOMAND HOUR] report {topic}: {body}");
                apk_plugin_runner::loopback::published(client
                    .publish(topic, QoS::AtLeastOnce, true, body.into_bytes()).await.is_ok());
            }
        }
    }
}
