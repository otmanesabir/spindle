#!/usr/bin/env python3
"""Uses Spindle without a break and fails if it keeps growing. usage: soak.py <program> <minutes>"""

import pathlib
import random
import re
import signal
import sys
import time

import run


def size(pid):
    """Memory in KB, open files and threads."""
    process = pathlib.Path(f"/proc/{pid}")
    memory = int(re.search(r"\nPss_Anon:\s+(\d+)", (process / "smaps_rollup").read_text())[1])
    return memory, len(list((process / "fd").iterdir())), len(list((process / "task").iterdir()))


def headphones(kindle, _):
    kindle.output(0)
    time.sleep(0.3)
    kindle.output(random.choice([1, 2]))
    time.sleep(0.3)
    kindle.tap(run.PLAY)


killed = 0


def restart_player(kindle, _):
    """Spindle gives up after more than three restarts in five minutes, so this stays below that."""
    global killed
    if time.time() - killed > 110:
        killed = time.time()
        run.os.kill(int(kindle.lines("starts")[-1]), signal.SIGKILL)


STEPS = [
    run.song, headphones, restart_player,
    lambda kindle, _: kindle.tap(run.LIBRARY),
    lambda kindle, _: kindle.tap(run.LOUDER),
    lambda kindle, _: kindle.tap((random.randrange(90, 1000), random.randrange(200, 1640))),
    lambda kindle, _: kindle.event("readyToSuspend"),
]


def main():
    kindle, end, number, sizes = run.playing(run.Kindle()), time.time() + float(sys.argv[2]) * 60, 0, []
    next_look = time.time() + 20
    while time.time() < end:
        number += 1
        random.choice(STEPS)(kindle, number)
        time.sleep(0.2)
        assert kindle.process.poll() is None, "Spindle ended"
        assert "Broken" not in (kindle.home / "log.txt").read_text(), "Spindle gave up on the player"
        if time.time() > next_look:
            next_look += 20
            sizes.append(size(kindle.process.pid))
            print(number, *sizes[-1], flush=True)
    third = max(1, len(sizes) // 3)
    early, late = ([max(column) for column in zip(*part)] for part in (sizes[third:2 * third], sizes[-third:]))
    print(f"{number} actions. Most memory, files and threads: {early} in the middle, {late} at the end")
    kindle.stop()
    kindle.close()
    sys.exit(0 if late[0] <= early[0] * 1.05 + 200 and late[1] <= early[1] + 2 and late[2] <= early[2] + 2 else 1)


if __name__ == "__main__":
    main()
