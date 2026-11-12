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

mod gui;
mod handlers;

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
    let refresh = crate::refresh::Refresh::new(&config.refresh_never);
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
    let hosts: HashMap<String, String> = HashMap::new();
    // Stopped until the retained RECORD says otherwise: off is safe.
    let recording = false;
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
    let selftest_register = apkaudio_contracts::self_test::Engagement::new();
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
    let sweeper = crate::sweep::Sweeper::new(config.sweep.clone());
    let watch_devices = config.hour.enabled || sweeper.enabled() || refresh_on;
    let started_iso = apkaudio_contracts::time::iso_from_unix_ms(wall_ms());
    let recorder = crate::sweep_record::Recorder::new(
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
    let devices: HashMap<String, (String, bool)> = HashMap::new();

    let topic_configs: HashMap<String, crate::models::KomandHandler> = HashMap::new();

    let clock = crate::time_of_day::Clock::new(config.utc_offset_minutes);

    let hour = crate::the_hour::TheHour::new(config.hour.clone(), config.utc_offset_minutes,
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
    let clocks = crate::clock_ledger::ClockLedger::new();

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
    let topic_values: HashMap<String, serde_json::Value> = HashMap::new();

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
    let settle_at: Option<tokio::time::Instant> =
        Some(tokio::time::Instant::now() + crate::clock_ledger::RESTORE_SETTLE);
    let mut agent = handlers::Agent {
        client, config, repo, refresh, refresh_on, reading_filter, hosts, recording,
        selftest_register, monitor_in, device_root, rehearse_topic, watch_devices,
        sweeper, recorder, armed_ledger_topic, devices, topic_configs, clock, hour,
        clocks, topic_values, settle_at,
    };

    loop {
        let event = tokio::select! {
            // The retained flood has landed. Decide every restored arm once,
            // against a complete view of the tick boxes.
            _ = tokio::time::sleep_until(agent.settle_at.unwrap_or_else(tokio::time::Instant::now)),
                if agent.settle_at.is_some() =>
            {
                agent.on_settled().await;
                continue;
            }
            // Only while something is armed — an idle agent has no business
            // waking once a second.
            // THE HOUR: a quarter-second look at the official clock. Paused
            // recording is the guards on the two arms below: no clock sends
            // and no refresh while the hour holds (a skipped clock slot is
            // sent on resume, not lost).
            _ = hour_ticker.tick(), if agent.hour.enabled() => {
                agent.on_hour_tick().await;
                continue;
            }
            // THE SWEEP RECORDER: a twentieth-of-a-second look, only while it
            // drives something. The hour's hold is its input, not a guard: the
            // sweeper must SEE the hold to drop an answer that lands inside it.
            _ = sweep_ticker.tick(), if agent.sweeper.driving() > 0 => {
                agent.on_sweep_tick().await;
                continue;
            }
            _ = ticker.tick(), if !agent.clocks.is_idle() && !agent.hour.held() => {
                agent.on_clock_tick().await;
                continue;
            }
            _ = refresh_ticker.tick(), if agent.refresh_on && agent.recording && agent.refresh.len() > 0 && !agent.hour.held() => {
                agent.on_refresh_tick().await;
                continue;
            }
            ev = eventloop.poll() => ev,
        };
        match event {
            Ok(Event::Incoming(Incoming::Publish(p))) => {
                agent.on_publish(&p).await;
            }

            Ok(Event::Incoming(Incoming::ConnAck(_))) => {
                eprintln!("   ✅ [KOMAND AGENT] Connected successfully to the MQTT broker.");
                // The first session got the subscriptions above; every later
                // one has none. `try_`: this IS the loop that drains the queue.
                if connected_before {
                    for (topic, qos) in &resubscribe {
                        if let Err(e) = agent.client.try_subscribe(topic.as_str(), *qos) {
                            error!("cannot resubscribe {topic}: {e:?}");
                        }
                    }
                    eprintln!("   🔁 [KOMAND AGENT] reconnected — {} subscription(s) renewed", resubscribe.len());
                }
                connected_before = true;
                // Say where the hour is — `running` and the coming hour on a
                // fresh start, which also clears a held document a previous
                // run left retained.
                if agent.hour.enabled() {
                    if let crate::the_hour::Action::Announce(doc) = agent.hour.announce(agent.clock.official_unix_ms(), agent.clock.measured()) {
                        apk_plugin_runner::loopback::published(agent.client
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


/// This host's wall clock, unix ms — the sweep's `ts` and its timing.
fn wall_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
