#!/usr/bin/env python3
"""Leaves Spindle alone in every state at once and fails if it grows, works, or stays when it should end.

usage: idle.py <program> <minutes>, where more than ten minutes also shows that it ends by itself.
"""

import concurrent.futures
import subprocess
import sys
import time

import run
from soak import size

LIMIT = 600


def close(kindle):
    kindle.tap(run.CLOSE)
    run.wait(lambda: set(kindle.picture()) == {0}, "the window to go away")


def playing(kindle):
    run.playing(kindle)


def playing_closed(kindle):
    run.playing(kindle)
    close(kindle)


def paused(kindle):
    run.playing(kindle)
    kindle.tap(run.PLAY)
    run.wait(lambda: kindle.commands()[-1] == "pause", "pause")


def paused_on_the_port(kindle):
    run.on_the_port(kindle)
    kindle.tap(run.PLAY)
    run.wait(lambda: kindle.commands()[-1] == "pause", "pause")


def headphones_gone_closed(kindle):
    run.playing(kindle)
    close(kindle)
    kindle.output(0)


def library(kindle):
    run.playing(kindle)
    kindle.output(0)
    kindle.tap(run.LIBRARY)


def behind_a_book(kindle):
    run.playing(kindle)
    kindle.output(0)
    kindle.book = subprocess.Popen(["xlogo", "-geometry", "1236x1648+0+0"], env=kindle.environment)


def offline(kindle):
    run.playing(kindle)
    kindle.output(0)
    kindle.set("offline")


def signed_out(kindle):
    kindle.start()
    run.wait(lambda: run.steady(kindle.picture), "a still screen")


def spotify_refuses(kindle):
    kindle.api_status = 500
    kindle.start()
    run.wait(lambda: run.steady(kindle.picture), "a still screen")


# What the owner left behind, whether Spindle should end by itself, and the milliseconds of
# processor time it may use each second.
STATES = [
    (playing, False, 20), (playing_closed, False, 20), (paused, False, 1), (library, False, 1),
    (headphones_gone_closed, True, 1), (behind_a_book, True, 1), (offline, False, 2),
    (paused_on_the_port, False, 5), (signed_out, False, 1), (spotify_refuses, False, 1),
]


def leave(state, minutes):
    prepare, ends, effort = state
    kindle = run.Kindle(signed_in=prepare is not signed_out)
    try:
        prepare(kindle)
        time.sleep(15)
        pid, started, end = kindle.process.pid, time.time(), time.time() + minutes * 60
        before, first = run.work(pid), size(pid)
        last, after, seconds = first, before, 0
        while time.time() < end and kindle.process.poll() is None:
            try:
                last, after, seconds = size(pid), run.work(pid), time.time() - started
            except (FileNotFoundError, ProcessLookupError, TypeError):
                break
            time.sleep(1)
        ended = kindle.process.poll()
        used = (after[0] - before[0]) / max(seconds, 1)
        problems = [
            ended is not None and not ends and f"ended with {ended}",
            ends and minutes * 60 > LIMIT + 60 and ended != 0 and "did not end by itself",
            last[0] > first[0] + 500 and "grew",
            (last[1] > first[1] + 1 or last[2] > first[2] + 1) and "left files or threads open",
            used > effort and "worked too hard",
        ]
        found = ", ".join(filter(None, problems))
        print(f"{'FAIL' if found else 'ok  '}  {prepare.__name__}: {seconds:.0f} s, {used:.2f} ms a second, "
              f"{first[0]} to {last[0]} KB, files {first[1]} to {last[1]}, threads {first[2]} to {last[2]}"
              f"{', ended by itself' if ended == 0 else ''} {found}", flush=True)
        return not found
    finally:
        if hasattr(kindle, "book"):
            kindle.book.kill()
        kindle.close()


def main():
    minutes = float(sys.argv[2])
    with concurrent.futures.ThreadPoolExecutor(len(STATES)) as pool:
        results = list(pool.map(lambda state: leave(state, minutes), STATES))
    sys.exit(0 if all(results) else 1)


main()
