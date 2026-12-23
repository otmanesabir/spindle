#!/usr/bin/env python3
"""Stands in for the Kindle's own tools. Its state is a folder of small files a test can change.

It is called under the name of the tool it replaces. A file called `fail-<tool>` makes that tool
fail, `hang-<tool>` makes it hang, and every call is written to `calls`. `late-insmod` holds the
seconds that loading an add-on takes. As in a real kernel, nothing can stop it meanwhile.
"""

import os
import pathlib
import signal
import sys
import time

state = pathlib.Path(os.environ["FAKE_KINDLE"])
tool, arguments = pathlib.Path(sys.argv[0]).name, sys.argv[1:]


def read(name, default=""):
    try:
        return (state / name).read_text().strip()
    except FileNotFoundError:
        return default


with open(state / "calls", "a") as calls:
    calls.write(" ".join([tool, *arguments]) + "\n")
if (state / f"fail-{tool}").exists():
    sys.exit(1)

while (state / f"hang-{tool}").exists():
    time.sleep(0.1)

if tool == "lipc-get-prop":
    value = read(arguments[1])
    if not value:
        sys.exit(1)
    print(value)
elif tool == "lipc-set-prop":
    kind, _service, name, value = arguments
    assert kind in ("-i", "-s")
    (state / name).write_text(value)
    if name == "BTenable":
        (state / "BTstate").write_text(value[0])
elif tool == "lipc-wait-event":
    flag, _service, names = arguments
    assert flag == "-m"
    seen = dict.fromkeys(names.split(","), 0)
    while True:
        for event in seen:
            lines = read(f"event-{event}").splitlines()
            for line in lines[seen[event]:]:
                print(event, line, flush=True)
            seen[event] = len(lines)
        time.sleep(0.02)
elif tool == "iptables":
    action, chain, rule = arguments[0], arguments[1], " ".join(arguments[2:])
    assert chain == "INPUT"
    rules = read("rules").splitlines()
    if action == "-S":
        print("\n".join(f"-A INPUT {rule}" for rule in rules))
        sys.exit(0)
    if action == "-I":
        rules.insert(0, rule)
    elif rule not in rules:
        sys.exit(1)
    elif action == "-D":
        rules.remove(rule)
    (state / "rules").write_text("\n".join(rules))
elif tool == "devcap-get-feature":
    print(read(arguments[1], "0"))
elif tool in ("insmod", "rmmod"):
    modules = pathlib.Path(os.environ["SPINDLE_TEST_ROOT"]) / "proc/modules"
    others = [line for line in modules.read_text().splitlines() if not line.startswith("spindle_port ")]
    if tool == "insmod":
        if late := read("late-insmod"):
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            (state / "in the kernel").touch()
            time.sleep(float(late))
        assert pathlib.Path(arguments[0]).read_bytes()[:4] == b"\x7fELF"
        others.append("spindle_port 16384 0 - Live")
    draft = modules.with_suffix(".new")
    draft.write_text("\n".join(others) + "\n")
    draft.rename(modules)
elif tool == "aplay":
    device = arguments[arguments.index("-D") + 1]
    cards = pathlib.Path(os.environ["SPINDLE_TEST_ROOT"]) / "proc/asound/cards"
    there = lambda: "USB-Audio" in cards.read_text()
    if device != "plughw:0,0" or not there():
        sys.exit(1)
    with open(state / "sound", "ab") as sound:
        while data := sys.stdin.buffer.read1(16384):
            while (state / "stuck").exists():
                time.sleep(0.05)
            if not there():
                sys.exit(1)
            sound.write(data)
            sound.flush()
            time.sleep(len(data) / 176400)
elif tool.startswith("gst-launch-"):
    form = "audio/x-raw-int," if tool == "gst-launch-0.10" else "audio/x-raw,format=S16LE,layout=interleaved,"
    if not any(argument.startswith(form) for argument in arguments) or read("audioOutputConnected", "0") == "0":
        sys.exit(1)
    with open(state / "sound", "ab") as sound:
        while data := sys.stdin.buffer.read1(16384):
            while (state / "stuck").exists():
                time.sleep(0.05)
            sound.write(data)
            sound.flush()
            time.sleep(len(data) / 176400)
else:
    sys.exit(f"unknown tool {tool}")
