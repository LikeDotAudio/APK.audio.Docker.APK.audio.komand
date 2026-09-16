#!/usr/bin/env bash
# Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
# MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
# What is actually standing between this bench and a real komand round trip.
# PLAN-258.01 · PLAN-259.01.
#
# THE GATE ON BOTH PLANS HAS NOW BEEN MEASURED BY HAND THREE TIMES -- 2026-08-29,
# 08-30 and 09-02 -- and each measurement is a paragraph of prose in a session
# note that the next reader has to take on trust. Worse, two of the three
# measured the WRONG THING: 08-30's gate row was cleared because a process with
# the right name was running, and that process had never once opened a socket to
# the broker (no credentials in its environ, `allow_anonymous false`, every
# CONNECT refused, its retained heartbeat still reading "offline" from the night
# before). A RUNNING AGENT IS NOT A CONNECTED ONE, and `pgrep` cannot tell them
# apart.
#
# So the gate is four rungs, in the order a round trip needs them, and each one
# is measured at the thing itself:
#
#   1  the broker accepts THESE credentials      -- proved by a subscribe
#   2  the komand agent is CONNECTED             -- proved by its own retained
#                                                   heartbeat, and its age
#   3  the GPIB gateway answers VXI-11           -- proved by the portmapper
#   4  an instrument answers *IDN?               -- proved by an instrument
#
# It stops at the first rung that fails, because everything under a failed rung
# is a consequence rather than a second problem, and it says what to do about
# the one that stopped it. It publishes nothing and changes nothing.
#
#     ./measure-the-rig.sh              the four rungs
#     ./measure-the-rig.sh --json       the same, for another program
#
# Exit 0 when all four hold -- which is the day PLAN-258.01's third box can be
# attempted. Exit <rung number> for the first one that does not.

set -u

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../../.." && pwd)"
BROKER_ENV="$REPO_ROOT/.rig/broker.env"
HOST="${APK_MQTT_HOST:-127.0.0.1}"
PORT="${APK_MQTT_PORT:-1883}"
GATEWAY="${APK_GPIB_GATEWAY:-44.44.44.222}"
# Addresses seen on this bus in the 2026-08-30 capture, plus the VXI-11 default.
ADDRESSES="${APK_GPIB_ADDRESSES:-gpib7,2 gpib7,6 gpib7,7 gpib7,9 gpib7,11 gpib7,14 gpib7,22 gpib7,30 inst0}"
STALE_AFTER_MS=65000   # contracts/rust/src/heartbeat.rs

JSON=0
[ "${1:-}" = "--json" ] && JSON=1

RUNG=0
declare -a NAMES STATES DETAILS FIXES

step() { RUNG=$((RUNG + 1)); NAMES+=("$1"); STATES+=("$2"); DETAILS+=("$3"); FIXES+=("${4:-}"); }

report_and_exit() {
    local failed=$1
    if [ "$JSON" = 1 ]; then
        printf '{"ok":%s,"rungs":[' "$([ "$failed" = 0 ] && echo true || echo false)"
        for i in "${!NAMES[@]}"; do
            [ "$i" -gt 0 ] && printf ','
            printf '{"rung":%d,"name":%s,"state":%s,"detail":%s,"fix":%s}' \
                "$((i + 1))" \
                "$(printf '%s' "${NAMES[$i]}" | python3 -c 'import json,sys;print(json.dumps(sys.stdin.read()))')" \
                "$(printf '%s' "${STATES[$i]}" | python3 -c 'import json,sys;print(json.dumps(sys.stdin.read()))')" \
                "$(printf '%s' "${DETAILS[$i]}" | python3 -c 'import json,sys;print(json.dumps(sys.stdin.read()))')" \
                "$(printf '%s' "${FIXES[$i]}" | python3 -c 'import json,sys;print(json.dumps(sys.stdin.read()))')"
        done
        printf ']}\n'
    else
        for i in "${!NAMES[@]}"; do
            case "${STATES[$i]}" in
                ok)  glyph="✅" ;;
                bad) glyph="❌" ;;
                *)   glyph="⏭️ " ;;
            esac
            echo "  $glyph  $((i + 1)). ${NAMES[$i]} — ${DETAILS[$i]}"
            [ "${STATES[$i]}" = bad ] && [ -n "${FIXES[$i]}" ] && echo "         ↳ ${FIXES[$i]}"
        done
        echo
        if [ "$failed" = 0 ]; then
            echo "The rig is up. PLAN-258.01's third box can be attempted: send one komand and watch for the answer."
        else
            echo "Stopped at rung $failed. Nothing below it was measured."
        fi
    fi
    exit "$failed"
}

echo "The komand rig, rung by rung:"
echo

# ── 1 · the broker ─────────────────────────────────────────────────────────
if [ ! -r "$BROKER_ENV" ]; then
    step "The broker accepts these credentials" bad \
         "$BROKER_ENV is not readable" \
         "The bench broker runs allow_anonymous false. .rig/broker.env holds APK_MQTT_USERNAME and APK_MQTT_PASSWORD and is not in git; ask whoever stood the broker up for it."
    report_and_exit 1
fi
# shellcheck disable=SC1090
set -a; . "$BROKER_ENV"; set +a

BEATS="$(timeout 8 mosquitto_sub -h "$HOST" -p "$PORT" \
            -u "${APK_MQTT_USERNAME:-}" -P "${APK_MQTT_PASSWORD:-}" \
            -t 'APK.audio/System/Agents/+' -v -W 4 2>&1)"
if echo "$BEATS" | grep -qi "Connection Refused\|not authorised\|Error:"; then
    step "The broker accepts these credentials" bad \
         "$(echo "$BEATS" | head -1)" \
         "A CONNECT the broker refuses is indistinguishable from an agent that never started. Check .rig/broker.passwd and .rig/broker.acl."
    report_and_exit 1
fi
step "The broker accepts these credentials" ok \
     "$HOST:$PORT answered a subscribe; $(echo "$BEATS" | grep -c . ) retained agent heartbeat(s)"

# ── 2 · the daemon ─────────────────────────────────────────────────────────
KOMAND_BEAT="$(echo "$BEATS" | grep '^APK.audio/System/Agents/komand ' | head -1 | cut -d' ' -f2-)"
if [ -z "$KOMAND_BEAT" ]; then
    step "The komand agent is connected" bad \
         "no retained heartbeat on APK.audio/System/Agents/komand — this agent has never connected to this broker" \
         "cargo run in APK:BareMetal/backend/apkaudio-komand, with APK_MQTT_USERNAME and APK_MQTT_PASSWORD in its environment. A process without those is refused on every CONNECT and says nothing about it."
    report_and_exit 2
fi
KOMAND_STATE="$(echo "$KOMAND_BEAT" | python3 -c '
import json, sys, datetime
beat = json.load(sys.stdin)
status = beat.get("status", "?")
last = beat.get("lastBeat", "")
age = ""
try:
    stamp = datetime.datetime.fromisoformat(last.replace("Z", "+00:00"))
    age = str(int((datetime.datetime.now(datetime.timezone.utc) - stamp).total_seconds() * 1000))
except Exception:
    pass
print(f"{status}\t{last}\t{age}")')"
STATUS="$(echo "$KOMAND_STATE" | cut -f1)"
LAST="$(echo "$KOMAND_STATE" | cut -f2)"
AGE_MS="$(echo "$KOMAND_STATE" | cut -f3)"

if [ "$STATUS" != "online" ]; then
    step "The komand agent is connected" bad \
         "its own retained heartbeat says \"$STATUS\", last beat $LAST" \
         "Start the daemon WITH broker credentials. This is the rung that was misread on 2026-08-30: a process was running and this heartbeat still said offline."
    report_and_exit 2
fi
if [ -n "$AGE_MS" ] && [ "$AGE_MS" -gt "$STALE_AFTER_MS" ]; then
    step "The komand agent is connected" bad \
         "heartbeat says online but is ${AGE_MS}ms old (stale after ${STALE_AFTER_MS}ms) — last beat $LAST" \
         "A retained \"online\" outlives the process that published it unless the Last Will fires. The daemon was killed in a way that did not close its session; restart it."
    report_and_exit 2
fi
step "The komand agent is connected" ok "online, last beat ${AGE_MS}ms ago"

# ── 3 · the gateway ────────────────────────────────────────────────────────
if timeout 4 bash -c "cat < /dev/null > /dev/tcp/$GATEWAY/111" 2>/dev/null; then
    step "The GPIB gateway answers VXI-11" ok "$GATEWAY:111 (portmapper) is open"
else
    step "The GPIB gateway answers VXI-11" bad \
         "nothing answered $GATEWAY:111" \
         "The gateway is off, unplugged, or on another address. Ping it first: a gateway that pings but shuts 111 is a different fault from one that does not ping."
    report_and_exit 3
fi

# ── 4 · an instrument ──────────────────────────────────────────────────────
IDN="$(APK_GPIB_GATEWAY="$GATEWAY" APK_GPIB_ADDRESSES="$ADDRESSES" timeout 120 python3 -c '
import os, sys
try:
    import vxi11
except ImportError:
    print("NOVXI11"); sys.exit(0)
gateway = os.environ["APK_GPIB_GATEWAY"]
answers, refusals = [], []
for name in os.environ["APK_GPIB_ADDRESSES"].split():
    try:
        instrument = vxi11.Instrument(gateway, name)
        instrument.timeout = 5
        identity = instrument.ask("*IDN?").strip()
        instrument.close()
        if identity:
            answers.append(f"{name}: {identity}")
    except Exception as error:
        refusals.append(f"{name}: {type(error).__name__}")
print("OK\t" + " | ".join(answers) if answers else "NONE\t" + ", ".join(refusals))
')"

case "$IDN" in
    NOVXI11)
        step "An instrument answers *IDN?" bad \
             "the python vxi11 module is not installed here" \
             "pip install --user python-vxi11. Without it this rung cannot be measured, which is not the same as it failing."
        report_and_exit 4 ;;
    OK*)
        step "An instrument answers *IDN?" ok "$(echo "$IDN" | cut -f2-)" ;;
    *)
        step "An instrument answers *IDN?" bad \
             "the gateway opened links and no instrument replied — $(echo "$IDN" | cut -f2-)" \
             "The instruments are powered off, or their GPIB addresses differ from the ones this script tries. Set APK_GPIB_ADDRESSES to the real ones. THIS IS THE RUNG PLAN-258.01 AND PLAN-259.01 ARE BOTH BLOCKED ON."
        report_and_exit 4 ;;
esac

report_and_exit 0
