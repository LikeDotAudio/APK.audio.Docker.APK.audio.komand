#!/usr/bin/env bash
# Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
# MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
# Round 2: a GENERATED instrument panel handler — one that carries `target`,
# `params` and `readback` the way orchestrator/instruments.rs stamps them.
set -u
source "/home/anthony/Documents/GitProjects/APK.audio/.rig/broker.env"
H=127.0.0.1; P=1883; U="apkaudio-operator"; PW="$APKAUDIO_OPERATOR_PASSWORD"
ROOT="APK.audio/Gui/Komands"
TGT="APK.audio/System/Protocols/visa/Device/DMM/34401A/Dev0/Write"

BASE="$ROOT/DMM/Set_Integration_NPLC_targeted"
CMD="Set_Integration_NPLC"
echo ">>> targeted SET with a readback"
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -t "$BASE/config" -m \
 "{\"komand_handler\":{\"enable\":true,\"komand_type\":\"set\",\"command\":\"$CMD\",\"model\":\"34401A\",\"input_name\":\"nplc\",\"sub_path\":\"\",\"converter\":\"\",\"readback\":\"Get_Nplc\",\"target\":\"$TGT\",\"params\":{}}}"
sleep 0.4
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -t "$BASE" -m "{\"value\":1.0,\"full_id\":\"$BASE\"}"
sleep 1.5

echo ">>> an instrument REPLY, the shape readings.rs expects"
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 \
  -t "APK.audio/System/Protocols/visa/Device/DMM/34401A/Dev0/Reply" \
  -m '{"command":":SENSe:VOLTage:DC:NPLC?","raw":"+1.00000000E+00","correlation_id":"APK.audio/Gui/Komands/DMM/Set_Integration_NPLC_targeted"}'
sleep 1.5

echo ">>> a SET carrying a plain (non-JSON) payload, as a hand-authored panel might"
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -t "$ROOT/DMM/Set_Integration_NPLC" -m '10'
sleep 1.2
echo DONE
