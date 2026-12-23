#!/usr/bin/env python3
"""Stands in for Soloist: the same command line, WebSocket messages and sound link, no Spotify.

Files in FAKE_KINDLE steer it: `unpaired`, `expired`, `crash`, `slow-version`, `dry` (it plays but
sends no sound), and `push`, whose lines are sent
to Spindle as they are.
"""

import base64
import hashlib
import json
import math
import os
import pathlib
import socket
import struct
import sys
import threading
import time

state = pathlib.Path(os.environ["FAKE_KINDLE"])
arguments = sys.argv[1:]

if arguments == ["--version"]:
    time.sleep(3 if (state / "slow-version").exists() else 0)
    print("soloist stand-in")
    sys.exit(0)
if arguments[0] == "setup-api-key":
    (state / "key").write_text(sys.stdin.read())
    sys.exit(1 if (state / "bad-key").exists() else 0)
with open(state / "starts", "a") as starts:
    starts.write(f"{os.getpid()}\n")
if (state / "expired").exists():
    sys.exit(10)
if (state / "crash").exists():
    sys.exit(3)

data = pathlib.Path(arguments[arguments.index("-D") + 1])
data.mkdir(parents=True, exist_ok=True)
public = socket.create_server(("0.0.0.0", 0))
server = socket.create_server(("127.0.0.1", 0))
cache = open(pathlib.Path(arguments[arguments.index("-C") + 1]).parent / "in use", "w")
(data / "ws.port").write_text(str(server.getsockname()[1]))
client, _ = server.accept()
request = b""
while b"\r\n\r\n" not in request:
    request += client.recv(4096)
key = next(l for l in request.split(b"\r\n") if l.lower().startswith(b"sec-websocket-key:"))
proof = key.split(b":")[1].strip() + b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
accept = base64.b64encode(hashlib.sha1(proof).digest()).decode()
client.sendall(
    f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
    f"Sec-WebSocket-Accept: {accept}\r\n\r\n".encode()
)
lock = threading.Lock()


def send(message):
    payload = (message if isinstance(message, str) else json.dumps(message)).encode()
    size = bytes([len(payload)]) if len(payload) < 126 else b"\x7e" + struct.pack(">H", len(payload))
    with lock:
        client.sendall(b"\x81" + size + payload)


SONGS = ["Paper Lanterns", "Slow Harbour", "Nine Windows", "The Long Way Home"]


class Player:
    song, playing, active, volume, shuffle = 0, False, False, 30, False
    at, since = 0.0, time.time()

    def position(self):
        moved = time.time() - self.since if self.playing else 0
        return {
            "position_ms": int((self.at + moved) * 1000),
            "timestamp_ms": int(time.time() * 1000),
            "speed": 1.0 if self.playing else 0.0,
        }

    def item(self):
        if self.song is None:
            return {"uri": ""}
        name = SONGS[self.song % len(SONGS)]
        decorations = {
            "identity": {"name": name},
            "playback": {"duration_ms": 214000},
            "creators": [{"entity": {"decorations": {"identity": {"name": "Marlow"}}}}],
        }
        return {"uri": f"spotify:track:{self.song}", "decorations": decorations}

    def state(self):
        send({
            "type": "playback_state", "is_active": self.active, "item": self.item(),
            "status": "playing" if self.playing else "paused", "position": self.position(),
            "volume": self.volume, "options": {"shuffle": self.shuffle},
        })

    def go(self, playing):
        self.at = self.position()["position_ms"] / 1000
        self.since, self.playing = time.time(), playing
        if playing:
            self.active = True
        self.state()


player = Player()


def message(kind, payload):
    return struct.pack("<II", kind, len(payload)) + payload


def sound():
    link = socket.socket(socket.AF_UNIX)
    link.connect(os.environ["SPINDLE_AUDIO_SOCKET"])
    link.sendall(message(1, struct.pack("<II", 44100, 2)))
    replies, phase, corked = link.makefile("rb"), 0, False
    replies.read(8)
    while True:
        if (state / "dry").exists():
            time.sleep(0.02)
            continue
        if not player.playing:
            if not corked:
                link.sendall(message(3, b""))
                corked = True
            time.sleep(0.02)
            continue
        if corked:
            link.sendall(message(4, b""))
            corked = False
        frames = b"".join(
            struct.pack("<hh", value, value)
            for value in (
                int(9000 * math.sin(2 * math.pi * 440 * (phase + i) / 44100)) for i in range(2048)
            )
        )
        phase += 2048
        link.sendall(message(2, frames))
        replies.read(8)


def pushes():
    seen = 0
    while True:
        path = state / "push"
        lines = path.read_text().splitlines() if path.exists() else []
        for line in lines[seen:]:
            player.active = json.loads(line).get("is_active", player.active)
            send(line)
        seen = len(lines)
        time.sleep(0.02)


paired = not (state / "unpaired").exists()
send({"type": "auth_state", "logged_in": paired, "is_active": False, "device_name": "Spindle"})
threading.Thread(target=pushes, daemon=True).start()
if paired:
    threading.Thread(target=sound, daemon=True).start()

frames = client.makefile("rb")
while head := frames.read(2):
    size = head[1] & 127
    if size == 126:
        size = struct.unpack(">H", frames.read(2))[0]
    mask = frames.read(4)
    text = bytes(b ^ mask[i % 4] for i, b in enumerate(frames.read(size)))
    if head[0] & 15 != 1:
        continue
    command = json.loads(text)
    with open(state / "commands", "a") as commands:
        commands.write(json.dumps(command) + "\n")
    name = command["command"]
    if name in ("play", "pause"):
        player.go(name == "play")
    elif name in ("skip_next", "skip_prev"):
        player.song += 1 if name == "skip_next" else -1
        player.at, player.since = 0, time.time()
        send({"type": "track_changed", "item": player.item()})
        player.state()
    elif name == "seek":
        player.at, player.since = command["position_ms"] / 1000, time.time()
        send({"type": "position_sync", "position": player.position()})
    elif name == "set_volume":
        player.volume = command["volume"]
        send({"type": "volume_changed", "volume": player.volume})
    elif name == "set_shuffle":
        player.shuffle = command["enabled"]
        send({"type": "options_changed", "options": {"shuffle": player.shuffle}})
    elif name == "activate":
        player.active = True
        send({"type": "device_changed", "is_active": True, "device_name": "Spindle"})

# Like the real one, it keeps running without a client until it is told to stop.
while True:
    time.sleep(1)
