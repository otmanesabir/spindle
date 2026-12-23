#!/usr/bin/env python3
"""Measures Spindle on this computer with a stand-in player and prints a Markdown table.

usage: bench.py <program> [program for the Kindle, package]
"""

import pathlib
import platform
import re
import signal
import statistics
import subprocess
import sys
import time

import run

ROUNDS = 3
SECONDS = 3
rows = []


def add(what, values, unit, where="This computer"):
    middle, spread = statistics.median(values), (min(values), max(values))
    digits = 0 if middle >= 100 else 1
    text = f"{middle:.{digits}f} {unit}"
    if len(values) > 1 and f"{spread[0]:.{digits}f}" != f"{spread[1]:.{digits}f}":
        text += f" ({spread[0]:.{digits}f} to {spread[1]:.{digits}f})"
    rows.append((what, text, where))


def memory(pid):
    rollup = pathlib.Path(f"/proc/{pid}/smaps_rollup").read_text()
    return int(re.search(r"\nPss:\s+(\d+)", rollup)[1]) / 1024


def effort(kindle):
    """Processor time in milliseconds and wake-ups, both for each second."""
    pid = kindle.process.pid
    threads = pathlib.Path(f"/proc/{pid}/task")
    # Finer than the hundredths of a second in `stat`.
    look = lambda: (sum(int((t / "schedstat").read_text().split()[0]) for t in threads.iterdir())
                    / 1e6, run.work(pid)[1])
    before, began = look(), time.monotonic()
    time.sleep(SECONDS)
    after, took = look(), time.monotonic() - began
    return [(b - a) / took for a, b in zip(before, after)]


def tap(kindle):
    """From the press until the screen shows it, in milliseconds."""
    area = (544, 1454, 148, 148)
    before = kindle.picture(*area)
    mouse = lambda *what: subprocess.run(["xdotool", *what], env=kindle.environment, check=True)
    mouse("mousemove", *map(str, run.PLAY))
    began = time.monotonic()
    mouse("mousedown", "1")
    run.wait(lambda: kindle.picture(*area) != before, "highlight", 2)
    took = time.monotonic() - began
    mouse("mousemove", "10", "300", "mouseup", "1")
    run.wait(lambda: kindle.picture(*area) == before, "the button as it was", 2)
    return took * 1000


def round_of(results, last):
    kindle, book = run.Kindle(), None
    note = lambda name, value: results.setdefault(name, []).append(value)
    try:
        run.wait(lambda: kindle.picture(0, 0, 100, 100), "the empty screen")
        began = time.monotonic()
        kindle.start()
        run.wait(lambda: len(set(kindle.picture(0, 0, 400, 200))) > 1, "the first screen")
        note("start", (time.monotonic() - began) * 1000)
        start, kindle.start = kindle.start, lambda: None
        run.playing(kindle)
        kindle.start = start
        time.sleep(1)
        for number in range(3):
            note("tap", tap(kindle))
        note("playing", effort(kindle))
        note("memory", memory(kindle.process.pid))
        book = subprocess.Popen(["xlogo", "-geometry", "1236x1648+0+0"], env=kindle.environment)
        run.wait(lambda: 200 < kindle.picture(600, 20, 1, 1)[0], "the book")
        time.sleep(1)
        note("behind", effort(kindle))
        if not last:
            return
        kindle.output(0)
        gst = lambda: subprocess.run(["pgrep", "-f", f"{kindle.root}/bin/gst"], capture_output=True)
        run.wait(lambda: not gst().stdout, "the sound program to end", 25)
        for _ in range(ROUNDS):
            note("paused", effort(kindle))
    finally:
        if book:
            book.terminate()
            book.wait()
        kindle.close()
        run.shutil.rmtree(kindle.root)


def main():
    # Being stopped still ends the stand-ins.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))
    results = {}
    for number in range(ROUNDS):
        round_of(results, number == ROUNDS - 1)
    add("Start until the first screen shows", results["start"], "ms")
    add("Press until the button reacts", results["tap"], "ms")
    for name, text in (("playing", "playing"), ("behind", "playing behind a book"),
                       ("paused", "paused behind a book")):
        cpu, wakes = zip(*results[name])
        add(f"Processor time each second, {text}", cpu, "ms")
        add(f"Wake-ups each second, {text}", wakes, "times")
    add("Memory while playing", results["memory"], "MB")

    cover = run.HERE.parent / "baseline.jpg"
    times = {}
    for _ in range(ROUNDS):
        lines = subprocess.run([sys.argv[1], "measure", cover], capture_output=True, text=True,
                               check=True).stdout.splitlines()
        for name, value in (re.fullmatch(r"(.+): ([\d.]+) ms", line).groups() for line in lines):
            times.setdefault(name, []).append(float(value))
    for name in ("draw now playing", "draw library", "fit a cover to the screen"):
        add(name.capitalize(), times[name], "ms")
    if len(sys.argv) > 3:
        megabytes = lambda path: [pathlib.Path(path).stat().st_size / 1e6]
        add("Spindle's program", megabytes(sys.argv[2]), "MB", "File for the Kindle")
        add("Download with everything but Spotify's player", megabytes(sys.argv[3]), "MB",
            "File for the Kindle")

    model = re.search(r"model name\s+: (.+)", pathlib.Path("/proc/cpuinfo").read_text())
    print(f"This computer: {model[1] if model else platform.machine()}. Spotify's player is a stand-in and is not counted.\n")
    print("| | Result | Measured on |\n| --- | --- | --- |")
    for row in rows:
        print("| " + " | ".join(row) + " |")


main()
