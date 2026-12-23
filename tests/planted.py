#!/usr/bin/env python3
"""Plants bugs, one at a time in a copy of the source, and checks that a test notices each one."""

import concurrent.futures
import os
import pathlib
import shutil
import signal
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
# file, original, bug, and what should notice: "unit" or the name of a scenario
BUGS = [
    ("app/src/app.rs", "if self.sounding() { self.pause(now) } else { Vec::new() }", "Vec::new()", "unit"),
    ("app/src/app.rs", "level <= EMPTY_BATTERY && self.sounding()", "false", "unit"),
    ("app/src/app.rs", "now.duration_since(at) >= PAUSE_LIMIT", "false", "unit"),
    ("app/src/app.rs", "effects.push(Effect::Pairing(false));", "", "unit"),
    ("app/src/oauth.rs", 'if value("state")? != self.state {', "if false {", "unit"),
    ("app/src/settings.rs", ".mode(0o600)", ".mode(0o644)", "unit"),
    ("app/src/install.rs", "if paths.version().is_some() {", "if true {", "unit"),
    ("app/src/http.rs", "size > MAX_BODY - body.len() as u64", "false", "unit"),
    ("app/src/run.rs", "    shared.changes.lock().unwrap().undo(|_| true);\n    let _ = std::fs::remove_file(&shared", "    let _ = std::fs::remove_file(&shared", "closing_puts_everything_back"),
    ("app/src/engine.rs", "starts.len() > MAX_RESTARTS", "false", "crashing_player_is_not_restarted_forever"),
    ("app/src/engine.rs", "stop_with_parent(&mut command);", "", "killed_spindle_leaves_nothing_behind"),
    ("app/src/audio.rs", "Some(sink) if sink.since.elapsed() >= LASTING => failures = 0,", "Some(_) => failures = 0,", "sound_system_fails"),
    ("app/src/kindle.rs", "is_some_and(|rules| !rules.contains(&wanted))", "is_none_or(|rules| !rules.contains(&wanted))", "killed_spindle_leaves_nothing_behind"),
    ("app/src/run.rs", "settings::clear_setup(&file)?;", "", "first_start"),
    ("app/src/control.rs", "            setsid();\n", "", "music_goes_on_while_reading"),
    ("app/src/main.rs", "    restore(folder)\n}\n\nfn main", "    Ok(())\n}\n\nfn main", "music_goes_on_while_reading"),
]


def noticed(number, bug, folder):
    result = attempt(number, bug, folder)
    print(result, flush=True)
    return result


def attempt(number, bug, folder):
    file, original, planted, test = bug
    copy = folder / str(number)
    ignore = shutil.ignore_patterns("target", ".git")
    shutil.copytree(ROOT, copy, ignore=ignore)
    path = copy / file
    text = path.read_text()
    if text.count(original) != 1:
        return f"BROKEN  bug {number}: {file} no longer has exactly one: {original!r}"
    path.write_text(text.replace(original, planted))
    shutil.copytree(folder / "seed", copy / "target", symlinks=True)
    environment = {**os.environ, "CARGO_TARGET_DIR": str(copy / "target"), "RUSTFLAGS": "-Awarnings",
                   "CARGO_BUILD_JOBS": "2"}
    build = ["cargo", "build", "-q", "-p", "spindle"]
    run = lambda command: subprocess.run(command, cwd=copy, env=environment, capture_output=True)

    def fails(command):
        """A bug that makes the tests hang is noticed too."""
        process = subprocess.Popen(command, cwd=copy, env=environment, start_new_session=True,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            return process.wait(40) != 0
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
            return True

    if test == "unit":
        if run(["cargo", "test", "-q", "-p", "spindle", "--no-run"]).returncode:
            return f"BROKEN  bug {number} does not compile"
        failed = fails(["cargo", "test", "-q", "-p", "spindle"])
    else:
        if run(build).returncode:
            return f"BROKEN  bug {number} does not compile"
        failed = fails(["python3", "app/tests/kindle/run.py", "target/debug/spindle", test])
    shutil.rmtree(copy)
    return f"{'ok    ' if failed else 'MISSED'}  {test}: {original.strip().splitlines()[0][:70]}"


def main():
    with tempfile.TemporaryDirectory() as folder, concurrent.futures.ThreadPoolExecutor(16) as pool:
        seed = {**os.environ, "CARGO_TARGET_DIR": f"{folder}/seed", "RUSTFLAGS": "-Awarnings"}
        for command in (["build"], ["test", "--no-run"]):
            subprocess.run(["cargo", *command, "-q", "-p", "spindle"], cwd=ROOT, env=seed, check=True)
        jobs = [pool.submit(noticed, i, bug, pathlib.Path(folder)) for i, bug in enumerate(BUGS)]
        results = [job.result() for job in jobs]
    sys.exit(0 if all(result.startswith("ok") for result in results) else 1)


main()
