#!/usr/bin/env python3
"""Plays nfsh in a window and checks each step: run by bench/window.sh, inside its sandbox.

It starts a sound server of its own with only a null sink, and a compositor with only a
headless output, then plays three drives as a player would: keys through a virtual keyboard,
a gamepad through the pipe bench/window_pad.c dresses up. A step passes when nfsh says what
it should, the picture moves (or holds still, under a menu) and the sink gets sound. The
songs are nfsh's only stereo sound, so a difference between the sides is the music.
Usage: window.py NFSH STORE WORK
"""

import array
import os
import socket
import struct
import subprocess
import sys
import time
from pathlib import Path

NFSH, STORE, WORK = sys.argv[1], sys.argv[2], Path(sys.argv[3])
RUN = Path(os.environ["XDG_RUNTIME_DIR"])
SHOTS = WORK / "shots"
SOUND = Path("/tmp/sound.raw")
CAREER = Path("/tmp/career.txt")
# Port Murphy's safehouse, and the start of a day race 164 m from it.
SAFEHOUSE = ("302", "-391.95,66.5,5031.02,-138.4,0")
RACE_START = ("274", "-481.25,66.5,5168.16,0,0")
RACE = "d3_circuitrace_06"

PIPEWIRE = """
context.properties = { support.dbus = false  core.daemon = true  core.name = pipewire-0 }
context.spa-libs = {
  audio.convert.* = audioconvert/libspa-audioconvert
  audio.adapt = audioconvert/libspa-audioconvert
  support.* = support/libspa-support
}
context.modules = [
  { name = libpipewire-module-protocol-native }
  { name = libpipewire-module-metadata }
  { name = libpipewire-module-spa-node-factory }
  { name = libpipewire-module-client-node }
  { name = libpipewire-module-access }
  { name = libpipewire-module-adapter }
  { name = libpipewire-module-link-factory }
  { name = libpipewire-module-session-manager }
]
context.objects = [
  { factory = spa-node-factory args = { factory.name = support.node.driver
      node.name = Dummy-Driver  priority.driver = 20000 } }
  { factory = adapter args = { factory.name = support.null-audio-sink  node.name = nfsh-null
      media.class = Audio/Sink  object.linger = true  audio.position = [ FL FR ] } }
]
"""

KEYMAP = b"""xkb_keymap {
xkb_keycodes { include "evdev+aliases(qwerty)" };
xkb_types { include "complete" };
xkb_compat { include "complete" };
xkb_symbols { include "pc+us+inet(evdev)" };
};\0"""

# Linux's codes (input-event-codes.h).
KEYS = {"esc": 1, "backspace": 14, "w": 17, "enter": 28, "up": 103, "down": 108}
BUTTONS = {"a": 0x130, "select": 0x13A, "start": 0x13B}
AXES = {"rt": 5, "dpad_y": 17}


class Failed(Exception):
    pass


def until(what, test, seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        got = test()
        if got:
            return got
        time.sleep(0.1)
    raise Failed(f"no {what} in {seconds} s")


class Keyboard:
    """A zwp_virtual_keyboard_v1, spoken to the compositor directly."""

    def __init__(self, display):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.settimeout(5)
        self.s.connect(str(RUN / display))
        self.send(1, 1, struct.pack("<I", 2))  # wl_display.get_registry -> 2
        self.send(1, 0, struct.pack("<I", 3))  # wl_display.sync -> 3
        found, buffer, done = {}, b"", False
        while not done:
            got = self.s.recv(65536)
            if not got:
                raise Failed("the compositor hung up")
            buffer += got
            while len(buffer) >= 8:
                who, word = struct.unpack_from("<II", buffer)
                size = word >> 16
                if len(buffer) < size:
                    break
                body, buffer = buffer[8:size], buffer[size:]
                if who == 2 and word & 0xFFFF == 0:  # wl_registry.global
                    name, n = struct.unpack_from("<II", body)
                    found[body[8 : 8 + n - 1].decode()] = name
                done |= who == 3
        for interface, new in (("wl_seat", 4), ("zwp_virtual_keyboard_manager_v1", 5)):
            if interface not in found:
                raise Failed(f"the compositor has no {interface}")
            text = interface.encode() + b"\0"
            size = struct.pack("<I", len(text))
            text += b"\0" * (-len(text) % 4)
            self.send(2, 0, struct.pack("<I", found[interface]) + size + text + struct.pack("<II", 1, new))
        self.send(5, 0, struct.pack("<II", 4, 6))  # create_virtual_keyboard(seat) -> 6
        fd = os.memfd_create("keymap")
        os.write(fd, KEYMAP)
        self.send(6, 0, struct.pack("<II", 1, len(KEYMAP)), fd)
        os.close(fd)

    def send(self, who, opcode, body, fd=None):
        message = struct.pack("<II", who, (8 + len(body)) << 16 | opcode) + body
        if fd is None:
            self.s.sendall(message)
        else:
            socket.send_fds(self.s, [message], [fd])

    def key(self, name, down):
        now = int(time.monotonic() * 1000) & 0xFFFFFFFF
        self.send(6, 1, struct.pack("<III", now, KEYS[name], int(down)))

    def tap(self, name):
        self.key(name, True)
        time.sleep(0.1)
        self.key(name, False)
        time.sleep(0.3)


class Pad:
    def __init__(self):
        self.fd = os.open("/dev/input/event99", os.O_RDWR | os.O_NONBLOCK)

    def send(self, kind, code, value):
        now = time.time()
        stamp = (int(now), int(now % 1 * 1e6))
        event = struct.pack("<qqHHi", *stamp, kind, code, value)
        os.write(self.fd, event + struct.pack("<qqHHi", *stamp, 0, 0, 0))

    def axis(self, name, value):
        self.send(3, AXES[name], value)

    def tap(self, name, value=None):
        """A button, or an axis to `value` and back."""
        kind, code = (1, BUTTONS[name]) if value is None else (3, AXES[name])
        self.send(kind, code, 1 if value is None else value)
        time.sleep(0.1)
        self.send(kind, code, 0)
        time.sleep(0.3)


def picture():
    """The output's pixels."""
    grim = subprocess.run(["grim", "-t", "ppm", "-"], check=True, capture_output=True)
    return grim.stdout[-1280 * 720 * 3 :]


def differs(a, b):
    """The mean difference of two pictures, every 97th byte of them, in 8-bit steps."""
    pairs = list(zip(a[::97], b[::97]))
    return sum(abs(x - y) for x, y in pairs) / len(pairs)


def sound(since):
    """The sink's root mean square since byte `since` of the recording, and that of the
    difference between its sides, of 32767."""
    with open(SOUND, "rb") as f:
        f.seek(since - since % 4)
        got = f.read()
    s = array.array("h", got[: len(got) // 4 * 4])
    pairs = list(zip(s[::2], s[1::2]))
    if not pairs:
        return 0.0, 0.0
    both = sum(((l + r) / 2) ** 2 for l, r in pairs) / len(pairs)
    apart = sum((l - r) ** 2 for l, r in pairs) / len(pairs)
    return both**0.5, apart**0.5


class Game:
    """nfsh run with `args`, its words in WORK/<name>.log."""

    def __init__(self, name, *args):
        self.log = WORK / f"{name}.log"
        env = dict(os.environ, LD_PRELOAD=str(WORK / "pad.so"), GILRS_DISABLE_UDEV="1", NFSH_SAVE=str(CAREER))
        print(f"== {name}: nfsh view STORE {' '.join(args)}", flush=True)
        began, blank = time.monotonic(), picture()
        with open(self.log, "wb") as log:
            command = [NFSH, "view", STORE, *args]
            self.p = subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        until("picture", lambda: self.alive() and differs(picture(), blank) > 3, 120)
        print(f"   first picture after {time.monotonic() - began:.1f} s", flush=True)
        self.says("gamepad: Xbox 360 Controller")

    def alive(self):
        if self.p.poll() is not None:
            raise Failed(f"nfsh ended by itself, exit {self.p.returncode}")
        return True

    def said(self, text):
        return text in self.log.read_text(errors="replace")

    def says(self, text, seconds=10):
        until(f"'{text}' said", lambda: self.alive() and self.said(text), seconds)

    def step(self, name, moves, songs=True):
        """The screenshot of a step: over 1.5 seconds its picture `moves` or holds still (None:
        either), and the sink gets sound, with music in it if `songs` play then."""
        self.alive()
        subprocess.run(["grim", str(SHOTS / f"{name}.png")], check=True)
        heard, before = SOUND.stat().st_size, picture()
        time.sleep(1.5)
        change = differs(before, picture())
        level, music = sound(heard)
        print(f"   {name}: picture changed {change:.2f}, sound {level:.0f}, music {music:.0f}", flush=True)
        if moves is not None and (change > 1) != moves:
            raise Failed(f"{name}: the picture {'holds still' if moves else 'moves'}")
        if level < 20 or (songs and music < 5):
            raise Failed(f"{name}: no {'sound' if level < 20 else 'music'} at the sink")

    def quits(self):
        until("end", lambda: self.p.poll() is not None, 20)
        if self.p.returncode != 0 or self.said("panicked"):
            raise Failed(f"quit with exit {self.p.returncode}")
        print("   quit, exit 0", flush=True)


def play(keys, pad):
    """The three drives."""
    zone, camera = SAFEHOUSE
    g = Game("menu", zone, "--drive", "--menu", "--camera", camera, "--weather", "dry")
    time.sleep(2)
    g.step("1-menu", moves=False)
    keys.tap("enter")
    g.says("career: new")
    time.sleep(1)
    keys.tap("enter")
    g.says("safehouse: port murphy")
    time.sleep(1)
    g.step("2-safehouse", moves=False)
    keys.tap("backspace")
    keys.key("w", True)
    time.sleep(2)
    # Heat's songs wait 15 s after a garage; the race's launch hears the drive's.
    g.step("3-free-drive", moves=True, songs=False)
    keys.key("w", False)
    keys.tap("esc")
    g.step("4-pause", moves=False, songs=False)
    keys.tap("down")
    keys.tap("enter")
    g.quits()

    zone, camera = RACE_START
    g = Game("race", zone, "--rings", "0", "--drive", "--camera", camera, "--weather", "dry")
    time.sleep(2)
    g.step("5-race-offered", moves=None)
    pad.tap("a")
    g.says(f"race: {RACE}", 20)
    pad.axis("rt", 255)
    time.sleep(8)
    g.step("6-race", moves=True)
    pad.axis("rt", 0)
    pad.tap("start")
    g.step("7-race-paused", moves=False)
    pad.tap("start")
    pad.tap("select")
    g.says("race: over, driving on")
    pad.tap("start")
    pad.tap("dpad_y", 1)
    pad.tap("a")
    g.quits()

    g = Game("pursuit", zone, "--rings", "0", "--drive", "--cop", "--camera", camera, "--weather", "dry")
    g.says("pursuit: started")
    keys.key("w", True)
    time.sleep(3)
    g.step("8-pursuit", moves=True)
    keys.key("w", False)
    pad.tap("start")
    keys.tap("up")
    keys.tap("enter")
    g.quits()


def main():
    for old in [*SHOTS.glob("*.png"), *WORK.glob("*.log")]:
        old.unlink()
    config = Path("/tmp/pipewire.conf")
    config.write_text(PIPEWIRE)
    log = open(WORK / "servers.log", "wb")

    def serve(*command, **options):
        subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=log, stderr=log, **options)

    def sinks():
        return subprocess.run(["pw-cli", "ls", "Node"], capture_output=True).stdout

    serve("pipewire", "-c", str(config))
    until("sound server", (RUN / "pipewire-0").exists, 10)
    serve("wireplumber")
    until("null sink", lambda: b"nfsh-null" in sinks(), 10)
    cage = WORK / "cage/usr"
    env = dict(os.environ, LD_LIBRARY_PATH=str(cage / "lib"), WLR_BACKENDS="headless")
    env |= {"WLR_LIBINPUT_NO_DEVICES": "1", "WLR_RENDER_DRM_DEVICE": "/dev/dri/renderD128"}
    serve(str(cage / "bin/cage"), "--", "sleep", "infinity", env=env)
    until("compositor", (RUN / "wayland-0").exists, 10)
    os.environ["WAYLAND_DISPLAY"] = "wayland-0"
    time.sleep(1)
    record = ["pw-record", "--raw", "--format", "s16", "--rate", "48000", "--channels", "2"]
    serve(*record, "-P", "{ stream.capture.sink=true }", "--target", "nfsh-null", str(SOUND))
    until("recording", SOUND.exists, 10)
    play(Keyboard("wayland-0"), Pad())


try:
    main()
except Failed as e:
    print(f"window: FAILED: {e}", flush=True)
    subprocess.run(["grim", str(SHOTS / "failed.png")], timeout=10)
    last = max(WORK.glob("*.log"), key=lambda p: p.stat().st_mtime)
    print(f"-- {last}, its end:\n" + "\n".join(last.read_text(errors="replace").splitlines()[-15:]))
    sys.exit(1)
print(f"window: passed, screenshots in {SHOTS}")
