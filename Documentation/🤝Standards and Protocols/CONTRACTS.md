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
| `APK.audio/Time/Mark` | yes | `measured` and `offsetMs` are read | `src/time_of_day.rs:231-236` |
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

## Names in the source that are not contracts

The source holds these names. Each one is not a contract, for the reason given.

| Name | File and line | Why |
|---|---|---|
| `APK.audio/Gui/Komands/DMM/Set_Integration_NPLC_targeted` | `captures/provoke-2-targeted-panel.sh:24` | test value in a bench script: the `correlation_id` in a simulated instrument reply; instance of the widget topic `APK.audio/Gui/Komands/…` |
| `APK.audio/Gui/Komands/DMM/Set_Resolution_Nplcycles_targeted` | `captures/provoke-3-readback-and-reply.sh:23` | test value in a bench script: the `correlation_id` in a simulated instrument reply; instance of the widget topic `APK.audio/Gui/Komands/…` |
| `APK.audio/System/Protocols/visa/Device/Spectrum/N9340B/Dev0` | `src/readings.rs:146` | test value in unit test code: instance of pattern `APK.audio/System/Protocols/<protocol>/Device/<device path>` |
| `APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB2` | `src/refresh.rs:255` | test value in unit test code: instance of pattern `APK.audio/System/Protocols/<protocol>/Device/<device path>` |
| `APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB3` | `src/refresh.rs:256` | test value in unit test code: instance of pattern `APK.audio/System/Protocols/<protocol>/Device/<device path>` |
| `APK.audio/System/Protocols/visa/Device/Power/66104A/Dev730-7` | `src/refresh.rs:271` | test value in unit test code: instance of pattern `APK.audio/System/Protocols/<protocol>/Device/<device path>` |
| `APK.audio/System/Protocols/visa/Device/Load/6060B/Dev722` | `src/refresh.rs:280` | test value in unit test code: instance of pattern `APK.audio/System/Protocols/<protocol>/Device/<device path>` |
| `APK.audio/System/Protocols/visa/Device/Spectrum/N9340B/DevCN03480580` | `src/sweep.rs:540` | test value in unit test code: instance of pattern `APK.audio/System/Protocols/<protocol>/Device/<device path>` |
| `APK.audio/System/Protocols/visa/Device/DMM/34401A` | `src/the_hour.rs:708` | test value in unit test code: instance of pattern `APK.audio/System/Protocols/<protocol>/Device/<device path>` |
| `APK.audio/Gui/Bench/Gen1/Frequency` | `src/verbs/mod.rs:577` | test value in unit test code: instance of pattern `APK.audio/Gui/<panel path>` |

## Session and subscriptions

| Contract | Detail | Kept at |
|---|---|---|
| Broker session | `MQTT_HOST` (default `localhost`), `MQTT_PORT`; client id `apkaudio-komand-agent-<pid>`; keepalive 5 s; packet ceiling 256 MiB; request queue 1024; subscriptions are made again after a reconnect | `src/mqtt.rs:127-139` |
| QoS | armed ledger, RECORD, KILL and self-test inputs subscribe at QoS 1; the others at QoS 0 | `src/mqtt.rs:242-382` |
| `…/visa/Device/+/+/+` | subscribe: device document, fields `resource`, `connected`, `reachable`; an empty payload removes the unit | `src/mqtt/handlers.rs:197-228` |
| `…/visa/Device/+/+/+/SelfTest` | subscribe: the previous report is read back | `src/mqtt/handlers.rs:183-192` |
| Rehearsal | `…/komand/outgoing/command` (`module_outgoing`), payload contains `hour_rehearse`, optional `after_seconds` (default 2); not retained | `src/mqtt/handlers.rs:233-247`, `src/mqtt.rs:314` |
| Reply envelope | `command`, `raw`, `error`, `correlation_id`; readings are published retained at QoS 0, a refresh re-ask at QoS 1 | `src/mqtt/handlers.rs:316-399` |

## Panel handler (`komand_handler`)

| Contract | Detail | Kept at |
|---|---|---|
| Fields | `enable`, `komand_type` (`set`, `rig`, `nab`, `do`), `sub_path`, `command`, `input_name`, `converter`, `readback` (comma list of command names sent after the command), `target`, `model` (else message `model`, else `device`), `params`, `asker` | `src/models.rs:23-98`, `src/verbs/mod.rs:225-275,455-462` |
| Values | `value` or the field named by `input_name`; sibling `Input/<leaf>` widgets are merged; `do` and `nab` fire only on a true value (`true`, non-zero number, `"1"`, `"true"`, `"on"`) | `src/mqtt/gui.rs:108-156`, `src/mqtt.rs:82-89` |
| `full_id` | when the message has it, `do`, `nab` and `rig` send `{correlation_id, command}` as the enveloped form | `src/verbs/do_cmd.rs:49-56`, `src/verbs/nab.rs:45-52`, `src/verbs/rig.rs:63-70` |
| `set` of an ON/OFF pair | a `set` of `X` with a true or false value uses `X_ON` or `X_OFF` when the table has no `X` | `src/verbs/set.rs:50-80` |
| Placeholders | `<name>` is filled from `params`, then the message field of that name, then the value; an unfilled name stops the command | `src/verbs/mod.rs:372-447` |
| Converters | `mhz_to_hz`, `hz_to_mhz`, `khz_to_hz`, `hz_to_khz`, `v_to_mv`, `mv_to_v`, `bool_on_off` / `bool_to_int`, `bool_off_on`, `bool_1_0` | `src/converters.rs:100-140` |
| Numbers | trailing zeros of a decimal are removed before they are sent | `src/verbs/mod.rs:341-362` |
| Refusals | an undeclared, ambiguous or unfilled command sends nothing and writes an `error` line on `…/komand/Activity` | `src/verbs/mod.rs:146-217` |

## TIME OF DAY

| Contract | Detail | Kept at |
|---|---|---|
| Values | `tod` or `tod:1s`, `tod:1m`, `tod:15m`, `tod:1h`, `tod:off` | `src/time_of_day.rs:106-113` |
| What a generator gets | input `freq` (kHz, the time written as hour.minute-second digits) and, for the hour tier, `shape` (`SQU`, `SIN`, `RAMP` by hour) | `src/time_of_day.rs:102,237-242` |
| Tick boxes | leaf `<control>/Tick/{second,minute,quarter,hour}` | `src/clock_ledger/tick_boxes.rs:18,84` |

## config.ini defaults

The file is `config.ini` in the working folder (`src/main.rs:118`). Keys and code defaults are at `src/config.rs:57-163` and `src/sweep.rs:63-81`.

| Key | Default |
|---|---|
| `enabled`, `prefer_short_scpi`, `utc_offset_minutes` | false, false, 0 |
| `refresh_seconds`, `refresh_min_gap_ms`, `refresh_never` | 0 (the shipped file sets 240), 1000, empty |
| `hour_enabled`, `hour_lead_seconds`, `hour_boom_seconds` | true, 10, 3 (not more than the lead) |
| `hour_self_test`, `_timeout_seconds`, `_command` | true, 60, `Get_Tst` |
| `hour_calibration_commands` | `Get_Calibrate_Date,Get_Calibrate_Time,Get_Calibration_Count` |
| `hour_reset_seconds`, `hour_reset_commands` | 45, `Reset_Device` |
| `hour_clear_seconds`, `hour_clear_commands` | 60, `Clear_Status,Do_Cls,Do_Clear_Status,Do_System_Beeper` (an empty list turns the step off) |
| `sweep_enabled`, `sweep_full_span_on_start`, `sweep_record` | true, true, true |
| `sweep_unit`, `sweep_pause_seconds`, `sweep_reply_timeout_seconds` | `dBm`, 0, 45 |
| `sweep_retry_seconds`, `sweep_record_dir`, `sweep_record_max_mb` | 5 (backs off to 60 s), empty, 64 |

`sweep_{full_span,single,trigger,trace,start,stop,center,span,rbw,time}_scpi` replace the SCPI that the sweep sends.

## Published documents

| Document | Fields | Kept at |
|---|---|---|
| Sweep | `schemaVersion`, `device`, `model`, `startHz`, `stopHz`, `centerHz`, `spanHz`, `points`, `unit`, `trace[]`, `sweep`, `ts`, `sweepMs`, optional `rbwHz`, `sweepTimeS` | `src/sweep.rs:306-328` |
| Sweep record folder | `sweep_record_dir`, else `$APKAUDIO_LOG_DIR/Spectrum-Sweeps`, else `$APKAUDIO_REPO/Documentation/LOGS/komand/Spectrum-Sweeps`; file `<device>/run-<yyyymmddThhmmss>_<hour>_<part, 3 digits>.ndjson` | `src/sweep_record.rs:50-59` |
| `Time/Hour` extras | `expected`, `selfTestSteps[{at,commands}]`, `selfTest{tested,passed,failed}` | `src/the_hour.rs:484-491` |
| Self-test report | `device`, `model`, `hour`, `code`, `problem` (`self_test_failed`, `device_unreachable`), `after[{at,sent}]`, `calibration{answers,count,count_since,count_was,date,time,last,last_ms,last_from,since_days,why}`; `*TST?` answer 0 is a pass | `src/the_hour.rs:175-183,239-360,616-636` |
| Agent self-test check ids | `landing_spots_build`, `config_section_still_names_this_module`, `the_monitor_mirror_is_the_contracts`, `the_compiled_in_config_parses`, `the_broker_session_carried_this_press` | `src/self_test.rs:35-157` |

## Command tables and repository tools

| Contract | Detail | Kept at |
|---|---|---|
| Table entry | `scpi`, `scpiFast`, `description`, `args`, `arg{kind,values,min,max,unit}`, `returns{count,type,unit,separator,fields[{name,unit,type}]}`, `group`, `subsystem`, `unverified`, `retired` + `retired_because`, `alias_of` | `src/tools/list.rs:130-180`, `src/tools/validate.rs:170-361` |
| `check-tables` rules | a `nab` asks a question (or returns type `HOYI`) and has `returns.count`; no other verb has `?` or `returns`; `set` and `rig` have `arg`; an `enum` has `values`; `scpiFast` is the SCPI short form | `src/tools/validate.rs:236-359` |
| Family and model | family = first folder, the `INSTRUMENT.` prefix removed; a missing command is borrowed from another model only when the donors agree (same family first) | `src/repository.rs:27-32` |
| Tree search | `KOMAND_REPO_PATH`, else the first folder upward with `_komand/`; shared files are read from `_komand/` first | `src/tools/mod.rs:40-97` |
| `knownDevices.json` | per model `manufacturer`, `type`, `notes`, `commands` (path of the table) | `src/tools/links.rs:34,68-112` |
| `CommandList.csv` / `.xlsx` | columns `Family, Model, Verb, Command, Description, SCPI, SCPI (short), Arguments, Arg kind, Arg values, Instance params, Group, Subsystem, Returns, Return type, Return unit, Return fields, SCPI statements, Unverified, File`; CRLF CSV | `src/tools/list.rs:33-54,189-201` |
| `commands_tree.md` | the generated block is between `<!-- BEGIN GENERATED — apkaudio-komand build-trees -->` and `<!-- END GENERATED -->`; two older BEGIN markers are accepted | `src/tools/trees.rs:20-29,350-366` |
| `crossref` | reads `manifest.json` and the family GUI JSON; a control is bound when it has `komand_handler` or `komand_readout: true` | `src/tools/crossref.rs:184-234,482-509` |
| `check-tables` files | `--snapshot` writes `{model: count}`; `command_count.floor.json` holds minimum counts; `accepted_residue.json` is `{accepted:[{model,where}]}` | `src/tools/validate.rs:456-601`, `src/tools/command_count.floor.json` |

## Additional environment

| Name | Detail | Kept at |
|---|---|---|
| `SERVER_NAME`, `TOPIC_ROOT` | defaults `APK-Shop`, `APK.audio/System`; written into Activity lines | `src/verbs/mod.rs:77-78` |
| `APKAUDIO_LOG_DIR`, `APKAUDIO_REPO` | sweep record folder | `src/mqtt.rs:334-335` |

## Audit coverage

Read line by line (comments, blank lines and test modules removed): `Cargo.toml`, `README.md`, `agent.toml`, `check.sh`, `config.ini`, the Rust sources in `src/` including `src/clock_ledger/`, `src/mqtt/`, `src/verbs/` and `src/tools/`, `src/tools/command_count.floor.json`, `tools/borrow_census.py`, `tools/sony_apr_p2.py` and the scripts in `captures/`.

Not read or not complete: `src/tools/accepted_residue.json` (only its use), `tests.rs` and test-support code, the `captures/*.txt` and `*.md` records (bulk data), `Cargo.lock`, the `apkaudio-contracts` and `apk-plugin-runner` crates, and the command tables, which belong to the INSTRUMENTS repositories.
