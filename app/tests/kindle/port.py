"""Stands in for a Paperwhite's USB-C port: its chip, the chip's driver, the kernel and the plug.

`plug` is what is in the port: nothing, "headphones", "plain" headphones that take no battery power,
a "silent" thing that takes power but is no sound card, a "charger", a "computer", or a "sink", which
is a computer that lets itself be supplied for as long as the Kindle offers to.
"""

import os
import pathlib
import shutil
import struct
import threading
import time

KERNEL = ("4.9.77-lab126", "#1 SMP PREEMPT Thu Feb 12 06:35:21 UTC 2026")
ADD_ON = pathlib.Path(__file__).resolve().parents[3] / "kindle/usb-c/port.ko"
REGISTERS = {"07": 0x08, "08": 0x01, "09": 0x60, "15": 0xE2, "21": 0x89, "28": 0x18}
NO_CARDS = "--- no soundcards ---\n"
CARD = " 0 [EarPods        ]: USB-Audio - EarPods\n                      EarPods at usb-11210000.xhci-1, full speed\n"


def write(path, text):
    """In one step, because Spindle may read at any moment."""
    if not path.exists() or path.read_text() != text:
        draft = path.parent.parent / f"{path.name}.new"
        draft.write_text(text)
        draft.rename(path)


class Port:
    def __init__(self, kindle, turned_on=True, kernel=KERNEL, long="q"):
        self.long, self.buttons, self.times = long, None, 0
        self.root, self.plug, self.online = kindle.root / "system", None, False
        self.loads, self.wrong, self.powers = 0, [], True
        self.driver = self.root / "sys/bus/i2c/drivers/max20342/0-0035"
        self.devices, self.modules = self.root / "sys/bus/usb/devices", self.root / "proc/modules"
        self.cards = self.root / "proc/asound/cards"
        for folder in (self.driver, self.devices, self.cards.parent, self.root / "chip",
                       self.root / "dev/i2c", self.root / "proc/sys/kernel"):
            folder.mkdir(parents=True)
        (self.root / "dev/i2c/0").touch()
        for name, text in zip(("osrelease", "version"), kernel):
            (self.root / "proc/sys/kernel" / name).write_text(text + "\n")
        for name, value in REGISTERS.items():
            self.register(name, value)
        self.inputs, self.nodes = self.root / "sys/class/input", self.root / "dev/input"
        self.inputs.mkdir(parents=True)
        self.nodes.mkdir()
        self.add_input("platform/power.usb/input/input0/event0")
        self.modules.write_text("wlan_drv 1 0 - Live\n")
        self.cards.write_text(NO_CARDS)
        for name, text in {"usb_swc": "0b11", "low_power": "1", "online": "0"}.items():
            (self.driver / name).write_text(text + "\n")
        shutil.copyfile(ADD_ON, kindle.home / "port.ko")
        if turned_on:
            (kindle.drive / "usb-c.txt").touch()
        self.ended = threading.Event()
        threading.Thread(target=self.live, daemon=True).start()

    def register(self, name, value=None):
        path = self.root / "chip" / name
        if value is None:
            text = path.read_text()
            return int(text, 16) if text else None
        write(path, f"{value:02x}")

    def switch(self, value):
        write(self.driver / "usb_swc", f"0b{value:02b}\n")

    def loaded(self):
        return "spindle_port " in self.modules.read_text()

    def live(self):
        while not self.ended.wait(0.01):
            try:
                self.step()
            except (FileNotFoundError, ValueError):
                pass

    def step(self):
        roles = self.register("21")
        if roles is None:
            return
        # The driver reads settings as binary numbers without the `0b` it shows them with. What it
        # cannot read counts as nothing. Its own text ends with a new line, what is written does not.
        text = (self.driver / "usb_swc").read_text()
        if text and not text.endswith("\n"):
            self.switch(int(text, 2) if set(text) <= {"0", "1"} else 0)
        text = (self.driver / "low_power").read_text()
        if text in ("0", "1") and not (self.root / "chip/stays awake").exists():
            self.register("15", 0xE0 | 2 * int(text))
        offers = roles == 0x8B
        supplied = self.plug in ("charger", "computer") or self.plug == "sink" and not offers
        if supplied != self.online:
            self.online = supplied
            write(self.driver / "online", f"{int(supplied)}\n")
            self.switch(0b10 if supplied and self.plug != "charger" else 0b11)
        takes = offers and self.plug is not None and not supplied
        power = takes and self.plug != "plain" and self.powers
        self.register("07", 0x01 if supplied else 0x08)
        self.register("08", 0x05 if power else 0x01)
        self.register("09", 0x10 if supplied else 0x28 if takes else 0x00)
        loaded = self.loaded()
        turned = (self.devices / "usb1").exists()
        if loaded and not turned:
            self.loads += 1
            if not power:
                self.wrong.append(f"turned around for {self.plug}")
            for name in ("usb1", "usb2"):
                (self.devices / name).mkdir()
        elif turned and not loaded:
            for name in ("usb1", "usb2"):
                (self.devices / name).rmdir()
        joined = (self.driver / "usb_swc").read_text().strip() == "0b10"
        heard = turned and loaded and joined and power and self.plug == "headphones"
        if heard != (self.cards.read_text() == CARD):
            write(self.cards, CARD if heard else NO_CARDS)
            self.unplug_buttons()
            if heard:
                time.sleep(0.1)
                self.times += 1
                number = 1 + self.times
                self.buttons = os.open(self.add_input(
                    f"platform/11211000.usb/11210000.xhci/usb1/1-1/1-1:1.3/0003/input/"
                    f"input{number}/event{number}"), os.O_RDWR)

    def add_input(self, place):
        """Returns the file a program reads what is pressed from."""
        device = self.root / "sys/devices" / place
        device.mkdir(parents=True)
        node = self.nodes / device.name
        os.mkfifo(node)
        (self.inputs / device.name).symlink_to(device)
        return node

    def unplug_buttons(self):
        if self.buttons is not None:
            os.close(self.buttons)
            self.buttons = None
            for node in self.nodes.glob("event[1-9]*"):
                (self.inputs / node.name).unlink()
                node.unlink()

    def button(self, code, *values):
        """1 is pressed, 2 is still held and 0 is let go. The kernel ends each with an empty event."""
        event = struct.Struct(f"={self.long}{self.long}HHi")
        for value in values:
            os.write(self.buttons, event.pack(9, 9, 1, code, value) + event.pack(9, 9, 0, 0, 0))

    def others_read(self):
        """Whether anything has the input that is not on USB open."""
        try:
            os.close(os.open(self.nodes / "event0", os.O_WRONLY | os.O_NONBLOCK))
            return True
        except OSError:
            return False

    def usual(self):
        """Whether nothing Spindle changes is left."""
        lines = (self.driver / "usb_swc").read_text().strip()
        return (all(self.register(name) == REGISTERS[name] for name in ("15", "21", "28"))
                and (lines == "0b11" or self.online) and not self.loaded()
                and not list(self.devices.iterdir()))
