#!/usr/bin/env bash
# Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
# MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
# Round 3: a real readback chain, and an instrument REPLY published as the agent
# (the ACL forbids apkaudio-operator from writing a /Reply, which silently drops it).
set -u
source "/home/anthony/Documents/GitProjects/APK.audio/.rig/broker.env"
H=127.0.0.1; P=1883; U="$APK_MQTT_USERNAME"; PW="$APK_MQTT_PASSWORD"
ROOT="APK.audio/Gui/Komands"
TGT="APK.audio/System/Protocols/visa/Device/DMM/34401A/Dev0/Write"

BASE="$ROOT/DMM/Set_Resolution_Nplcycles_targeted"
echo ">>> targeted SET whose readback names a REAL nab"
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -t "$BASE/config" -m \
 "{\"komand_handler\":{\"enable\":true,\"komand_type\":\"set\",\"command\":\"Set_Resolution_Nplcycles\",\"model\":\"34401A\",\"input_name\":\"value\",\"sub_path\":\"\",\"converter\":\"\",\"readback\":\"Get_Resolution_Nplcycles\",\"target\":\"$TGT\",\"params\":{}}}"
sleep 0.4
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 -t "$BASE" -m "{\"value\":1.0,\"full_id\":\"$BASE\"}"
sleep 1.5

echo ">>> the instrument answers"
mosquitto_pub -h $H -p $P -u "$U" -P "$PW" -q 0 \
  -t "APK.audio/System/Protocols/visa/Device/DMM/34401A/Dev0/Reply" \
  -m '{"command":"RESistance:NPLCycles?","raw":"+1.00000000E+00","correlation_id":"APK.audio/Gui/Komands/DMM/Set_Resolution_Nplcycles_targeted"}'
sleep 1.5
echo DONE
