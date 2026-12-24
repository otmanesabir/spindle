#!/usr/bin/env python3
"""A stand-in for the Kindle's quick settings panel: a window with a title, a size and taps.

usage: panel.py <title> <x> <y> <width> <height>
Reads "title <text>", "move <x> <y> <width> <height>", "unmap", "map" and "end" from its input.
Writes "tap <x> <y>" for every tap that reaches it, and "gone" when it is closed by someone else.
"""

import os
import select
import socket
import struct
import sys

TITLE, STRING, TRANSIENT = 39, 31, 68


class Screen:
    """As much of the X11 protocol as the stand-ins and checks need."""

    def __init__(self):
        number = os.environ["DISPLAY"].lstrip(":").split(".")[0]
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.connect(f"/tmp/.X11-unix/X{number}")
        self.socket.sendall(struct.pack("<BxHHHHxx", ord("l"), 11, 0, 0, 0))
        assert self.read(1) == b"\1", "the screen refused the connection"
        setup = self.read(7)
        setup = self.read(struct.unpack_from("<H", setup, 5)[0] * 4)
        self.base = struct.unpack_from("<I", setup, 4)[0]
        vendor, formats = struct.unpack_from("<H", setup, 16)[0], setup[21]
        self.root = struct.unpack_from("<I", setup, 32 + (vendor + 3) // 4 * 4 + formats * 8)[0]
        self.made = 0
        self.events = []

    def read(self, size):
        data = b""
        while len(data) < size:
            more = self.socket.recv(size - len(data))
            if not more:
                raise EOFError
            data += more
        return data

    def ask(self, kind, detail=0, body=b""):
        body += bytes(-len(body) % 4)
        self.socket.sendall(struct.pack("<BBH", kind, detail, 1 + len(body) // 4) + body)

    def next(self):
        """The next event, answer or error."""
        head = self.read(32)
        rest = struct.unpack_from("<I", head, 4)[0] * 4 if head[0] == 1 else 0
        return head + self.read(rest)

    def answer(self):
        while (message := self.next())[0] > 1:
            self.events.append(message)
        return message if message[0] else None

    def atom(self, name):
        self.ask(16, 0, struct.pack("<Hxx", len(name)) + name.encode())
        return struct.unpack_from("<I", self.answer(), 8)[0]

    def set(self, window, name, kind, size, data):
        count = len(data) // (size // 8)
        self.ask(18, 0, struct.pack("<IIIBxxxI", window, name, kind, size, count) + data)

    def property(self, window, name):
        self.ask(20, 0, struct.pack("<IIIII", window, name, 0, 0, 1000))
        answer = self.answer()
        return answer and answer[32:32 + struct.unpack_from("<I", answer, 16)[0] * answer[1] // 8]

    def window(self, title, x, y, width, height, shade=0xFFFFFF):
        self.made += 1
        window = self.base + self.made
        # Presses, releases, exposures and changes of the window itself.
        body = struct.pack("<IIhhHHHHIIII", window, self.root, x, y, width, height, 0, 1, 0,
                           0x802, shade, 1 << 2 | 1 << 3 | 1 << 15 | 1 << 17)
        self.ask(1, 0, body)
        self.title(window, title)
        return window

    def title(self, window, title):
        self.set(window, TITLE, STRING, 8, title.encode())

    def children(self):
        self.ask(15, 0, struct.pack("<I", self.root))
        answer = self.answer()
        count = struct.unpack_from("<H", answer, 16)[0]
        return struct.unpack_from(f"<{count}I", answer, 32)

    def place(self, window):
        self.ask(14, 0, struct.pack("<I", window))
        answer = self.answer()
        return answer and struct.unpack_from("<hhHH", answer, 12)

    def shown(self, window):
        self.ask(3, 0, struct.pack("<I", window))
        answer = self.answer()
        return bool(answer) and answer[26] == 2


def main():
    screen = Screen()
    window = screen.window(sys.argv[1], *map(int, sys.argv[2:6]))
    screen.ask(8, 0, struct.pack("<I", window))
    print("window", window, flush=True)
    while True:
        ready, _, _ = select.select([screen.socket, sys.stdin], [], [])
        if sys.stdin in ready:
            order, _, rest = (sys.stdin.readline().strip() or "end").partition(" ")
            if order == "end":
                return
            if order == "title":
                screen.title(window, rest)
            elif order == "move":
                screen.ask(12, 0, struct.pack("<IHxx4i", window, 15, *map(int, rest.split())))
            else:
                screen.ask({"map": 8, "unmap": 10}[order], 0, struct.pack("<I", window))
        if screen.socket in ready:
            try:
                event = screen.next()
            except EOFError:
                print("gone", flush=True)
                return
            if event[0] & 0x7F == 5:
                print("tap", *struct.unpack_from("<hh", event, 24), flush=True)
            if event[0] & 0x7F == 17:
                print("gone", flush=True)
                return


if __name__ == "__main__":
    main()
