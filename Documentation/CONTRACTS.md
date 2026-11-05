# Contract Bindings — `AUDIO.komand`

What this agent puts on and takes off the bus, and which part of it comes from `apkaudio-contracts`
(`PODS/POD.THICK/NODE.BareMetal/SRC/contracts/rust`, also reachable as `<repo>/contracts`).
Checked against `src/` on 2026-10-30.

## From the contract (typed, not hand-spelled)

| Use | Contract item |
|---|---|
| Agent row `APK.audio/System/Agents/komand`, retained, with Last Will and a beat every `BEAT_INTERVAL_MS` | `heartbeat::heartbeat_lwt`, `AgentHeartbeat` |
| Armed-clock ledger `APK.audio/Komand/Clock/Armed`, retained | `topics::komand_clock_armed`, `komand_clock::ArmedLedger` |
| Time mark `APK.audio/Time/Mark` | `topics::time_mark` (asserted equal to `time_of_day::MARK_TOPIC` by a test) |
| Broker port and credentials | `topics::MQTT_DEFAULT_PORT`, `broker_auth::credentials` |

## Spelled in this crate

| Topic | Retained | Source |
|---|---|---|
| `APK.audio/Gui/#` (in, `[komand] topic_listen`, default `topics::gui_wildcard()`) | — | `src/config.rs`, `src/mqtt.rs` |
| `APK.audio/System/Protocols/visa/Device/+/+/+/Reply` (in) | `topics::visa_reply_wildcard()` | `src/mqtt.rs` |
| `<device>/Reading/<Command>[/<field>]` | yes — a reading is state; payload the contract's `ControlValue` (`readings::envelope`), `value` a string, or a boolean for a declared SCPI `BOOL` | `src/readings.rs`, `reading_topic` |
| `APK.audio/System/Protocols/visa/Device/+/+/+/Reading/#` (in, only with the refresh on) | `topics::visa_reading_wildcard()` | `src/mqtt.rs`, `src/refresh.rs` |
| `<device>/Write` (refresh, every `refresh_seconds`) | no — a query is an instant | `src/mqtt.rs` |
| `<target>` (`…/Write`) or `config.topic_publish` | no — a command is an event | `src/verbs/mod.rs` |
| `<config.topic>/Activity` | no | `src/verbs/mod.rs` |
| `APK.audio/Komand/monitor/{in,out}` (`topics::komand_monitor`) | no | `src/verbs/mod.rs`, `src/mqtt.rs` |
| `…/Protocols/komand/incoming/selftest{,_result,_report}` (`self_test::Report::publications`) | yes | `src/self_test.rs` |

This agent does **not** use the `incoming/{leaf}` / `outgoing/{leaf}` mailbox shape the protocol crates use; an
earlier version of this file said it did.

## Check

```bash
cargo test --offline     # with KOMAND_REPO_PATH=../INSTRUMENTS — see README
```
