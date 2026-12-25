# Architecture — AUDIO.komand

← [Wiki home](../README.md) · the bus surface is in [CONTRACTS.md](../%F0%9F%A4%9DStandards%20and%20Protocols/CONTRACTS.md)

One Rust binary, `apkaudio-komand` (crate in `Cargo.toml`, its own empty `[workspace]`, plus `apkaudio-contracts` and `apk-plugin-runner` from the `APK.plugin.SDK` tag `sdk-v2.5`).

## Two modes

| Invocation | What runs | Entry |
|---|---|---|
| no subcommand | the **agent** — an MQTT client turning GUI presses into SCPI and replies into readings | `src/main.rs` → `mqtt::start_mqtt_client` |
| `check-tables`, `build-links`, `build-trees`, `build-list`, `crossref` | a **build-time tool** over the command tables, then exit with its code | `src/main.rs` (clap) → `src/tools/*.rs` |

## Finding the tables

`tools::komand_root()` (`src/tools/mod.rs`): `KOMAND_REPO_PATH` if it is a directory, else walk up from the working directory to the first directory that is — or has a child that is — a tree holding `_komand/`. In a checkout that is `../INSTRUMENTS`; in the `Node-BareMetal` image `KOMAND_REPO_PATH=/app/Instruments`. `KomandRepository::new` (`src/repository.rs`) loads every `INSTRUMENT.<Family>/<Model>/<Model>.komand`; `family_name` strips the `INSTRUMENT.` prefix.

## The agent's data flow

1. **Start** (`src/main.rs`): read `config.ini` from the working directory (`config::load_config`); exit if `enabled` is false; load the tables.
2. **Connect** (`src/mqtt.rs`): broker from `MQTT_HOST`/`MQTT_PORT`, credentials via `apkaudio_contracts::broker_auth`; retained `AgentHeartbeat` at `APK.audio/System/Agents/komand` with a Last Will.
3. **Subscribe**: `[komand] topic_listen` (default and shipped value `APK.audio/Gui/#`), the VISA reply filter `APK.audio/System/Protocols/visa/Device/+/+/+/Reply` (`topics::visa_reply_wildcard()`), the armed-clock ledger `APK.audio/Komand/Clock/Armed`, `APK.audio/Time/Mark`, and — when the refresh is on — the retained readings `…/visa/Device/+/+/+/Reading/#` (`topics::visa_reading_wildcard`). Every subscription is kept in one list and renewed on each reconnect after the first (a session that dropped once used to come back deaf: it kept publishing and heard no reply).
4. **Cache**: every `…/config` topic's `komand_handler` (`src/models.rs` `KomandHandler`: verb, command, converter, `target`, `model`, `params`) and the last value of every GUI topic.
5. **Press**: a non-retained value on a topic with a handler dispatches one of four verbs (`src/verbs/`): **DO** (`do_cmd.rs`, no argument), **SET** (`set.rs`, one value through `converters::apply_converter`), **NAB** (`nab.rs`, a query), **RIG** (`rig.rs`, several arguments from sibling `Input/*` widgets). The SCPI goes to the handler's `target` (`<device>/Write`) or, without one, to `topic_publish`. Every press or refusal narrates one line to `<topic>/Activity`; GUI payloads and sent SCPI are mirrored to `APK.audio/Komand/monitor/in` and `/monitor/out` (`topics::komand_monitor`). The self-test inputs `…/Protocols/komand/outgoing/selftest{,_run}` are answered on the same session by `src/self_test.rs`, since no plugin runner hosts this agent.
6. **Reply**: `readings::device_base_and_model` attributes a `…/Reply` to a device and model, `readings::decompose` matches it back to the command template and splits it, and each field is published retained at `<device>/Reading/<Command>[/<field>]`. A single-value reply whose table declares `returns.type: BOOL` and that answered `1`/`0`/`ON`/`OFF` is published as the contract's `ControlValue` **Boolean**, not the text `"1"` (`readings::scpi_bool`); anything else stays the instrument's text.
6½. **Refresh** (`src/refresh.rs`): every `refresh_seconds` each query a device has ANSWERED — learned from its attributed `/Reply`, or after a restart from the retained `Reading/<Command>` via the table's SCPI — is sent to its `/Write` again, non-retained. Only a plain single query (one trailing `?`, no `;`, no `<placeholder>`), and never one matched by `refresh_never`. This is what keeps the NMOS bridge's IS-07 tally (nothing older than 300 s is trusted) honest.
7. **TIME OF DAY** (`src/time_of_day.rs`, `src/clock_ledger/`): an armed generator is re-tuned on the agent's own 1 s ticker so its frequency reads as the wall clock; arms are written to the retained ledger and re-adopted on reconnect.

## Configuration — `config.ini` `[komand]`

| Key | Default | Use |
|---|---|---|
| `enabled` | `false` | exit at start unless `true` |
| `topic` | `APK.audio/System/Protocols/komand` | root for `Activity` and `monitor/*` |
| `topic_listen` | `APK.audio/Gui/#` (`gui_wildcard()`) | the GUI filter subscribed to |
| `topic_publish` | `…/komand/pub` | SCPI for a handler with no `target` |
| `topic_ignore` | `…/komand/ignore` | a publish on exactly this topic is dropped |
| `prefer_short_scpi` | `false` | send `scpiFast` where a table has one |
| `utc_offset_minutes` | `0` | TIME OF DAY offset; no tz database is carried |
| `refresh_seconds` | `0` (shipped `240`) | re-ask answered queries this often; `0` = off |
| `refresh_never` | empty (shipped: `MEAS, READ, FETC, INIT, *TST, *CAL, *RST, *TRG, *ESR, *OPC, *WAI, CAL, SYST:ERR, DATA, +:EVEN, +:+:EVEN, +:+:+:EVEN`) | `:`-paths of SCPI keyword prefixes never re-asked (a long form starts with its short form; `+` = any keyword). Empty = the refresh does not run |

## Files

| Path | What |
|---|---|
| `src/main.rs` | CLI, start-up, tree location for the agent |
| `src/mqtt.rs` | connection, subscriptions, caches, the event loop |
| `src/verbs/` | the four verbs, `narrate`, `refuse` |
| `src/the_hour.rs` | the hourly boom, self-test, reset and clear |
| `src/sweep.rs`, `src/sweep_record.rs` | spectrum sweep recorder and its NDJSON files |
| `src/refresh.rs`, `src/asker.rs` | repeat of answered queries; the asker id on each write |
| `src/converters.rs` | string-decimal unit scaling and value converters |
| `src/readings.rs` | reply attribution and splitting |
| `src/repository.rs` | loading the `.komand` tables, donor borrowing |
| `src/time_of_day.rs`, `src/clock_ledger/` | the TIME OF DAY generator and its retained ledger |
| `src/tools/` | `validate.rs` (check-tables), `links.rs`, `trees.rs`, `list.rs`, `crossref.rs`; `command_count.floor.json` is the per-model ratchet |
| `captures/` | wire captures and the scripts that provoked them |
| `tools/borrow_census.py`, `tools/sony_apr_p2.py` | standalone Python helpers; nothing starts them |

## Seams (2026-10-30)

- **Bus**: `src/mqtt.rs` owns the client; everything else publishes through `mqtt::Publisher` (`send(topic, Qos, retain, payload)`).
- **Readings**: `readings::envelope` → `apkaudio_contracts::control_value::ControlValue` on `<device>/Reading/<Command>[/<field>]`, retained.
- **Derived files in INSTRUMENTS** (`_komand/CommandList.csv/.xlsx`, `knownDevices.json` links, every `commands_tree.md`): written by this crate's `build-*` tools, committed in INSTRUMENTS, held current by `--check` in `./check.sh`. Deliberate: the generator lives with the parser of the tables it reports on.
