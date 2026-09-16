# `OS.komandLabel()` against the wire — PLAN-22.01 step 2

`APK:OS/Komands/ingest/ingest-komand.js` was written from `src/models.rs` read as
documentation. This is what happens when the shipping function is executed —
not reasoned about — over the capture beside this file.

    $ node reconcile-komand-label.mjs komand-capture-live-noretained.txt
    # OS.komandLabel() over 31 captured monitor messages
    # inbound rendered as a command name : 7
    # inbound fell back to RAW TEXT      : 14

**Two thirds of the inbound rows the daemon produced render as raw JSON**, and
the third that renders as a name is the wrong third.

---

## M1 — The message that fires a komand has no command in it (severity: high)

`komandLabel` reads `parsed.komand_handler.command`, falling back to
`parsed.command`. The **execute** message carries neither:

    payload : {"value":true,"full_id":"APK.audio/Gui/Komands/DMM/Clear_Status"}
    name    : "{\"value\":true,\"full_id\":\"APK.audio/Gui/Komands/DMM/Clear_Status\"}"
    note    : ""

Every press in the capture — SET, DO, NAB, RIG, six of them — took the raw-text
fallback. The only rows that get a name are the `/config` messages, which are the
GUI *declaring* what a topic means. A page of retained-state configs replaying at
boot therefore fills the K menu with well-formed rows, and a bench actually being
driven fills it with JSON.

## M2 — `value` is never in the same message as the handler (severity: high)

    const value = parsed.value !== undefined ? parsed.value
        : (parsed.val !== undefined ? parsed.val : handler.input_name);

On a `/config` message `parsed.value` and `parsed.val` are both `undefined`, so the
note falls through to `handler.input_name` — an **argument name**, printed in the
value position:

    payload : {"komand_handler":{…,"command":"Set_Integration_NPLC","input_name":"nplc",…}}
    note    : "set · nplc"

A reader sees `Set_Integration_NPLC — set · nplc` and reads "nplc" as the value that
went out. It is the name of the box the value goes in. The real value (`10`) is in a
different message, which rendered as raw text (M1).

## M3 — The `parsed.val` branch is dead (severity: low)

Nothing in this repository publishes `val`. `send-komand.js` publishes
`{value, full_id}`; `mqtt.rs` reads `parsed_json.get("value")`; the verbs read
`msg.extra.get("value")`. Zero occurrences in the capture.

## M4 — `parsed.command` only exists on a topic the K menu ignores (severity: low)

The one payload shape in the whole system with a top-level `command` is the
correlation envelope:

    APK.audio/System/Protocols/komand/pub
    {"correlation_id":"APK.audio/Gui/Komands/DMM/Clear_Status","command":"*CLS"}

`/pub` ends with neither `/monitor/in` nor `/monitor/out`, so `komandDirection()`
returns null and `komandLabel` never sees it. The fallback is written for a message
that cannot reach it.

## M5 — What the parser was actually written against is the simulator (severity: informational, and the root cause)

`APK:OS/DataBus/simulator/start-bus-simulation.js` publishes, to
`APK.audio/Komand/monitor/in`:

    {"komand_handler":{"command":"Set_Frequency_Center","komand_type":"SET"},
     "value":"1000","at":1234567890}

One message, handler **and** `value` together, `komand_type` upper-case. That is
precisely the shape `komandLabel` decodes perfectly — and no daemon has ever
produced it. The K menu has been demonstrated against a generator built to satisfy
the parser. This is the plan's thesis, with the capture that proves it.

Case also differs: simulator `SET`/`NAB`/`DO`/`RIG`, daemon `set`/`nab`/`do`/`rig`.
Cosmetic in `komandLabel` (it only prints it), but every K-menu screenshot taken so
far shows a case the bus does not use.

## M6 — Non-komand traffic is mirrored onto `/monitor/in` (severity: medium)

`mqtt.rs` mirrors **every** message on `APK.audio/Gui/#` before parsing. So the
"komands in" list also receives argument widgets, bare scalars and empty payloads:

    {"value":"MIN","full_id":".../Config_DC_Volts/Input/resolution"}   → raw text
    10                                                                  → raw text ("10")
    (empty payload)                                                     → raw text ("")

An empty payload — how a retained flag is cleared — produces a blank row.
`komandSeen.in` counts all of these as komands.

---

## What is NOT wrong

* **Outbound is a bare SCPI string.** Confirmed at the socket for all four verbs
  and for a readback. `komandLabel`'s `direction === 'out'` early return is correct
  and needs no change.
* **Dual-suffix matching is correct as code.** It is simply never exercised: the
  daemon only ever publishes its configured prefix, and `APK.audio/Komand/…` had
  zero traffic, retained or live. PLAN-22.01 §3's expectation that "retained
  messages under the old spelling still exist" is **false on this bench today** —
  and cannot be true of monitor topics at all, which are published non-retained.
* **`komandIngest` is fed the unclipped payload.** `deliver-bus-message.js:33`
  calls it before the 200-character clip at line 67. The header comment holds.

## The shape a corrected parser needs

The label for a press cannot come from the press. It has to be joined to the
`/config` message that preceded it, keyed by `full_id` — which is the topic, and is
the same key `mqtt.rs`'s own `topic_configs` cache uses. That is a change to
`komandIngest` (carry a topic→handler map), not to `komandLabel` alone, and it is
deliberately **not made here**: this file is the measurement.
