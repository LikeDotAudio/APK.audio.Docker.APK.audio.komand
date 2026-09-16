#!/usr/bin/env bash
# Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
# MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
# PLAN-22.01 provocation: reproduce EXACTLY what OS.sendKomand() puts on the wire.
#   1) <base>/config  {"komand_handler": {...}}   non-retained, qos 0
#   2) <base>         {"value": X, "full_id": base}  non-retained, qos 0
set -u
source "/home/anthony/Documents/GitProjects/APK.audio/.rig/broker.env"
H=127.0.0.1; P=1883
U="apkaudio-ui"; PW="$APKAUDIO_UI_PASSWORD"
ROOT="APK.audio/Gui/Komands"

send () {   # family command verb model input_name value params_json
  local fam="$1" cmd="$2" verb="$3" model="$4" input="$5" val="$6" params="$7"
  local base="$ROOT/$fam/$cmd"
  local handler
  handler=$(printf '{"komand_handler":{"enable":true,"komand_type":"%s","command":"%s","model":"%s","input_name":"%s","sub_path":"","converter":"","readback":"","target":"","params":%s}}' \
    "$verb" "$cmd" "$model" "$input" "$params")
  echo ">>> CONFIG $base/config"
  mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -t "$base/config" -m "$handler"
  sleep 0.4
  local payload
  payload=$(printf '{"value":%s,"full_id":"%s"}' "$val" "$base")
  echo ">>> VALUE  $base  $payload"
  mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -t "$base" -m "$payload"
  sleep 1.2
}

echo "########## SET ##########"
send DMM Set_Integration_NPLC set 34401A nplc '10' '{}'

echo "########## DO ##########"
send DMM Clear_Status do 34401A '' 'true' '{}'

echo "########## NAB ##########"
send DMM Fetch_Existing nab 34401A '' 'true' '{}'

echo "########## RIG (two placeholders: one via params, one via value) ##########"
send DMM Config_DC_Volts rig 34401A range '"10"' '{"resolution":"MAX"}'

echo "########## DOUBLE PRESS: same widget twice, back to back (PLAN-22.02) ##########"
BASE="$ROOT/DMM/Clear_Status"
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -t "$BASE" -m "{\"value\":true,\"full_id\":\"$BASE\"}"
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -t "$BASE" -m "{\"value\":true,\"full_id\":\"$BASE\"}"
sleep 1.5

echo "########## DO release edge (falsy) ##########"
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -t "$BASE" -m "{\"value\":false,\"full_id\":\"$BASE\"}"
sleep 1

echo "########## RETAINED value on a configured topic (must NOT fire) ##########"
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -r -t "$BASE" -m "{\"value\":true,\"full_id\":\"$BASE\"}"
sleep 1
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -r -t "$BASE" -n   # clear the retained flag again

echo "########## a bare argument widget (no handler) — Input/* sibling ##########"
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -t "$ROOT/DMM/Config_DC_Volts/Input/resolution" -m '{"value":"MIN","full_id":"'"$ROOT"'/DMM/Config_DC_Volts/Input/resolution"}'
sleep 1

echo "########## an unknown command (not in table) ##########"
send DMM Not_A_Real_Command do 34401A '' 'true' '{}'

echo DONE
