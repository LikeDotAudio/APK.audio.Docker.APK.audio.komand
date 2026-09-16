# What KOMAND actually puts on the monitor topics

Captured 2026-08-30 against `target/debug/apkaudio-komand` and a live mosquitto
on `127.0.0.1:1883`. This is the deliverable of `PLAN-22.01` step 4: the next
parser in this repository is to be written from **this file**, not from
`src/models.rs` read as documentation.

Raw evidence beside this file:

| File | What it is |
|---|---|
| `komand-capture-all.txt` | `mosquitto_sub -t '#' -v` **including** retained — 170 retained lines, then live |
| `komand-capture-live-noretained.txt` | the same with `-R`: live traffic only, 76 lines |
| `daemon-stderr.txt` | the daemon's own narration for the same window |
| `komandLabel-reconciliation.txt` | the shipping `OS.komandLabel()` run over the capture |
| `reconcile-komand-label.mjs` | the harness that produced it |
| `provoke-*.sh` | exactly what was published to provoke the traffic |

Reproduce with `node reconcile-komand-label.mjs komand-capture-live-noretained.txt`.

---

## 1. The topics that exist

The daemon publishes **only** under its configured `topic`
(`config.ini` → `APK.audio/System/Protocols/komand`):

    APK.audio/System/Protocols/komand/monitor/in     non-retained, QoS 0
    APK.audio/System/Protocols/komand/monitor/out    non-retained, QoS 0
    APK.audio/System/Protocols/komand/Activity       non-retained, QoS 0
    APK.audio/System/Protocols/komand/pub            non-retained, QoS 0  (only when the handler names no target)

`APK.audio/Komand/monitor/{in,out}` — the contracts grammar's spelling
(`contracts/src/topics/tree.ts`, `contracts/rust/src/topics.rs`) — carried **zero**
messages, retained or live. The one thing in this repository that publishes it is
`APK:OS/DataBus/simulator/start-bus-simulation.js`, i.e. the shell simulating
itself. No agent writes it.

`config.ini`'s `topic_listen` (`APK.audio/Gui/Protocols/Komand/#`) is **not what
the daemon subscribes to**. `mqtt.rs` hardcodes `APK.audio/Gui/#`, and
`config::Config::topic_listen` is `#[allow(dead_code)]`.

## 2. `/monitor/in` — every Gui message, not every komand

`mqtt.rs` mirrors *every* incoming publish to `/monitor/in` **before** it parses
anything, so the topic carries three unrelated kinds of message and one of them
is not a komand at all.

**(a) the `/config` half — teaching a topic what it means**

    {"komand_handler":{"enable":true,"komand_type":"set","command":"Set_Integration_NPLC",
     "model":"34401A","input_name":"nplc","sub_path":"","converter":"","readback":"",
     "target":"","params":{}}}

`komand_type` is **lowercase** on the wire (`set` `do` `nab` `rig`). There is no
`value` in this message. `target` is `""` on a console send and a VISA Write topic
on a generated instrument panel:

    "target":"APK.audio/System/Protocols/visa/Device/DMM/34401A/Dev0/Write"

**(b) the value half — the actual press**

    {"value":10,"full_id":"APK.audio/Gui/Komands/DMM/Set_Integration_NPLC"}
    {"value":true,"full_id":"APK.audio/Gui/Komands/DMM/Clear_Status"}
    {"value":"10","full_id":"APK.audio/Gui/Komands/DMM/Config_DC_Volts"}
    {"value":1.0,"full_id":"APK.audio/Gui/Komands/DMM/Set_Resolution_Nplcycles_targeted"}

**There is no `komand_handler` here, and no `command`.** The two halves are two
separate MQTT messages and always have been — `send-komand.js` publishes them as
two, `mqtt.rs` mirrors them as two.

**(c) traffic that is not a komand**

    {"value":"MIN","full_id":"APK.audio/Gui/Komands/DMM/Config_DC_Volts/Input/resolution"}
    10                                  ← a hand-authored panel publishing a bare scalar
    (empty payload)                     ← a retained-flag clear

## 3. `/monitor/out` — a bare SCPI string, confirmed

    :SENSe:VOLTage:DC:NPLC 10
    *CLS
    :FETCh?
    :CONFigure:VOLTage:DC 10,MAX
    RESistance:NPLCycles 1
    RESistance:NPLCycles?

No envelope, no JSON, no trailing newline. `verbs::dispatch` publishes `scpi.as_bytes()`
verbatim. A readback fires as its **own** `/monitor/out` line under its own name.

## 4. `full_id` and correlation — for PLAN-22.02

`full_id` is present on every value payload and is **the topic**, byte for byte:

    "full_id":"APK.audio/Gui/Komands/DMM/Clear_Status"

`verbs/{do_cmd,nab,rig}.rs` copy it into the `/pub` envelope as `correlation_id`:

    {"correlation_id":"APK.audio/Gui/Komands/DMM/Clear_Status","command":"*CLS"}

**SET has no envelope at all** — `set.rs` passes the raw SCPI as both destinations,
so a targetless SET reaches `/pub` as `:SENSe:VOLTage:DC:NPLC 10`, indistinguishable
from `/monitor/out`.

**Two presses of the same widget are indistinguishable.** Published back to back,
the capture holds two byte-identical `/monitor/in` lines, two identical `*CLS` on
`/monitor/out`, and two identical `/pub` envelopes. `full_id` is topic identity,
not a per-press nonce — PLAN-22.01's claim is confirmed at the socket. Nothing on
any monitor topic carries a sequence number, a timestamp or a message id. The only
clock is the subscriber's own arrival stamp, which is what `komandIngest` already does.

## 5. An answer never appears on `/monitor/in`

`mqtt.rs` handles `…/Reply` and `continue`s **before** the `/monitor/in` mirror, so
an instrument's answer is never mirrored. It lands here instead, RETAINED:

    APK.audio/System/Protocols/visa/Device/DMM/34401A/Dev0/Reading/Get_Resolution_Nplcycles
    {"schemaVersion":1,"value":"+1.00000000E+00","origin":"visa:34401A"}

So `/monitor/in` is "what the GUI asked for", not "what came back". A K menu built
on in/out alone is out-and-out, not call-and-answer.

## 6. Retain

Nothing on a monitor topic is retained (`false` at both publish sites). The
`if p.retain { continue }` guard in `mqtt.rs` fires **only** on connect-time replay:
MQTT clears the retain flag when delivering to an already-subscribed client, so a
retained publish made while the daemon is attached *does* execute. Verified — a
retained `{"value":true,…}` produced a `*CLS` on `/monitor/out`.
