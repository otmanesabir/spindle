#!/usr/bin/env python3
"""Plants bugs, one at a time in a copy of the source, and checks that a test notices each one.

usage: planted.py [word...]    only the bugs that contain one of the words
"""

import concurrent.futures
import os
import pathlib
import shutil
import signal
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
BRIDGE = "bridge/src/lib.rs"
# file, original, bug, and what should notice: "unit" or the name of a scenario
BUGS = [
    ("app/src/app.rs", "if stopped || (output == Output::Nothing && self.sounding()) {", "if false && stopped {", "unit"),
    ("app/src/app.rs", "level <= EMPTY_BATTERY && self.sounding()", "false", "unit"),
    ("app/src/app.rs", "now.duration_since(at) >= QUIET_LIMIT", "false", "unit"),
    ("app/src/app.rs", "effects.push(Effect::Pairing(false));", "", "unit"),
    ("kindle/Sign in to Spotify.command", "return if ($value{state} // '') ne $state;", "", "the_mac_explains_what_went_wrong"),
    ("app/src/settings.rs", ".mode(0o600)", ".mode(0o644)", "unit"),
    ("app/src/install.rs", "if paths.version().is_some() {", "if true {", "unit"),
    ("app/src/http.rs", "size > MAX_BODY - body.len() as u64", "false", "unit"),
    ("app/src/run.rs", "    shared.changes.lock().unwrap().undo(|_| true);\n    let _ = std::fs::remove_file(&shared", "    let _ = std::fs::remove_file(&shared", "closing_puts_everything_back"),
    ("app/src/engine.rs", "starts.len() > MAX_RESTARTS", "false", "crashing_player_is_not_restarted_forever"),
    ("app/src/engine.rs", "end_with_us(&mut command);", "", "killed_spindle_leaves_nothing_behind"),
    ("app/src/audio.rs", "Some(sink) if sink.since.elapsed() >= LASTING => failures = 0,", "Some(_) => failures = 0,", "sound_system_fails"),
    ("app/src/kindle.rs", "is_some_and(|rules| {\n        !rules", "is_none_or(|rules| {\n        !rules", "killed_spindle_leaves_nothing_behind"),
    ("app/src/run.rs", "settings::erase(&file)?;", "", "first_start"),
    ("app/src/run.rs", "                    if !self.perform(effects) {\n                        return Ok(());\n                    }\n                    continue;", "                    let _ = self.perform(effects);\n                    continue;", "nobody_listens"),
    ("app/src/jpeg.rs", "                    0 => component.blocks", "                    0 | 1 => component.blocks", "unit"),
    ("app/src/control.rs", "            setsid();\n", "", "music_goes_on_while_reading"),
    ("app/src/main.rs", "    restore(folder)\n}\n\nfn main", "    Ok(())\n}\n\nfn main", "music_goes_on_while_reading"),
    # The same mistakes as in the models, made in the program.
    ("app/src/app.rs", " || (!self.visible && matches!(self.setup, Setup::Done | Setup::SignIn))", "", "unit"),
    ("app/src/app.rs", "if sounds && !self.active", "if false && !self.active", "unit"),
    ("app/src/app.rs", "self.playing_there = playback == Playback::Playing;", "", "unit"),
    ("app/src/spotify.rs", "            self.unsaved = true;\n", "", "unit"),
    ("app/src/app.rs", "self.setup == Setup::SignIn && !before && self.sounding()", "false && !before", "unit"),
    ("app/src/spotify.rs", "        if !http::reachable() {\n            return;\n        }\n", "", "a_code_waits_for_the_connection"),
    ("app/src/spotify.rs", "            Err(Failure::Expired) => return Err(self.ask_again()),\n            result => result?,", "            _ if self.refused => return Err(self.ask_again()),\n            result => result?,", "a_code_that_was_used_does_no_harm"),
    ("app/src/run.rs", "        spotify.finish_sign_in();\n", "", "the_installers_sign_in_is_used_first"),
    ("app/src/oauth.rs", "let erased = settings::erase(&path);\n    remove(drive, &[PAIR_NAME]);", "let erased = Ok(());", "the_installers_sign_in_waits_for_wifi"),
    ("app/src/oauth.rs", "whole && made.client == client", "whole", "unit"),
    ("app/src/oauth.rs", " && started.code.is_none()", "", "unit"),
    ("kindle/install.pl", "    return if ($value{state} // '') ne $state;\n", "", "only_spotifys_answer_counts"),
    ("kindle/install.pl", "    system('stty -icanon -echo < /dev/tty');\n", "", "installs_in_one_go"),
    ("kindle/install.pl", "    system('stty -icanon -echo < /dev/tty');\n", "    system('stty -echo < /dev/tty');\n", "a_wrong_key_is_noticed"),
    ("kindle/install.pl", "    show_typing();\n    system('rm'", "    system('rm'", "stopping_leaves_a_usable_terminal"),
    ("kindle/install.pl", "        if ($sum // '') ne $checksum;", "        if !$sum;", "a_download_is_checked"),
    ("kindle/install.pl", "    die \"The Kindle was disconnected too early.\\n\" if !present($drive);\n", "", "the_cable_may_come_out_at_any_step"),
    ("kindle/install.pl", "accounts\\.spotify\\.com/authorize", "[^/]+/authorize", "the_kindles_own_link_is_used"),
    ("kindle/install.pl", "    while ($seen->{missing}) {", "    while (0) {", "missing_space_is_named"),
    ("kindle/install.pl", "            last;\n        }\n        select(undef, undef, undef, 0.1);", "            last;\n        }\n        redo;", "a_browser_that_keeps_its_program_running"),
    ("app/src/run.rs", "        if !finish(&waiting) {", "        let done = finish(&waiting);\n        waiting.send(Event::Setup(Setup::Starting));\n        if !done {", "a_slow_sign_in_reaches_the_library"),
    ("app/src/run.rs", "        if !http::reachable() {\n            return Ok(Some(Setup::Unreachable));\n        }\n", "", "the_download_waits_for_wifi"),
    ("kindle/Sign in to Spotify.command", "        alarm 3;\n", "", "the_mac_explains_what_went_wrong"),
    ("app/src/audio.rs", "STUCK.as_millis() as i32", "-1", "stuck_sound_system"),
    ("app/src/audio.rs", "timed_out(&error) => {\n                sink = None;", "timed_out(&error) => {", "reading_costs_little"),
    ("app/src/engine.rs", "        let _ = child.kill();\n        child.wait().ok()?.code()", "        None", "unit"),
    ("app/src/engine.rs", "            if self.stopping.load(SeqCst) {\n                return Ok(());\n            }\n            *child", "            *child", "unit"),
    ("app/src/kindle.rs", "let mut child = end_with_us(&mut command)", "let mut child = command", "killed_spindle_leaves_nothing_behind"),
    (BRIDGE, "        return stream.context.refuse(ERR_INVALID);\n", "        if let Some(free) = free {\n            free(data.cast_mut());\n        }\n        return stream.context.refuse(ERR_INVALID);\n", "refused_write"),
    (BRIDGE, "        self.main.cancel(Arc::as_ptr(self) as usize, None);\n", "", "context_ends"),
    (BRIDGE, "            self.lock.lock();\n            self.run_next();\n            self.lock.unlock();\n", "            let event = self.events.lock().unwrap().pop_front();\n            self.lock.lock();\n            if let Some(event) = event {\n                (event.work)();\n                if let Some(operation) = event.operation {\n                    operation.0.store(OPERATION_DONE, SeqCst);\n                }\n            }\n            self.lock.unlock();\n", "context_ends"),
    (BRIDGE, "        if self.lock.unlock() && !self.events.lock().unwrap().is_empty() {", "        if self.lock.unlock() && false {", "asking"),
    (BRIDGE, "    // A caller that waits may still be in a callback.\n    main.lock.lock();\n    main.lock.unlock();\n", "", "stops_while_waiting"),
    (BRIDGE, "        if !self.lock.is_mine() {\n", "        {\n", "asking"),
    (BRIDGE, "            operation.0.store(OPERATION_CANCELLED, SeqCst);\n", "            let _ = operation;\n", "stream_ends"),
    (BRIDGE, "unsafe { Arc::from_raw(stream) }.unlink();", "drop(unsafe { Arc::from_raw(stream) });", "unref_ends"),
    (BRIDGE, "unsafe { Arc::from_raw(context) }.unlink();", "drop(unsafe { Arc::from_raw(context) });", "unref_ends"),
    (BRIDGE, "        sound.waiting.clear();\n", "", "pauses_and_flushes"),
    (BRIDGE, "        if empty && sound.playing && !sound.corked {", "        if empty && sound.playing && !sound.corked && sound.waiting.capacity() == 0 {", "runs_out_while_paused"),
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
    # Cargo looks for files outside the package in the original folder and would see no change.
    (copy / "app/src/oauth.rs").touch()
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
            return process.wait(90) != 0
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
            return True

    if test == "unit":
        if run(["cargo", "test", "-q", "-p", "spindle", "--no-run"]).returncode:
            return f"BROKEN  bug {number} does not compile"
        failed = fails(["cargo", "test", "-q", "-p", "spindle"])
    elif file == "kindle/install.pl":
        failed = fails(["python3", "kindle/test_install.py", test])
    elif file == BRIDGE:
        if run(["cargo", "build", "-q", "--release", "-p", "spindle-bridge"]).returncode:
            return f"BROKEN  bug {number} does not compile"
        failed = fails(["python3", "bridge/tests/run.py", str(ROOT / "target/check/client"),
                        str(copy / "target/release/libpulse.so"), test])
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
        jobs = [pool.submit(noticed, i, bug, pathlib.Path(folder)) for i, bug in enumerate(BUGS)
                if not sys.argv[1:] or any(word in " ".join(bug) for word in sys.argv[1:])]
        results = [job.result() for job in jobs]
    sys.exit(0 if all(result.startswith("ok") for result in results) else 1)


main()
