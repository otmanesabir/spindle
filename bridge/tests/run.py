"""Plays one second of tone through the bridge and checks what arrives."""
import math, os, socket, struct, subprocess, sys, tempfile, threading

def read(link, size):
    data = b""
    while len(data) < size:
        part = link.recv(size - len(data))
        if not part:
            return None
        data += part
    return data

kinds, sound, form = [], bytearray(), []

def serve(server):
    link, _ = server.accept()
    link.sendall(struct.pack("<II", 2, 250000))
    while (head := read(link, 8)) is not None:
        kind, size = struct.unpack("<II", head)
        body = read(link, size) if size else b""
        kinds.append(kind)
        if kind == 1:
            form.extend(struct.unpack("<II", body))
        if kind == 2:
            sound.extend(body)
            link.sendall(struct.pack("<II", 1, len(body)))

with tempfile.TemporaryDirectory() as folder:
    path = os.path.join(folder, "audio")
    server = socket.socket(socket.AF_UNIX)
    server.bind(path)
    server.listen(1)
    thread = threading.Thread(target=serve, args=(server,), daemon=True)
    thread.start()
    subprocess.run(sys.argv[1:], check=True, timeout=30, env={**os.environ, "SPINDLE_AUDIO_SOCKET": path})
    thread.join(5)

samples = struct.unpack(f"<{len(sound) // 2}h", sound)
assert form == [44100, 2], form
assert len(samples) == 88200, len(samples)
assert kinds[0] == 1 and kinds.index(4) < kinds.index(2) and kinds[-2:] == [3, 5], kinds
worst = max(abs(s - 16384 * math.sin(2 * math.pi * 441 * (i // 2) / 44100)) for i, s in enumerate(samples))
assert worst < 4, f"tone differs by {worst}"
print(f"one second of 441 Hz arrived intact, worst sample error {worst:.2f} of 32768")
