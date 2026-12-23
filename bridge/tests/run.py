"""Runs the scenarios in client.c, playing Spindle's part, and checks what arrives.

usage: run.py <command to run the client...> <libpulse.so> [scenario...]
The command can start with "valgrind --leak-check=full" to look for leaks and use after free.
"""
import math, os, socket, struct, subprocess, sys, tempfile, threading, time

FORMAT, PCM, CORK, UNCORK, FLUSH = 1, 2, 3, 4, 5
PLAYED, LATENCY = 1, 2

def read(link, size):
    data = b""
    while len(data) < size:
        part = link.recv(size - len(data))
        if not part:
            return None
        data += part
    return data

class App:
    """What Spindle does with one connection."""

    def __init__(self, link):
        self.link, self.kinds, self.sound, self.form, self.flushes = link, [], bytearray(), [], 0

    def serve(self):
        try:
            self.link.sendall(struct.pack("<II", LATENCY, 250000))
            while (head := read(self.link, 8)) is not None:
                kind, size = struct.unpack("<II", head)
                body = read(self.link, size) if size else b""
                if body is None:
                    break
                self.kinds.append(kind)
                if kind == FORMAT:
                    self.form = list(struct.unpack("<II", body))
                if kind == FLUSH:
                    self.flushes += 1
                if kind == PCM:
                    self.sound.extend(body)
                self.answer(kind, body)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def answer(self, kind, body):
        if kind == PCM:
            self.played(len(body))

    def played(self, size):
        self.link.sendall(struct.pack("<II", PLAYED, size))

class Late(App):
    """Takes sound only once paused."""
    held = 0
    def answer(self, kind, body):
        self.held += len(body) if kind == PCM else 0
        if kind == CORK:
            self.played(self.held)

class Dying(App):
    def answer(self, kind, body):
        if len(self.sound) > 100_000:
            self.link.close()
            raise BrokenPipeError
        self.played(len(body))

class Hanging(App):
    def serve(self):
        time.sleep(60)

class Paced(App):
    """Holds about as much as the Kindle's pipe and sound system, then takes sound as it is played."""
    ends = 0
    def answer(self, kind, body):
        if kind == PCM:
            now = time.monotonic()
            self.ends = max(self.ends, now) + len(body) / 4 / 44100
            time.sleep(max(0, self.ends - now - 0.39))
            self.played(len(body))

class Careful(App):
    """Each sample says how many flushes came before it."""
    def answer(self, kind, body):
        if kind == PCM:
            assert struct.unpack("<h", body[:2])[0] == self.flushes, "sound from before a flush"
        super().answer(kind, body)

def intact(app):
    samples = struct.unpack(f"<{len(app.sound) // 2}h", app.sound)
    assert app.form == [44100, 2], app.form
    assert len(samples) == 88200, len(samples)
    kinds = app.kinds
    assert kinds[0] == 1 and kinds.index(4) < kinds.index(2) and kinds[-2:] == [3, 5], kinds
    worst = max(abs(s - 16384 * math.sin(2 * math.pi * 441 * (i // 2) / 44100)) for i, s in enumerate(samples))
    assert worst < 4, f"tone differs by {worst}"
    print(f"one second of 441 Hz arrived intact, worst sample error {worst:.2f} of 32768")

SCENARIOS = {
    "tone": App, "refused_write": App, "context_ends": App, "stream_ends": App, "unref_ends": App,
    "loop_stops": App, "runs_out_while_paused": Late, "pauses_and_flushes": Careful, "app_dies": Dying,
    "app_hangs": Hanging, "too_much": App, "churn": App, "resting": Paced,
    "asking": App, "stops_while_waiting": App,
}

def run(command, name):
    apps, threads, errors = [], [], []

    def serve(app):
        try:
            app.serve()
            paused = False
            for kind in app.kinds:
                assert not (paused and kind == PCM), "sound followed a pause"
                paused = kind == CORK or paused and kind != UNCORK
        except Exception as error:
            errors.append(error)
            app.link.close()

    def accept(server):
        while True:
            try:
                link, _ = server.accept()
            except OSError:
                return
            apps.append(SCENARIOS[name](link))
            threads.append(threading.Thread(target=serve, args=(apps[-1],), daemon=True))
            threads[-1].start()

    with tempfile.TemporaryDirectory() as folder, socket.socket(socket.AF_UNIX) as server:
        path = os.path.join(folder, "audio")
        server.bind(path)
        server.listen(16)
        threading.Thread(target=accept, args=(server,), daemon=True).start()
        environment = {**os.environ, "SPINDLE_AUDIO_SOCKET": path}
        done = subprocess.run([*command, name], timeout=120, env=environment)
        assert done.returncode == 0, errors[0] if errors else f"the client ended with {done.returncode}"
        if SCENARIOS[name] is not Hanging:
            for thread in threads:
                thread.join(5)
        assert not errors, errors[0]
        if name == "tone":
            intact(apps[0])

library = next(i for i, argument in enumerate(sys.argv) if argument.endswith(".so"))
failed = False
for name in sys.argv[library + 1:] or SCENARIOS:
    try:
        run(sys.argv[1:library + 1], name)
        print(f"ok {name}", flush=True)
    except (AssertionError, subprocess.TimeoutExpired) as error:
        failed = True
        print(f"FAILED {name}: {error}", flush=True)
sys.exit(failed)
