"""Portable virtual battery and voice modem for the Python UEFI bundle.

Use the Rust orbita-vm launcher for interactive host controls. This backend
uses only its private QEMU character device. No telephony or network APIs.
"""

import os
import re
import sys
import threading


SLOTS = ("off", "none", "pin", "search", "denied", "2g", "3g", "4g", "5g", "roaming")
ACCESS = {"2g": 0, "3g": 2, "4g": 7, "5g": 11, "roaming": 7}
NAME = "org.orbita.modem.sim.v1"


def number(text):
    return bool(re.fullmatch(r"\+?[0-9]{1,20}", text))


def charge(value):
    if value == "none":
        return None
    if not re.fullmatch(r"[0-9]{1,3}\+?", value) or int(value.rstrip("+")) > 100:
        raise ValueError("battery expects none or 0..100 with optional + for charging")
    return int(value.rstrip("+")), value.endswith("+")


AUDIO_DRIVERS = ("alsa", "pa", "pipewire", "sdl", "oss", "coreaudio", "dsound")


def audio_option(parser):
    parser.add_argument("--audio", action="append", nargs="?", const="auto",
                        choices=("auto", *AUDIO_DRIVERS),
                        help="attach output-only audio, optionally selecting a QEMU driver")


def audio_args(option, smoke, *, arm=False):
    """Only output. The ARM64 model additionally omits the capture stream."""
    if not option:
        return []
    if len(option) != 1 or option[0] not in ("auto", *AUDIO_DRIVERS):
        raise ValueError("select one supported output driver")
    driver = option[0]
    if driver == "auto":
        driver = {"win32": "dsound", "linux": "alsa", "darwin": "coreaudio"}.get(sys.platform, "oss")
    if smoke:
        driver = "none"
    config = f"{driver},id=pcm,in.voices=0,out.voices=1,out.frequency=48000,out.channels=2,out.format=s16"
    card = "virtio-sound-device,streams=1,audiodev=pcm" if arm else "AC97,audiodev=pcm"
    return ["-audiodev", config, "-device", card]


def arguments(backend):
    return ["-device", "virtio-serial-pci,id=handset,max_ports=4",
            "-chardev", backend, "-device", f"virtserialport,bus=handset.0,nr=1,name={NAME},chardev=at"]


class Modem:
    """One local phone line with no audio, operator connection or external side effects."""

    def __init__(self, battery="87", sim="4g", signal=18, ring=None):
        if sim not in SLOTS or signal not in (*range(32), 99):
            raise ValueError("invalid sim or signal")
        if ring is not None and (not number(ring) or sim not in ACCESS):
            raise ValueError("ring requires an online virtual SIM and a decimal number")
        self.battery = charge(battery)
        self.sim = sim
        self.signal = signal
        self.ring = ring
        self.airplane = False
        self.phase = None
        self.incoming = False
        self.peer = None
        self.output = None
        self.lock = threading.Lock()
        self.requested = set()

    @property
    def enabled(self):
        return self.battery is not None or self.sim != "off"

    def power(self):
        if self.battery is None:
            return "+CBC: 2,0,0"
        level, charging = self.battery
        return f"+CBC: {int(charging)},{level},{3300 + level * 9}"

    def radio(self):
        attached = not self.airplane and self.sim in ACCESS
        stat = 5 if self.sim == "roaming" else 1
        if not attached:
            stat = 0 if self.airplane else {"search": 2, "denied": 3}.get(self.sim, 0)
        pin = {"none": "NOT INSERTED", "pin": "SIM PIN"}.get(self.sim, "READY")
        operator = f'0,0,"Orbita VM",{ACCESS[self.sim]}' if attached else "0"
        return {
            "AT+CPIN?": f"+CPIN: {pin}", "AT+CFUN?": f"+CFUN: {4 if self.airplane else 1}",
            "AT+CREG?": f"+CREG: 0,{stat}", "AT+CEREG?": f"+CEREG: 0,{stat}",
            "AT+COPS?": f"+COPS: {operator}", "AT+CSQ": f"+CSQ: {self.signal if attached else 99},99",
        }

    def dial_in(self, caller):
        if self.phase is not None or self.airplane or self.sim not in ACCESS or not number(caller):
            return []
        self.incoming, self.phase, self.peer = True, 4, caller
        return ["RING", f'+CLIP: "{caller}",145']

    def response(self, cmd):
        if cmd == "AT+CBC":
            return [self.power(), "OK"]
        if cmd in ("AT", "ATE0"):
            return ["OK"]
        if self.sim == "off":
            return ["ERROR"]
        readings = self.radio()
        if cmd in readings:
            return [readings[cmd], "OK"]
        if cmd == "AT+CLIP=1":
            caller, self.ring = self.ring, None
            return ["OK"] + (self.dial_in(caller) if caller else [])
        if cmd == "AT+CLCC":
            if self.phase is None:
                return ["OK"]
            status = f'+CLCC: 1,{int(self.incoming)},{self.phase},0,0,"{self.peer}",145'
            self.phase = {2: 3, 3: 0}.get(self.phase, self.phase)
            return [status, "OK"]
        if cmd in ("AT+CFUN=4", "AT+CFUN=1") and self.phase is None:
            self.airplane = cmd.endswith("4")
        elif self.phase == 0 and cmd.startswith("AT+VTS=") and len(cmd) == 8 and cmd[7] in "0123456789*#":
            return ["OK"]
        elif cmd == "ATA" and self.phase == 4:
            self.phase = 0
        elif cmd in ("ATH", "AT+CHUP") and self.phase is not None:
            self.phase = self.peer = None
        elif (cmd.startswith("ATD") and cmd.endswith(";") and number(cmd[3:-1])
              and self.phase is None and not self.airplane and self.sim in ACCESS):
            self.phase, self.incoming, self.peer = 2, False, cmd[3:-1]
        else:
            return ["ERROR"]
        return ["OK"]

    def send(self, messages):
        if messages:
            self.output.write(("\r\n".join(messages) + "\r\n").encode("ascii"))
            self.output.flush()

    def serve(self, source, output):
        self.output = output
        command = bytearray()
        while True:
            data = source.read(1)
            if not data:
                return
            if data in b"\r\n":
                if command:
                    key = command.decode("ascii", "replace")
                    with self.lock:
                        # Record only command families, never numbers.
                        if len(self.requested) < 32:
                            self.requested.add("ATD" if key.startswith("ATD") else "AT+VTS" if key.startswith("AT+VTS=") else key[:24])
                        self.send(self.response(key))
                    command.clear()
            elif len(command) <= 96:
                command.extend(data)

    def control(self, command):
        """Apply an explicit, local modem or battery change."""
        words = command.split()
        with self.lock:
            if not self.output:
                return False
            if len(words) == 2 and words[0] == "battery":
                try:
                    self.battery = charge(words[1])
                except ValueError:
                    return False
                self.send([self.power()])
            elif len(words) == 2 and words[0] == "signal" and self.sim != "off":
                if not words[1].isascii() or not words[1].isdigit() or int(words[1]) not in (*range(32), 99):
                    return False
                self.signal = int(words[1])
                self.send([self.radio()["AT+CSQ"]])
            elif len(words) == 2 and words[0] == "ring":
                lines = self.dial_in(words[1])
                if not lines:
                    return False
                self.send(lines)
            elif words in (["hangup"], ["busy"]) and self.phase is not None:
                self.phase = self.peer = None
                self.send(["BUSY" if words == ["busy"] else "NO CARRIER"])
            elif (len(words) == 2 and words[0] == "sim" and words[1] in SLOTS
                  and words[1] != "off" and self.sim != "off" and self.phase is None):
                self.sim = words[1]
                self.send(list(self.radio().values()))
            else:
                return False
        return True

    def start(self, process):
        def run():
            try:
                self.serve(process.stdout, process.stdin)
            except (BrokenPipeError, OSError):
                pass

        threading.Thread(target=run, daemon=True, name="Orbita virtual modem").start()


def console(guest, devices, sensors):
    """Read bounded, explicit commands from the host's console only."""
    print("Devices enabled. Try battery 30+, sim 3g, signal 12, ring 55501, hangup.", flush=True)
    if sensors:
        print("Try sensor tilt 90 0, sensor light 5, sensor proximity 12, sensor button up, sensor reset.",
              flush=True)
    fd = sys.stdin.fileno()

    def run():
        data = bytearray()
        try:
            while guest.poll() is None:
                # Do not hold the Python IO lock across shutdown.
                part = os.read(fd, 256)
                if not part:
                    return
                for byte in part:
                    if byte != 10:
                        if len(data) < 150:
                            data.append(byte)
                        continue
                    line = data.decode("ascii", "replace").strip()
                    data.clear()
                    if not line:
                        continue
                    if line.startswith("sensor "):
                        ok = sensors and sensors.update(line[7:])
                    else:
                        ok = len(line) <= 128 and devices.control(line)
                    print("Updated" if ok else "Setting unavailable or invalid", flush=True)
        except (BrokenPipeError, OSError):
            return

    threading.Thread(target=run, daemon=True, name="Orbita device controls").start()
