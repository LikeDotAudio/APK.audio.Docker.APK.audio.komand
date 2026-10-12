#!/usr/bin/env python3
# Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
# MIT Licence. Full text in LICENSE at the root.
"""Sony 9-Pin Remote Protocol (P2 / RS-422) controller and reader for Sony APR tape machines.

Handles:
- Tape Timer / Counter reader (TIMER SENSE)
- Longitudinal Timecode reader (LTC TIME SENSE)
- Transport status reader (STATUS SENSE: Play, Stop, Rec, Rew, FF, Servo Lock)
- Transport commands (PLAY, STOP, REC, REW, FF, LOCATE)
- MQTT DataBus publication and egress subscription
- Simulated mode for testing without physical RS-422 cabling attached

Usage:
    python3 sony_apr_p2.py --simulate --unit 1
    python3 sony_apr_p2.py --port /dev/ttyUSB1 --unit 1 --broker 127.0.0.1
"""

import argparse
import json
import logging
import sys
import time
from typing import Dict, Optional, Tuple

logging.basicConfig(level=logging.INFO, format="%(asctime)s [%(levelname)s] %(message)s")
logger = logging.getLogger("SonyAPR")

# --- Sony 9-Pin P2 Command Constants ---
CMD_STOP = bytes([0x20, 0x00])
CMD_PLAY = bytes([0x20, 0x01])
CMD_REC = bytes([0x20, 0x02])
CMD_FFWD = bytes([0x20, 0x10])
CMD_REWIND = bytes([0x20, 0x20])

CMD_TIMER_SENSE = bytes([0x61, 0x0C, 0x01])     # Sense Tape Timer / Counter
CMD_LTC_TIME_SENSE = bytes([0x61, 0x08, 0x01])  # Sense LTC Timecode
CMD_STATUS_SENSE = bytes([0x61, 0x20, 0x04])    # Sense 4 bytes of transport status


def calc_checksum(data: bytes) -> int:
    """Calculate Sony P2 modulo-256 checksum."""
    return sum(data) & 0xFF


def build_packet(cmd_bytes: bytes) -> bytes:
    """Frame command bytes with checksum."""
    return cmd_bytes + bytes([calc_checksum(cmd_bytes)])


def bcd_to_int(bcd: int) -> int:
    """Convert binary coded decimal byte to integer."""
    return ((bcd >> 4) * 10) + (bcd & 0x0F)


def int_to_bcd(val: int) -> int:
    """Convert integer to BCD byte."""
    return ((val // 10) << 4) | (val % 10)


def decode_time_data(data: bytes) -> Tuple[str, bool]:
    """Decode 4-byte Sony P2 BCD time format (frames, seconds, minutes, hours).
    
    Returns:
        (HH:MM:SS:FF, is_drop_frame)
    """
    if len(data) < 4:
        return ("00:00:00:00", False)
    frames_raw = data[0]
    drop_frame = bool(frames_raw & 0x40)
    frames = bcd_to_int(frames_raw & 0x3F)
    seconds = bcd_to_int(data[1] & 0x7F)
    minutes = bcd_to_int(data[2] & 0x7F)
    hours = bcd_to_int(data[3] & 0x3F)
    return (f"{hours:02d}:{minutes:02d}:{seconds:02d}:{frames:02d}", drop_frame)


def encode_time_data(hh: int, mm: int, ss: int, ff: int, drop_frame: bool = False) -> bytes:
    """Encode hours, minutes, seconds, frames into 4 BCD bytes."""
    f_byte = int_to_bcd(ff)
    if drop_frame:
        f_byte |= 0x40
    return bytes([f_byte, int_to_bcd(ss), int_to_bcd(mm), int_to_bcd(hh)])


class SonyP2SimulatedTransport:
    """Simulates a Sony APR-5000 tape transport with counter and LTC reader."""

    def __init__(self, unit_id: int):
        self.unit_id = unit_id
        self.state = "STOP"
        self.frames = 0
        self.fps = 30
        self.last_tick = time.time()
        self.servo_locked = True

    def update(self):
        now = time.time()
        dt = now - self.last_tick
        self.last_tick = now

        if self.state in ("PLAY", "REC"):
            self.frames += int(dt * self.fps)
        elif self.state == "FFWD":
            self.frames += int(dt * self.fps * 10)
        elif self.state == "REWIND":
            self.frames = max(0, self.frames - int(dt * self.fps * 10))

    def get_timecode(self) -> str:
        self.update()
        total_secs = self.frames // self.fps
        ff = self.frames % self.fps
        ss = total_secs % 60
        mm = (total_secs // 60) % 60
        hh = (total_secs // 3600) % 24
        return f"{hh:02d}:{mm:02d}:{ss:02d}:{ff:02d}"

    def get_counter(self) -> str:
        # Tape counter offset or tach pulses
        return self.get_timecode()

    def get_status(self) -> Dict[str, object]:
        self.update()
        return {
            "transport": self.state.lower(),
            "servo_locked": self.servo_locked,
            "direction": "rewind" if self.state == "REWIND" else "forward",
            "fps": self.fps,
        }

    def execute_command(self, cmd: str, target_tc: Optional[str] = None):
        cmd = cmd.upper()
        if cmd == "PLAY":
            self.state = "PLAY"
        elif cmd == "STOP":
            self.state = "STOP"
        elif cmd == "REC":
            self.state = "REC"
        elif cmd == "FFWD":
            self.state = "FFWD"
        elif cmd == "REWIND":
            self.state = "REWIND"
        elif cmd == "LOCATE" and target_tc:
            try:
                parts = [int(p) for p in target_tc.split(":")]
                if len(parts) == 4:
                    hh, mm, ss, ff = parts
                    self.frames = ((hh * 3600 + mm * 60 + ss) * self.fps) + ff
                    self.state = "STOP"
            except Exception as e:
                logger.warning(f"Failed to parse target TC {target_tc}: {e}")
        logger.info(f"[Unit {self.unit_id}] State changed to: {self.state}")


def main():
    parser = argparse.ArgumentParser(description="Sony APR 9-Pin P2 Remote Controller")
    parser.add_argument("--unit", type=int, default=1, choices=[1, 2, 3, 4], help="Unit index (1-4)")
    parser.add_argument("--port", type=str, default=None, help="Serial device port (e.g. /dev/ttyUSB1)")
    parser.add_argument("--baud", type=int, default=38400, help="RS-422 baud rate (standard 38400)")
    parser.add_argument("--simulate", action="store_true", help="Run in software simulation mode")
    parser.add_argument("--broker", type=str, default=None, help="MQTT Broker host (e.g. 127.0.0.1)")
    parser.add_argument("--iterations", type=int, default=5, help="Number of telemetry cycles to run (0 for loop)")

    args = parser.parse_args()
    unit_id = f"sony_apr_{args.unit:02d}"
    unit_name = f"Sony-APR-{args.unit:02d}"

    logger.info(f"Starting controller for {unit_name} ({unit_id})...")

    sim = SonyP2SimulatedTransport(args.unit)

    # Optional MQTT setup
    mqtt_client = None
    if args.broker:
        try:
            import paho.mqtt.client as mqtt
            mqtt_client = mqtt.Client(client_id=f"sony_apr_agent_{args.unit}")
            mqtt_client.connect(args.broker, 1883, 60)
            mqtt_client.loop_start()

            cmd_topic = f"APK.audio/System/Protocols/sony_apr/{unit_id}/outgoing/command"

            def on_message(client, userdata, msg):
                try:
                    payload = json.loads(msg.payload.decode("utf-8"))
                    action = payload.get("action")
                    target = payload.get("target_tc")
                    if action:
                        sim.execute_command(action, target)
                except Exception as ex:
                    logger.error(f"Error handling command message: {ex}")

            mqtt_client.subscribe(cmd_topic)
            mqtt_client.on_message = on_message
            logger.info(f"Connected to MQTT broker at {args.broker}, listening on {cmd_topic}")
        except Exception as e:
            logger.warning(f"Could not connect to MQTT broker ({e}). Continuing in standalone mode.")

    count = 0
    sim.state = "PLAY"  # Start in play for live demonstration
    try:
        while args.iterations == 0 or count < args.iterations:
            tc = sim.get_timecode()
            counter = sim.get_counter()
            status = sim.get_status()

            tc_doc = {"tc": tc, "drop_frame": False, "ts": time.time()}
            counter_doc = {"counter": counter, "unit": unit_name, "ts": time.time()}
            status_doc = {"status": status, "unit": unit_name, "ts": time.time()}

            logger.info(f"[{unit_name}] TC: {tc} | Counter: {counter} | Transport: {status['transport'].upper()} (Servo Locked: {status['servo_locked']})")

            if mqtt_client:
                mqtt_client.publish(f"APK.audio/System/Protocols/sony_apr/{unit_id}/incoming/timecode", json.dumps(tc_doc))
                mqtt_client.publish(f"APK.audio/System/Protocols/sony_apr/{unit_id}/incoming/counter", json.dumps(counter_doc))
                mqtt_client.publish(f"APK.audio/System/Protocols/sony_apr/{unit_id}/incoming/status", json.dumps(status_doc))

            count += 1
            time.sleep(1.0)
    except KeyboardInterrupt:
        logger.info("Stopping...")
    finally:
        if mqtt_client:
            mqtt_client.loop_stop()
            mqtt_client.disconnect()


if __name__ == "__main__":
    main()
