# Contracts — AUDIO.komand

← [Wiki home](../README.md)

Shared types come from `apkaudio-contracts` (`APK.plugin.SDK` tag `sdk-v2.5`, `Cargo.toml`).

## MQTT in

| Topic | Retained | Payload | Kept at |
|---|---|---|---|
| `APK.audio/Gui/#` (`[komand] topic_listen`) | config yes; presses no | `…/config` carries `komand_handler` (verb, command, converter, `target`, `model`, `params`, `asker`); value topics carry the value | `src/mqtt.rs`, `src/models.rs` |
| `APK.audio/System/Protocols/visa/Device/+/+/+/Reply` | — | instrument answer with `correlation_id` | `src/mqtt.rs`, `src/readings.rs` |
| `…/visa/Device/+/+/+/Reading/#` (only with refresh on) | yes | read back after restart | `src/refresh.rs` |
| `APK.audio/Komand/Clock/Armed` | yes | ledger of armed generators | `src/clock_ledger/` |
| `APK.audio/Time/Mark` | yes | only `offsetMs` is read | `src/time_of_day.rs` |
| `…/capture-recorder/incoming/record`, `…/incoming/kill/+` | yes | RECORD state and killed units | `src/refresh.rs` |
| `…/Protocols/komand/outgoing/selftest{,_run}` | yes / no | engage, then run | `src/self_test.rs` |

A retained GUI value never fires a command (`src/mqtt.rs` module comment).

## MQTT out

| Topic | Retained | Payload | Kept at |
|---|---|---|---|
| `<device>/Write` (VISA unit) | no | `{"command": <SCPI>, "correlation_id": <asker>}`; asker is `komand`, `komand:hour`, `komand:sweep`, `komand:refresh`, or the panel's `asker` | `src/asker.rs` `write_payload` |
| any other `target` | no | raw SCPI | same |
| `config.topic_publish` (`…/komand/pub`) | no | enveloped command for a handler with no target | `src/verbs/mod.rs` |
| `<device>/Reading/<Command>[/<field>]` | yes | contract `ControlValue`; `value` string or boolean, `unit`, `origin: "visa:<model>"` | `src/readings.rs` |
| `<device>/Reading/Sweep` | yes | contract `SpectrumSweep` | `src/sweep.rs` |
| `<device>/SelfTest` | yes | self-test report with `calibration` | `src/the_hour.rs` |
| `APK.audio/Time/Hour` | yes | `{phase, hour, since, until?, official, source:"komand", selfTest?, selfTestSteps?, rehearsal?, schemaVersion:1}`; phases `boom`, `reconnecting`, `self_test`, `running` | `src/the_hour.rs` |
| `…/komand/Activity` | no | `level`, `message`, optional `control_topic` | `src/verbs/mod.rs` |
| `APK.audio/Komand/monitor/{in,out}` | no | GUI payloads seen, SCPI sent | `topics::komand_monitor` |
| `APK.audio/System/Agents/komand` | yes | `AgentHeartbeat` with Last Will | `src/mqtt.rs` |
| `…/Protocols/komand/incoming/selftest{,_result,_report}` | yes | verdict and check table | `src/self_test.rs` |

## HTTP

`GET /status` and `GET /telemetry` on `127.0.0.1:8235` (`agent.toml`, `APK_TELEMETRY_PORT` moves it, 0 turns it off), served by `apk-plugin-runner` loopback.

## Command line

`apkaudio-komand` (agent) · `check-tables [--strict] [--snapshot F] [--against F]` · `build-links [--check]` · `build-trees [--check]` · `build-list [--check]` · `crossref [TYPE] [-v] [--emit]` (`src/main.rs`).

## Environment

`MQTT_HOST`, `MQTT_PORT`, `APK_MQTT_USERNAME`, `APK_MQTT_PASSWORD`, `KOMAND_REPO_PATH`, `KOMAND_ALL_FINDINGS`, `KOMAND_STRICT` (check.sh), `SERVER_NAME`, `TOPIC_ROOT`, `APKAUDIO_LOG_DIR`, `APKAUDIO_REPO`.

## config.ini `[komand]`

All keys are listed in `agent.toml` `[config] reads` and documented in `config.ini`: bus topics, `prefer_short_scpi`, `utc_offset_minutes`, `refresh_*`, `hour_*`, `sweep_*`, `enabled` (default false).

## Files

| File | Form |
|---|---|
| `INSTRUMENTS/INSTRUMENT.<Family>/<Model>/<Model>.komand` | JSON with `model`, `family`, `do`, `set`, `nab`, `rig`; each entry has `scpi`, and optional `scpiFast`, `arg`, `returns` |
| `<dir>/<dev>/<run>_<hour>_<part>.ndjson` | one `SpectrumSweep` per line (`src/sweep_record.rs`) |
| generated in INSTRUMENTS | `_komand/CommandList.csv/.xlsx`, `knownDevices.json` links, `commands_tree.md` |

## External standards

SCPI and IEEE 488.2 common commands (`*IDN?`, `*TST?`, `*RST`, `*CLS`, `*OPC?`).

## Additions: ignore topic, developer scripts and the Sony tool

| Contract | Direction | Detail | Kept at |
|---|---|---|---|
| `[komand] topic_ignore` (`APK.audio/System/Protocols/komand/ignore`) | subscribe side | a message on this topic is dropped | `src/config.rs:70`, `src/mqtt/handlers.rs:117` |
| Activity document | publish | also carries `servername`, `root`, `topic`, `source`, `ts`, and `control_topic` when known | `src/verbs/mod.rs:75-98` |

### `tools/sony_apr_p2.py` (Sony 9-pin, RS-422 at 38400; run by hand)

| Contract | Direction | Detail | Kept at |
|---|---|---|---|
| Arguments | CLI | `--unit 1..4`, `--port`, `--baud`, `--simulate`, `--broker`, `--iterations` | `tools/sony_apr_p2.py:156-162` |
| `APK.audio/System/Protocols/sony_apr/{unit}/outgoing/command` | subscribe | JSON `action`, `target_tc` | `tools/sony_apr_p2.py:181-193` |
| `…/sony_apr/{unit}/incoming/timecode`, `/counter`, `/status` | publish, not retained, each second | `{tc, drop_frame, ts}`, `{counter, unit, ts}`, `{status, unit, ts}` | `tools/sony_apr_p2.py:207-216` |

`tools/borrow_census.py <instruments folder>` reads `*.komand` files and writes nothing.

### Bench scripts in `captures/`

| Script | Contract | Kept at |
|---|---|---|
| `measure-the-rig.sh [--json]` | reads `APK_MQTT_HOST`, `APK_MQTT_PORT`, `APK_GPIB_GATEWAY`, `APK_GPIB_ADDRESSES` and `.rig/broker.env`; publishes nothing; exit code = number of the first failed rung | `captures/measure-the-rig.sh:25-44` |
| `provoke-1-four-verbs.sh`, `-2-targeted-panel.sh`, `-3-readback-and-reply.sh` | publish test widgets (`…/config`, then presses) under `APK.audio/Gui/Komands/` with `mosquitto_pub` | `captures/provoke-1-four-verbs.sh:9-57` |
