// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The agent's broker session and event loop: subscribe, remember, dispatch.
//!
//! Owns the connection — heartbeat, Last Will, the `APK.audio/Gui/#` and reply
//! subscriptions — and the two caches that make a press actionable: the
//! `komand_handler` on each `/config` topic, and the last value seen on every
//! GUI topic, where a command's argument widgets keep the numbers it needs.
//!
//! A RETAINED publish is state and MUST NOT fire a command: the GUI publishes
//! control values retained, so a reconnect replays them all and would re-send
//! whatever each panel was last set to, `*RST` included. A momentary control
//! reports both edges, so DO and NAB act on the truthy one only — SET and RIG
//! must not, `false` being a legitimate value to send there.
//!
//! A reply is attributed by matching its SCPI back to a template before it is
//! split, then published RETAINED: a reading is state, not an event.

use crate::config::Config;
use crate::verbs;
use crate::repository::KomandRepository;
use log::error;
use rumqttc::{AsyncClient, MqttOptions, QoS, Event, Incoming};
use std::time::Duration;
use std::sync::Arc;
use std::collections::HashMap;
use apkaudio_contracts::topics::MQTT_DEFAULT_PORT;

/// How hard the broker must try with one publish. Ours, so a verb never names
/// the client crate's type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Qos {
    /// Events: narration, relayed SCPI, the mirror, readings.
    AtMostOnce,
    /// Records that must survive: the armed ledger, the self test, the beat.
    AtLeastOnce,
}

/// THE ONE THING THE VERBS AND THE CLOCK LEDGER NEED OF THE BUS (audit
/// 2026-10-30 #3). `rumqttc` is named in this file and nowhere else outside
/// tests: `verbs/*` and `clock_ledger/bus.rs` take `&impl Publisher`, so a verb
/// can be driven by an in-memory recorder (see `verbs::tests`) and the client
/// crate can change behind this trait. `send` rather than `publish`, so it
/// never shadows the client's own method.
pub trait Publisher: Send + Sync {
    fn send(
        &self,
        topic: impl Into<String> + Send,
        qos: Qos,
        retain: bool,
        payload: impl Into<Vec<u8>> + Send,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send;
}

impl Publisher for AsyncClient {
    async fn send(
        &self,
        topic: impl Into<String> + Send,
        qos: Qos,
        retain: bool,
        payload: impl Into<Vec<u8>> + Send,
    ) -> Result<(), String> {
        let qos = match qos {
            Qos::AtMostOnce => QoS::AtMostOnce,
            Qos::AtLeastOnce => QoS::AtLeastOnce,
        };
        // COUNTED (ROAD-3478): every verb, narration and ledger publish goes
        // through here, so a refused one is a `publish_failures` on /telemetry.
        let sent = self.publish(topic.into(), qos, retain, payload.into()).await;
        apk_plugin_runner::loopback::published(sent.is_ok());
        sent.map_err(|e| e.to_string())
    }
}

/// Is this GUI value a press, rather than the release that follows it?
///
/// Mirrors the orchestrator's rule for its own Rescan/Clear triggers, so the
/// whole system agrees on what counts as "the button was pressed".
pub(crate) fn is_truthy_trigger(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        serde_json::Value::String(s) => {
            s == "1" || s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("on")
        }
        _ => false,
    }
}

/// One time-of-day write, on the path every other press on that control takes.
///
/// The value goes in as the control's OWN quantity — kHz for a frequency input,
/// because that is what the eighteen constant presets beside it publish and what
/// `khz_to_hz` expects; an SCPI function name for a shape input. Arming changes
/// where the value comes from, never how it travels.
///
/// A control whose input the clock does not know is never armed (see the arming
/// branch), so the `unwrap_or_default` below is unreachable rather than lenient.
pub(crate) async fn send_time_of_day(
    client: &impl Publisher,
    config: &Config,
    repo: &KomandRepository,
    clock: &crate::time_of_day::Clock,
    incoming: &crate::models::IncomingMessage,
    with_readback: bool,
) {
    let mut message = incoming.clone();
    if let Some(handler) = message.komand_handler.as_mut() {
        if !with_readback {
            handler.readback.clear();
        }
    }
    let input = incoming.komand_handler.as_ref()
        .map(|h| h.input_name.clone())
        .unwrap_or_default();
    let spoken = clock.value_for_input(&input).unwrap_or_default();
    if let Some(obj) = message.extra.as_object_mut() {
        obj.insert("value".to_string(), serde_json::Value::String(spoken));
    }
    verbs::set::handle(client, config, &message, repo).await;
}

pub async fn start_mqtt_client(config: Config, repo: Arc<KomandRepository>) -> Result<(), Box<dyn std::error::Error>> {
    let client_id = format!("apkaudio-komand-agent-{}", std::process::id());
    let host = std::env::var("MQTT_HOST").unwrap_or_else(|_| "localhost".to_string());
    let port = std::env::var("MQTT_PORT").ok().and_then(|p| p.parse::<u16>().ok()).unwrap_or(MQTT_DEFAULT_PORT);
    let mut mqttoptions = MqttOptions::new(client_id, &host, port);
    mqttoptions.set_keep_alive(Duration::from_secs(5));
    if let Some((username, password)) = apkaudio_contracts::broker_auth::credentials() {
        mqttoptions.set_credentials(username, password);
    }
    // Increase max packet size to 256MB to handle massive APK.audio GUI retained JSON payloads
    mqttoptions.set_max_packet_size(256 * 1024 * 1024, 256 * 1024 * 1024);

    // v41 AgentHeartbeat (contracts H1/H2): retained beat + Last Will at
    // APK.audio/System/Agents/komand, typed by apkaudio-contracts — a broker kill
    // of this agent flips the retained status to "offline" automatically.
    let connected_at = apkaudio_contracts::time::from_unix_seconds(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
    );
    // The rev is in the WILL, not only on the online beat below — the will is
    // what the broker publishes over the retained beat when this agent dies,
    // and it was the one document that could not say which code died.
    // PLAN-856.03.
    let (hb_topic, lwt_payload) = apkaudio_contracts::heartbeat::heartbeat_lwt(
        "komand",
        &connected_at,
        None,
        Some(env!("CARGO_PKG_VERSION")),
    )?;
    mqttoptions.set_last_will(rumqttc::LastWill::new(
        &hb_topic,
        serde_json::to_vec(&lwt_payload)?,
        QoS::AtLeastOnce,
        true,
    ));

    let (client, mut eventloop) = AsyncClient::new(mqttoptions, 1024);

    let mut online_beat = lwt_payload.clone();
    online_beat.status = apkaudio_contracts::heartbeat::AgentHeartbeatStatus::Online;
    online_beat.pid = Some(std::process::id() as i64);
    client
        .publish(&hb_topic, QoS::AtLeastOnce, true, serde_json::to_vec(&online_beat)?)
        .await?;
    eprintln!("   💓 [KOMAND AGENT] AgentHeartbeat online (retained) at {} — LWT registered", hb_topic);

    // THE BEAT, and not just the birth announcement.
    //
    // The publish above ran once, at connect, and for a long time it was the
    // whole of this agent's liveness. That is not a heartbeat: it is retained,
    // so the broker went on answering every new subscriber with
    // `status: "online"` and a `lastBeat` frozen at connect time, whether this
    // process was running, wedged, or killed a day earlier. The only other
    // value the topic could ever carry was the Will, which meant the topic had
    // exactly two states and neither of them tracked the process.
    //
    // Measured 2026-08-30 (PLAN-161.02): this agent was running with no TCP
    // socket at all while `APK.audio/System/Agents/komand` still carried a
    // 20-minute-old document. The bus was not wrong -- it was answering a
    // question nobody had asked it since connect.
    //
    // Same fix, same reasoning, as `orchestrator/src/beat.rs`, which was
    // written for this defect and never ported here. The interval is the
    // contract's, not a second number invented beside it: BEAT_INTERVAL_MS and
    // STALE_AFTER_MS are one declared pair in apkaudio-contracts, so a reader's
    // staleness window and this agent's beat rate cannot drift apart.
    //
    // A cloned client, because the event loop below owns the original and
    // rumqttc only moves packets while that loop is polled -- the beat queues
    // its publish and the loop is what actually sends it.
    let beat_client = client.clone();
    let beat_topic = hb_topic.clone();
    let mut beat = online_beat.clone();
    tokio::spawn(async move {
        let interval =
            Duration::from_millis(apkaudio_contracts::heartbeat::BEAT_INTERVAL_MS);
        loop {
            tokio::time::sleep(interval).await;
            let now = apkaudio_contracts::time::from_unix_seconds(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_secs_f64())
                    .unwrap_or(0.0),
            );
            if let Ok(stamp) = now.parse() {
                beat.last_beat = stamp;
            }
            match serde_json::to_vec(&beat) {
                // Failure here is a broker that is down or reconnecting, which
                // the event loop below is already reporting. Beating at it
                // anyway is deliberate: the loop reconnects, and the next beat
                // is what tells the bus this agent came back.
                Ok(bytes) => {
                    apk_plugin_runner::loopback::published(beat_client
                        .publish(&beat_topic, QoS::AtLeastOnce, true, bytes)
                        .await
                        .is_ok());
                }
                Err(e) => error!("AgentHeartbeat serialise failed: {e:?}"),
            }
        }
    });
    eprintln!(
        "   💓 [KOMAND AGENT] beating every {}ms at {}",
        apkaudio_contracts::heartbeat::BEAT_INTERVAL_MS,
        hb_topic
    );

    // The GUI filter is `[komand] topic_listen`, defaulting to the contract's
    // `gui_wildcard()` — every control's `/config` and value topics live
    // under `APK.audio/Gui/`, so narrowing it narrows which panels can drive
    // an instrument.
    let listen_topic = config.topic_listen.as_str();
    eprintln!("   📡 [KOMAND AGENT] Subscribing to listen topic: {}", listen_topic);
    client.subscribe(listen_topic, QoS::AtMostOnce).await?;

    // Instrument replies, so they can be published as named readings.
    // See readings.rs for why a reply must be attributed before it is split.
    let reply_filter = apkaudio_contracts::topics::visa_reply_wildcard();
    eprintln!("   📡 [KOMAND AGENT] Subscribing to instrument replies: {}", reply_filter);
    client.subscribe(&reply_filter, QoS::AtMostOnce).await?;

    // REFRESH (refresh.rs): the retained readings say which queries each
    // device has answered, so a restarted agent can keep re-asking them.
    let mut refresh = crate::refresh::Refresh::new(&config.refresh_never);
    let refresh_on = config.refresh_seconds > 0 && refresh.armed();
    let reading_filter = apkaudio_contracts::topics::visa_reading_wildcard(None)
        .map_err(|e| format!("reading wildcard: {e:?}"))?;
    if refresh_on {
        eprintln!("   🔁 [KOMAND REFRESH] re-asking answered queries over {}s per host, at least {} ms apart; learning them from {}",
                  config.refresh_seconds, config.refresh_min_gap_ms, reading_filter);
        client.subscribe(&reading_filter, QoS::AtMostOnce).await?;
    } else {
        eprintln!("   ⏸️  [KOMAND REFRESH] off (refresh_seconds = {}, refresh_never {})",
                  config.refresh_seconds, if refresh.armed() { "set" } else { "empty" });
    }
    // Often enough to catch each host's turn; refresh.rs decides whose it is.
    let mut refresh_ticker = tokio::time::interval(Duration::from_millis(250));
    let mut hosts: HashMap<String, String> = HashMap::new();
    // Stopped until the retained RECORD says otherwise: off is safe.
    let mut recording = false;
    if refresh_on {
        client.subscribe(crate::refresh::RECORD_TOPIC, QoS::AtLeastOnce).await?;
        // K (KILL) per unit, retained: a killed unit is never re-asked (refresh.rs)
        client.subscribe(crate::refresh::KILL_FILTER, QoS::AtLeastOnce).await?;
    }
    refresh_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    refresh_ticker.tick().await; // the first tick is immediate; the first re-ask waits a period

    // THE AGENT'S OWN RECORD OF WHAT IT WAS DOING, subscribed to before
    // anything can arm: the broker replays it retained on connect, which is the
    // only moment a restarted agent can learn what it was following. Its own
    // publishes come back here too, and `adopt` drops what is already armed so
    // a reconnect cannot re-fire at an instrument.
    let armed_ledger_topic = apkaudio_contracts::topics::komand_clock_armed();
    eprintln!("   🕰️  [KOMAND AGENT] Subscribing to the armed-clock ledger: {}", armed_ledger_topic);
    client.subscribe(&armed_ledger_topic, QoS::AtLeastOnce).await?;

    // The bench's clock of record, for the TIME OF DAY preset — PLAN-458.01.
    // One more topic on a session that already holds one, and the only
    // subscriber `APK.audio/Time/Mark` has ever had.
    eprintln!("   🕰️  [KOMAND AGENT] Subscribing to the time signal: {}", crate::time_of_day::MARK_TOPIC);
    client.subscribe(crate::time_of_day::MARK_TOPIC, QoS::AtMostOnce).await?;

    // THE SELF-TEST MAILBOX. KOMAND is not hosted by apk-plugin-runner, so
    // this session is the only thing that can answer `outgoing/selftest` and
    // `outgoing/selftest_run` for it — see self_test.rs (BM-07).
    let mut selftest_register = apkaudio_contracts::self_test::Engagement::new();
    for input in crate::self_test::inputs()? {
        eprintln!("   🧪 [KOMAND AGENT] Subscribing to self-test input: {}", input);
        client.subscribe(&input, QoS::AtLeastOnce).await?;
    }

    // The monitor mirror, from the contract builder (BM-06).
    let (monitor_in, _) = crate::self_test::monitor_topics()?;

    // THE HOUR (`the_hour.rs`). Three subscriptions: every VISA device record
    // (`…/Device/+/+/+`, the write wildcard less its leaf — which instruments
    // are connected, and as what model), and the `outgoing/command` gesture
    // `hour_rehearse` that runs one cycle now. The hour document itself is
    // only published here, never read back.
    let device_filter = apkaudio_contracts::topics::visa_write_wildcard()
        .trim_end_matches(&format!("/{}", apkaudio_contracts::topics::DEVICE_WRITE_LEAF))
        .to_string();
    let device_root = device_filter.trim_end_matches("/+/+/+").to_string();
    let self_test_filter = format!("{device_filter}/{}", crate::the_hour::REPORT_LEAF);
    let (rehearse_topic, _) = apkaudio_contracts::baremetal_io::module_outgoing(crate::self_test::MODULE, "command")
        .map_err(|e| format!("rehearse topic: {e:?}"))?;
    if config.hour.enabled {
        eprintln!("   🕐 [KOMAND HOUR] the hour is law: boom {}s before every hour, self-test {}; devices from {}",
                  config.hour.lead_ms / 1000, if config.hour.self_test { "on" } else { "off" }, device_filter);
        client.subscribe(&device_filter, QoS::AtMostOnce).await?;
        client.subscribe(&rehearse_topic, QoS::AtMostOnce).await?;
        // Each device's last hourly report, retained: its calibration history goes on from it.
        client.subscribe(&self_test_filter, QoS::AtMostOnce).await?;
    } else {
        eprintln!("   ⏸️  [KOMAND HOUR] off (hour_enabled = false)");
    }

    // THE SWEEP RECORDER (`sweep.rs`): the same VISA device records say which
    // analyzers are connected; the recording is `sweep_record.rs`.
    let mut sweeper = crate::sweep::Sweeper::new(config.sweep.clone());
    let watch_devices = config.hour.enabled || sweeper.enabled() || refresh_on;
    let started_iso = apkaudio_contracts::time::iso_from_unix_ms(wall_ms());
    let mut recorder = crate::sweep_record::Recorder::new(
        if config.sweep_record {
            crate::sweep_record::resolve_dir(&config.sweep_record_dir, std::env::var("APKAUDIO_LOG_DIR").ok(),
                                             std::env::var("APKAUDIO_REPO").ok())
        } else {
            None
        },
        config.sweep_record_max_mb,
        &started_iso,
    );
    if sweeper.enabled() {
        eprintln!("   📈 [KOMAND SWEEP] every connected analyzer whose table can: full span {}, single sweep, \
                   trigger + trace + axis per write; recording to {}",
                  if config.sweep.full_span_on_start { "on appearance" } else { "never" },
                  recorder.dir().map(|d| d.display().to_string()).unwrap_or_else(|| "nowhere (sweep_record off or no log dir)".into()));
        if !config.hour.enabled {
            client.subscribe(&device_filter, QoS::AtMostOnce).await?;
        }
    } else {
        eprintln!("   ⏸️  [KOMAND SWEEP] off (sweep_enabled = false)");
    }
    // REFRESH re-asks only a unit its VISA record says is connected (refresh.rs): it needs them too
    if refresh_on && !config.hour.enabled && !sweeper.enabled() {
        client.subscribe(&device_filter, QoS::AtMostOnce).await?;
    }
    let mut sweep_ticker = tokio::time::interval(Duration::from_millis(50));
    sweep_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    // EVERY SUBSCRIPTION ABOVE, again on every reconnect. A broker session
    // that dropped (2026-11-05 00:16, `AwaitPingResp`) comes back with none of
    // them: KOMAND kept publishing and heard nothing — no replies, so no
    // readings — until it was restarted. The NMOS bridge learned this in
    // 2026-09; this is the same rule here.
    let mut resubscribe: Vec<(String, QoS)> = vec![
        (listen_topic.to_string(), QoS::AtMostOnce),
        (reply_filter.clone(), QoS::AtMostOnce),
        (armed_ledger_topic.clone(), QoS::AtLeastOnce),
        (crate::time_of_day::MARK_TOPIC.to_string(), QoS::AtMostOnce),
    ];
    if refresh_on {
        resubscribe.push((reading_filter.clone(), QoS::AtMostOnce));
        // RECORD and K (KILL): retained, so a reconnect replays them — but only if renewed
        resubscribe.push((crate::refresh::RECORD_TOPIC.to_string(), QoS::AtLeastOnce));
        resubscribe.push((crate::refresh::KILL_FILTER.to_string(), QoS::AtLeastOnce));
    }
    for input in crate::self_test::inputs()? {
        resubscribe.push((input, QoS::AtLeastOnce));
    }
    if config.hour.enabled {
        resubscribe.push((device_filter.clone(), QoS::AtMostOnce));
        resubscribe.push((rehearse_topic.clone(), QoS::AtMostOnce));
        resubscribe.push((self_test_filter.clone(), QoS::AtMostOnce));
    } else if sweeper.enabled() || refresh_on {
        resubscribe.push((device_filter.clone(), QoS::AtMostOnce));
    }
    let mut connected_before = false;
    // Device base -> (model segment, connected), from VISA's retained records.
    let mut devices: HashMap<String, (String, bool)> = HashMap::new();

    let mut topic_configs: HashMap<String, crate::models::KomandHandler> = HashMap::new();

    let mut clock = crate::time_of_day::Clock::new(config.utc_offset_minutes);

    let mut hour = crate::the_hour::TheHour::new(config.hour.clone(), config.utc_offset_minutes,
                                                 clock.official_unix_ms());
    let mut hour_ticker = tokio::time::interval(Duration::from_millis(250));
    hour_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    if config.hour.enabled {
        let boom = crate::the_hour::next_boom_ms(clock.official_unix_ms(), config.utc_offset_minutes,
                                                 config.hour.lead_ms);
        eprintln!("   🕐 [KOMAND HOUR] next boom {} (this host's clock until a Time/Mark is measured)",
                  apkaudio_contracts::time::iso_from_unix_ms(boom));
    }

    // The generators currently reading the clock out loud, keyed by the GUI
    // topic that armed them. One entry per instrument, so two generators can
    // say the time at once and a third can stay on 1 kHz.
    //
    // IT IS WRITTEN DOWN NOW, and that is PLAN-736.01. This was a bare
    // `HashMap` in this stack frame and nothing outlived the process: a KOMAND
    // restart forgot every armed clock while every tick box stayed ticked, and
    // the only symptom was a valid frequency that had stopped changing.
    // `clock_ledger` publishes it retained on a topic of its own and reads it
    // back at connect, so the retained-command refusal below does not have to
    // move an inch to fix the forgetting.
    let mut clocks = crate::clock_ledger::ClockLedger::new();

    // Last value seen on every GUI topic.
    //
    // An authored command block is an actuator plus its arguments as SIBLING
    // widgets — `.../Apply_Sine/Execute Command` next to `.../Apply_Sine/Input/freq`,
    // `/amp`, `/offset`. Each publishes to its own topic, so the press that fires
    // the command carries only its own `1`; the three numbers the SCPI needs are
    // elsewhere on the bus. Caching them is what lets `APPLy:SINusoid <freq>, <amp>,
    // <offset>` be filled from a single button press, which is how the templates
    // were authored to work and why they have never worked.
    //
    // Cheap: this agent already subscribes to APK.audio/Gui/# for the configs.
    let mut topic_values: HashMap<String, serde_json::Value> = HashMap::new();

    // THE TICK, and why it is not the mark.
    //
    // The Time Signal publishes one mark per scheduling pass and stops dead
    // when its browser tab is closed. A generator driven by arrivals would
    // freeze at whatever second that happened on and go on emitting it, which
    // is a clock that is wrong and looks right — the one failure mode a
    // reference must not have. So the mark disciplines and this drives.
    //
    // `Skip`, not `Burst`: a tick missed while an instrument was being written
    // to is a second that has already passed, and catching up would send a
    // queue of stale times as fast as GPIB would take them.
    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    // WHEN THE RESTORE DECIDES. `Some` from the moment a ledger is adopted
    // until the intents in it have been settled once; `None` at every other
    // time, so this branch cannot spin. A retained tick box arriving inside the
    // window is simply cached like every other GUI value and read when the
    // window closes.
    //
    // ARMED AT CONNECT AND NOT ONLY BY A LEDGER, which is PLAN-810.01. It used
    // to open only when the retained ledger arrived carrying at least one arm —
    // so on the bench where the operator TICKED A BOX WHILE THIS AGENT WAS DOWN
    // there was no ledger to open it, the boxes sat retained and unread, and
    // nothing ever arms. That is the reported defect's own face reached from
    // the other side: a ticked box over a generator emitting a valid frequency
    // that has stopped changing. The window now opens once on every start, and
    // a ledger arriving inside it still pushes it out.
    let mut settle_at: Option<tokio::time::Instant> =
        Some(tokio::time::Instant::now() + crate::clock_ledger::RESTORE_SETTLE);

    loop {
        let event = tokio::select! {
            // The retained flood has landed. Decide every restored arm once,
            // against a complete view of the tick boxes.
            _ = tokio::time::sleep_until(settle_at.unwrap_or_else(tokio::time::Instant::now)),
                if settle_at.is_some() =>
            {
                settle_at = None;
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
                if crate::clock_ledger::restore_armed_clocks(&client, &config, &repo, &clock, &mut clocks,
                                        &topic_configs, &topic_values).await {
                    crate::clock_ledger::publish_armed_ledger(&client, &clocks).await;
                }
                if clocks.pending_count() > 0 {
                    eprintln!("   🕰️  [KOMAND TIME] {} restored arm(s) name a control no panel has \
                               declared yet — held until one does",
                              clocks.pending_count());
                }
                continue;
            }
            // Only while something is armed — an idle agent has no business
            // waking once a second.
            // THE HOUR: a quarter-second look at the official clock. Paused
            // recording is the guards on the two arms below: no clock sends
            // and no refresh while the hour holds (a skipped clock slot is
            // sent on resume, not lost).
            _ = hour_ticker.tick(), if hour.enabled() => {
                let now = clock.official_unix_ms();
                let actions = hour.tick(now, clock.measured(), || {
                    hour_targets(&devices, &repo, &config.hour.self_test_command, &config.hour.calibration_commands)
                });
                perform_hour(&client, actions).await;
                continue;
            }
            // THE SWEEP RECORDER: a twentieth-of-a-second look, only while it
            // drives something. The hour's hold is its input, not a guard: the
            // sweeper must SEE the hold to drop an answer that lands inside it.
            _ = sweep_ticker.tick(), if sweeper.driving() > 0 => {
                let actions = sweeper.tick(wall_ms(), hour.held());
                perform_sweep(&client, &mut recorder, actions).await;
                continue;
            }
            _ = ticker.tick(), if !clocks.is_idle() && !hour.held() => {
                for msg in clocks.due(clock.micro_hz()) {
                    send_time_of_day(&client, &config, &repo, &clock, &msg, false).await;
                }
                continue;
            }
            _ = refresh_ticker.tick(), if refresh_on && recording && refresh.len() > 0 && !hour.held() => {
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
                continue;
            }
            ev = eventloop.poll() => ev,
        };
        match event {
            Ok(Event::Incoming(Incoming::Publish(p))) => {
                if p.topic == config.topic_ignore {
                    continue;
                }
                if p.topic == crate::refresh::RECORD_TOPIC {
                    recording = crate::refresh::record_on(&String::from_utf8_lossy(&p.payload));
                    continue;
                }
                if refresh.control(&p.topic, &p.payload) {
                    continue;
                }

                let payload = String::from_utf8_lossy(&p.payload);
                let payload_str = payload.to_string();

                if let Some(out) = crate::self_test::respond(&mut selftest_register, &p.topic, &payload_str, p.retain) {
                    for (topic, body, retain) in out {
                        apk_plugin_runner::loopback::published(client.publish(topic, QoS::AtLeastOnce, retain, body).await.is_ok());
                    }
                    continue;
                }

                // The time signal, and nothing else this agent does. Read
                // before the retained guard below, because this one IS state:
                // the mark is published retained on purpose, and the field
                // taken off it is a measured offset rather than an instant.
                // THE HOUR's inputs: a VISA device record (connected? which
                // model?) and the rehearsal gesture.
                // A device's retained hourly report: where its calibration history continues.
                if config.hour.enabled && p.topic.starts_with(&format!("{device_root}/"))
                    && p.topic.ends_with(&format!("/{}", crate::the_hour::REPORT_LEAF))
                    && p.topic[device_root.len() + 1..].split('/').count() == 4
                {
                    let base = p.topic.trim_end_matches(&format!("/{}", crate::the_hour::REPORT_LEAF));
                    hour.remember(base, &payload_str);
                    continue;
                }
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
                        for (base, (model, on)) in &devices {
                            if *on {
                                connected.push((base.clone(), model.clone(), sweeper.judge(&repo, model)));
                            }
                        }
                        let actions = sweeper.sync(&connected, wall_ms());
                        perform_sweep(&client, &mut recorder, actions).await;
                    }
                    continue;
                }
                if config.hour.enabled && p.topic == rehearse_topic {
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
                    continue;
                }

                if p.topic == crate::time_of_day::MARK_TOPIC {
                    if clock.ingest_mark(&payload_str) {
                        eprintln!("   🕰️  [KOMAND TIME] discipline moved on mark {} — official clock is {}",
                                  clock.marks(),
                                  if clock.measured() { "measured against NRC" } else { "this host's own, unmeasured" });
                    }
                    continue;
                }

                // THE ARMED LEDGER, and like the mark above it is read BEFORE
                // the retained guard because this one IS state — it is written
                // retained on purpose, by this agent, and carries no command.
                // Nothing here fires: it hands intents to `restore_armed_clocks`,
                // which asks the operator's tick boxes before putting anything
                // back on an instrument. PLAN-736.01.
                if p.topic == armed_ledger_topic {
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
                        settle_at = Some(tokio::time::Instant::now()
                            + crate::clock_ledger::RESTORE_SETTLE);
                    }
                    continue;
                }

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
                    continue;
                }

                // An instrument answered. Attribute it, split it, and publish
                // each value under its own name so listeners can bind by name
                // instead of counting separators.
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
                                perform_hour(&client, actions).await;
                            }
                        }
                        // The sweep recorder's own writes: read here, and by
                        // nothing below (its compound is no command of the table).
                        if sweeper.driving() > 0 && crate::asker::is_mine(&env, crate::asker::SWEEP) {
                            if let Some((base, _)) = crate::readings::device_base_and_model(&p.topic) {
                                let error = env.get("error").and_then(|v| v.as_str());
                                let raw_opt = env.get("raw").and_then(|v| v.as_str());
                                let (mine, actions) = sweeper.on_reply(&base, scpi, raw_opt, error, wall_ms(), hour.held());
                                perform_sweep(&client, &mut recorder, actions).await;
                                if mine {
                                    apk_plugin_runner::loopback::packet_received();
                                    continue;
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
                    continue;
                }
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
                                        && crate::clock_ledger::restore_armed_clocks(&client, &config, &repo, &clock,
                                                                &mut clocks, &topic_configs,
                                                                &topic_values).await
                                    {
                                        crate::clock_ledger::publish_armed_ledger(&client, &clocks).await;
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
                                continue;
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
                                        continue;
                                    }
                                }
                            }
                            eprintln!("   📡 [KOMAND MQTT] ⮜ RX EXECUTE: {} -> {}", p.topic, payload);
                            // A live press taken to execute — not a retained
                            // replay, not a release edge: a packet (ROAD-3478).
                            apk_plugin_runner::loopback::packet_received();
                            
                            if !komand.enable {
                                eprintln!("   ⚠️ [KOMAND] komand_handler is disabled for command '{}'. Skipping.", komand.command);
                                continue;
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
                                            continue;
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
                                        send_time_of_day(&client, &config, &repo, &clock, &msg, true).await;
                                        clocks.arm(&p.topic, tier, clock.micro_hz(), msg);
                                        // WRITTEN DOWN AT THE MOMENT IT IS
                                        // TRUE. The arming word itself cannot
                                        // be retained — that is the refusal
                                        // above — so this is the only record
                                        // that survives the process.
                                        crate::clock_ledger::publish_armed_ledger(&client, &clocks).await;
                                        continue;
                                    }
                                    // DISARMED, AND NOTHING SENT. A checkbox has no
                                    // other value to publish: unticking it would
                                    // otherwise have to name a frequency, and the
                                    // instrument would go there.
                                    Some(crate::time_of_day::Arm::Off) => {
                                        let dropped = clocks.disarm_same_input(&p.topic, &msg);
                                        if !dropped.is_empty() {
                                            report_disarm(&p.topic, &dropped);
                                            crate::clock_ledger::publish_armed_ledger(&client, &clocks).await;
                                        }
                                        continue;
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
                                            crate::clock_ledger::publish_armed_ledger(&client, &clocks).await;
                                        }
                                    }
                                }
                            }

                            match komand_type.as_str() {
                                "set" => verbs::set::handle(&client, &config, &msg, &repo).await,
                                "rig" => verbs::rig::handle(&client, &config, &msg, &repo).await,
                                "nab" => verbs::nab::handle(&client, &config, &msg, &repo).await,
                                "do"  => verbs::do_cmd::handle(&client, &config, &msg, &repo).await,
                                other => eprintln!("   ⚠️ [KOMAND] Unknown komand_type: {}", other),
                            }
                        }
                    }
                }
            }

            Ok(Event::Incoming(Incoming::ConnAck(_))) => {
                eprintln!("   ✅ [KOMAND AGENT] Connected successfully to the MQTT broker.");
                // The first session got the subscriptions above; every later
                // one has none. `try_`: this IS the loop that drains the queue.
                if connected_before {
                    for (topic, qos) in &resubscribe {
                        if let Err(e) = client.try_subscribe(topic.as_str(), *qos) {
                            error!("cannot resubscribe {topic}: {e:?}");
                        }
                    }
                    eprintln!("   🔁 [KOMAND AGENT] reconnected — {} subscription(s) renewed", resubscribe.len());
                }
                connected_before = true;
                // Say where the hour is — `running` and the coming hour on a
                // fresh start, which also clears a held document a previous
                // run left retained.
                if hour.enabled() {
                    if let crate::the_hour::Action::Announce(doc) = hour.announce(clock.official_unix_ms(), clock.measured()) {
                        apk_plugin_runner::loopback::published(client
                            .try_publish(crate::the_hour::HOUR_TOPIC, QoS::AtLeastOnce, true, doc.into_bytes())
                            .is_ok());
                    }
                }
            }
            Ok(_) => {} // Ignore other MQTT events
            Err(e) => {
                error!("MQTT Connection error: {:?}", e);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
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
    command: &str,
    calibration: &[String],
) -> Vec<crate::the_hour::Target> {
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
            })
        })
        .collect();
    out.sort_by(|a, b| a.base.cmp(&b.base));
    out
}

/// This host's wall clock, unix ms — the sweep's `ts` and its timing.
fn wall_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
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
