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
    ("app/src/panel.rs", " && !hidden(title)", "", "unit"),
    ("app/src/panel.rs", "if gone == window => None,", "if gone == window => continue,", "the_controls_go_with_the_panel"),
    ("app/src/panel.rs", "        screen.watch_title(window)?;\n", "", "the_controls_go_with_the_panel"),
    ("app/src/panel.rs", "screen.watch()?.into_iter()", "screen.watch()?.into_iter().take(0)", "controls_only_where_they_belong"),
    ("app/src/x11.rs", "32, 1).long(owner)", "32, 1).long(self.root)", "controls_below_the_kindles_panel"),
    ("app/src/x11.rs", "                .short(down)\n", "                .short(0)\n", "controls_below_the_kindles_panel"),
    ("app/src/x11.rs", "let _ = self.stream.shutdown(Shutdown::Both);", "", "the_controls_go_with_the_panel"),
    ("app/src/run.rs", "screen.hit(x, y - row.window.down)", "screen.hit(x, y)", "controls_below_the_kindles_panel"),
    ("app/src/run.rs", "(row.asked, row.screen) = (true, None)", "(row.asked, row.screen) = (false, None)", "controls_below_the_kindles_panel"),
    ("app/src/app.rs", "self.has_music() && self.model.player.elsewhere.is_none()", "self.has_music()", "unit"),
    ("app/src/app.rs", "matches!(self.setup, Setup::Done | Setup::SignIn) && self.model", "self.model", "no_controls_without_a_player"),
    ("app/src/x11.rs", "0 if short(&reply, 2) == self.sent => break None,", "0 if self.sent > 0 => break None,", "windows_vanish_all_the_time"),
    ("app/src/run.rs", "    runner.row = None;\n", "", "the_controls_go_before_the_cleaning_up"),
    ("app/src/ui.rs", ".find(|&height| height <= room)", ".next()", "unit"),
    ("app/src/update.rs", "match checksum(&archive)? == offer.checksum {", "match true {", "an_update_that_goes_wrong_changes_nothing"),
    ("app/src/update.rs", "newer.then_some(offer)", "Some(offer)", "an_update_that_goes_wrong_changes_nothing"),
    ("app/src/update.rs", "host == \"github.com\" ||", "true ||", "unit"),
    ("app/src/update.rs", "!self.package().exists()", "false", "unit"),
    ("app/src/http.rs", "hops > MOST_HOPS || !trusted(split(&next)?.0)", "hops > MOST_HOPS", "an_update_that_goes_wrong_changes_nothing"),
    ("app/src/run.rs", "let free = || !shared.computer.load(SeqCst);", "let free = || true;", "a_computer_comes_during_an_update"),
    ("app/src/run.rs", "control::tell_updated(asker);", "", "updates_over_wifi"),
    ("app/src/run.rs", "control::tell_updated(asker);", "{ control::tell_updated(asker); self.askers.clear(); }", "an_update_that_goes_wrong_changes_nothing"),
    ("app/src/run.rs", "self.app.model.updates = self.shared.places.update().allowed();", "", "updates_are_only_offered_to_who_wants_them"),
    ("app/src/ui.rs", "if model.updates {", "if true {", "unit"),
    ("app/src/control.rs", "if !started && !tidying() {", "if !started {", "opens_while_the_last_one_is_tidied_up_after"),
    ("app/src/update.rs", "numbers(&offer.version) > numbers", "numbers(&offer.version) >= numbers", "an_update_that_goes_wrong_changes_nothing"),
    ("app/src/update.rs", "match done.success() &&", "match true ||", "an_update_that_goes_wrong_changes_nothing"),
    ("app/src/run.rs", "if let Some(asker) = self.askers.last_mut() {", "for asker in &mut self.askers {", "updates_over_wifi"),
    ("app/src/app.rs", "Ok(()) if self.visible =>", "Ok(()) =>", "unit"),
    ("app/src/app.rs", "if self.model.view == View::Update(Update::Looking) {", "if true {", "unit"),
    ("app/src/ui.rs", "number.min(pages.saturating_sub(1))", "number", "unit"),
    ("app/src/app.rs", "        self.model.places.remember(&view);\n", "", "the_library_opens_where_it_was_left"),
    ("app/src/app.rs", "if !same && !kept {", "if !same {", "the_library_opens_where_it_was_left"),
    ("app/src/app.rs", "*uri == collection.uri && now", "now", "unit"),
    ("app/src/app.rs", "Setup::SignIn) && self.model.player.track.is_some()", "Setup::SignIn)", "unit"),
    ("app/src/buttons.rs", "value == PRESSED", "value != 0", "buttons_on_the_headphones"),
    ("app/src/buttons.rs", "            Ok(0) => return,\n            Ok(size) => size,", "            Ok(size) => size,", "looking_for_usb_c_headphones_costs_little"),
    ("app/src/run.rs", "if port::card().is_some() {", "if false {", "buttons_on_the_headphones"),
    ("app/src/app.rs", "now.duration_since(at) >= VOLUME_ANSWER", "true || now.duration_since(at) >= VOLUME_ANSWER", "unit"),
    ("app/src/app.rs", "(Some(need), Some(volume)) => Some(need.min(volume)),", "(Some(need), Some(_)) => Some(need),", "buttons_reach_the_player"),
    ("app/src/app.rs", "                player.volume_set = Some(now);\n", "", "unit"),
    ("app/src/app.rs", "if stopped || (output == Output::Nothing && self.sounding()) {", "if false && stopped {", "unit"),
    ("app/src/app.rs", "level <= EMPTY_BATTERY && self.sounding()", "false", "unit"),
    ("app/src/app.rs", "            Some(at) => now.duration_since(at) >= self.quiet_limit,", "            Some(_) => false,", "unit"),
    ("app/src/app.rs", "effects.push(Effect::Pairing(false));", "", "unit"),
    ("kindle/Sign in to Spotify.command", "return if ($value{state} // '') ne $state;", "", "the_mac_explains_what_went_wrong"),
    ("app/src/settings.rs", ".mode(0o600)", ".mode(0o644)", "unit"),
    ("app/src/install.rs", "Ok(()) if paths.version().is_some() =>", "Ok(()) =>", "unit"),
    ("app/src/http.rs", "size > MAX_BODY - body.len() as u64", "false", "unit"),
    ("app/src/run.rs", "    shared.changes.lock().unwrap().undo(|change| !change.is_port());\n    let port = port::finish();\n    let mut changes = shared.changes.lock().unwrap();\n    changes.undo(|change| port || !change.is_port());\n", "    let changes = shared.changes.lock().unwrap();\n", "closing_puts_everything_back"),
    ("app/src/engine.rs", "starts.len() > MAX_RESTARTS", "false", "crashing_player_is_not_restarted_forever"),
    ("app/src/engine.rs", "end_with_us(&mut command);", "", "killed_spindle_leaves_nothing_behind"),
    ("app/src/audio.rs", "Some(sink) if sink.since.elapsed() >= LASTING => failures = 0,", "Some(_) => failures = 0,", "sound_system_fails"),
    ("app/src/kindle.rs", "is_some_and(|rules| {\n        !rules", "is_none_or(|rules| {\n        !rules", "killed_spindle_leaves_nothing_behind"),
    ("app/src/run.rs", "settings::erase(&file)?;", "", "first_start"),
    ("app/src/app.rs", "Some(name.unwrap_or_default())", "Some(name.unwrap_or(\"another device\".into()))", "unit"),
    ("app/src/run.rs", "        let effects = self.app.tick(Instant::now());\n        self.perform(effects)\n", "        let effects = self.app.tick(Instant::now());\n        let _ = self.perform(effects);\n        true\n", "nobody_listens"),
    ("app/src/jpeg.rs", "                    0 => component.blocks", "                    0 | 1 => component.blocks", "unit"),
    ("app/src/control.rs", "            setsid();\n", "", "music_goes_on_while_reading"),
    ("app/src/main.rs", "    restore(folder)\n}\n\nfn main", "    Ok(())\n}\n\nfn main", "music_goes_on_while_reading"),
    ("app/src/port.rs", "        (Looking(..), Plug::Supply) => (Waiting, &[Act::LetGo]),", "        (Looking(_, early), Plug::Supply) => (Looking(0, early), &[]),", "a_computer_or_charger_gets_the_port"),
    ("app/src/port.rs", "let usual = || chip.supplied() || chip", "let usual = || chip", "a_computer_right_after_the_headphones"),
    ("app/src/port.rs", "    if !right_kernel() {\n        return true;\n    }\n    let Some(chip) = Chip::open() else { return false };\n    let back", "    let Some(chip) = Chip::open() else { return false };\n    let back", "another_kernel_is_never_touched"),
    ("app/src/port.rs", "self.switch.exists() && right_kernel()", "self.switch.exists()", "another_kernel_is_never_touched"),
    ("app/src/port.rs", "self.switch.exists() && right_kernel()", "right_kernel()", "turned_off_the_port_is_never_touched"),
    ("app/src/port.rs", "!right_kernel() || !genuine(add_on)", "!right_kernel()", "a_port_that_is_not_as_expected_is_left_alone"),
    ("app/src/port.rs", "        if value != Some(usual) {\n", "        if false {\n", "a_port_that_is_not_as_expected_is_left_alone"),
    ("app/src/port.rs", "chip.set(\"usb_swc\", \"10\")", "chip.set(\"usb_swc\", \"0b10\")", "usb_c_headphones_play"),
    ("app/src/port.rs", "self.changes.lock().unwrap().write_down(change).is_ok() && make()", "make() && self.changes.lock().unwrap().write_down(change).is_ok()", "killed_at_every_step_the_port_is_put_back"),
    ("app/src/port.rs", "    roles && limit && low_power && known", "    roles", "a_chip_that_stays_awake_is_reported"),
    ("app/src/port.rs", "| (Checking(..), Ask::Taken", "| (Checking(9, _), Ask::Taken", "unit"),
    ("app/src/audio.rs", "        if way() != bound {\n            return Err(io::ErrorKind::NotConnected.into());\n        }\n", "", "unit"),
    ("app/src/audio.rs", "io::ErrorKind::NotFound => start(newer_mixer(rate, channels)),", "", "newer_kindles_have_another_sound_program"),
    ("kindle/install.pl", "$seen{untried} || $seen{model} eq 'other'", "$seen{model} eq 'other'", "an_untried_kindle_needs_a_yes"),
    ("kindle/install.pl", "agreed('Install it anyway?') or leave('Nothing was changed.', 1);", "", "an_untried_kindle_needs_a_yes"),
    ("app/src/audio.rs", "let bound = *bound.get_or_insert_with(way);", "let bound = *bound.insert(way());", "usb_c_headphones_are_pulled_out"),
    ("app/src/app.rs", "                vec![Effect::Rest]\n", "                Vec::new()\n", "the_port_rests_while_the_kindle_sleeps"),
    ("app/src/run.rs", "        kindle::Event::Computer(true) => Some(Ask::Rest),\n", "        kindle::Event::Computer(true) => None,\n", "unit"),
    ("kindle/install.pl", "($seen{firmware} // '') ne $tried_firmware ? 'not possible'", "0 ? 'not possible'", "usb_c_headphones_are_a_choice"),
    ("kindle/install.pl", "    return erase($file) if $mine->{usb_c} ne 'on';\n", "", "usb_c_headphones_are_a_choice"),
    ("app/src/app.rs", "match self.setup == Setup::Computer {", "match false {", "unit"),
    ("app/src/run.rs", "        if shared.player.load(SeqCst) != player {\n            return Setup::Starting;\n        }\n", "", "computer_comes_during_setup"),
    ("app/src/run.rs", "                        let mut slot = shared.engine.lock().unwrap();\n                        if let Some(engine) = slot.take() {", "                        let engine = shared.engine.lock().unwrap().take();\n                        if let Some(engine) = engine {", "computer_leaves_at_once"),
    ("app/src/run.rs", "                if self.battery_due() {\n                    self.check_device();\n                }\n", "", "battery_runs_out_while_messages_come"),
    ("app/src/run.rs", " || started > Some(at)", "", "battery_runs_out"),
    ("app/src/kindle.rs", "                    if !ours.pause(pause) {", "                    if !ours.pause(pause) || true {", "listening_programs_end"),
    ("app/src/kindle.rs", "Command::new(program).args(arguments), patience)", "Command::new(program).args(arguments), patience * 100)", "a_tool_hangs"),
    ("app/src/kindle.rs", "        match there || change.make() {", "        match again || change.make() {", "bluetooth_is_switched_on_again"),
    ("app/src/app.rs", "            true => self.playing_since.max(self.heard),", "            true => None,", "a_player_hangs_while_playing"),
    ("app/src/audio.rs", "                quiet_since = Some(Instant::now());\n                let bound", "                quiet_since = None;\n                let bound", "sound_runs_dry"),
    ("app/src/run.rs", "self.askers.retain(control::waits);\n                self.askers.push(asker);", "self.askers.push(asker);", "many_taps_leave_nothing_open"),
    ("app/src/app.rs", "self.pairing_since = (self.setup == Setup::Pairing).then_some(now);", "self.pairing_since = None;", "nobody_pairs"),
    ("app/src/run.rs", "    install::tidy(paths);\n", "", "a_download_was_cut_short"),
    ("app/src/run.rs", "    let _ = settings::erase(&drive.join(\"setup.txt.new\"));\n", "", "a_download_was_cut_short"),
    ("app/src/report.rs", "log.len() > MAX_LOG", "false", "unit"),
    ("app/src/child.rs", "        if Instant::now() >= end {", "        if false && Instant::now() >= end {", "unit"),
    # The same mistakes as in the models, made in the program.
    ("app/src/app.rs", "self.hidden || (!self.visible && !working)", "self.hidden", "unit"),
    ("app/src/app.rs", "if sounds && !self.active", "if false && !self.active", "unit"),
    ("app/src/app.rs", "self.playing_there = playback == Playback::Playing;", "", "unit"),
    ("app/src/spotify.rs", "            self.unsaved = true;\n", "", "unit"),
    ("app/src/app.rs", "self.setup == Setup::SignIn && !before && self.sounding()", "false && !before", "unit"),
    ("app/src/spotify.rs", "        if !http::reachable() {\n            return;\n        }\n", "", "a_code_waits_for_the_connection"),
    ("app/src/spotify.rs", "            Err(Failure::Expired) => return Err(self.ask_again()),\n            result => result?,", "            _ if self.refused => return Err(self.ask_again()),\n            result => result?,", "a_code_that_was_used_does_no_harm"),
    ("app/src/run.rs", "        spotify.finish_sign_in();\n", "", "the_installers_sign_in_is_used_first"),
    ("app/src/oauth.rs", "let erased = settings::erase(&path);\n    remove(drive, &[PAIR_NAME]);", "let erased = Ok(());", "the_installers_sign_in_waits_for_wifi"),
    ("app/src/oauth.rs", "if made.client != account.client {", "if false {", "a_new_spotify_app_takes_over"),
    ("app/src/oauth.rs", "    if same_size && fs", "    if fs", "a_huge_file_on_the_drive_is_replaced"),
    ("app/src/run.rs", "                    if output == kindle::Output::Bluetooth {", "                    if false {", "usb_c_headphones_are_pulled_out"),
    ("app/src/http.rs", "while tls.is_handshaking() {", "while false {", "unit"),
    ("app/src/run.rs", "            if !shared.pairing.load(SeqCst) {", "            if false {", "a_port_that_does_not_close_is_tried_again"),
    ("app/src/run.rs", "    if port::left_turned() {", "    if false {", "an_add_on_that_loads_after_a_crash_is_removed"),
    ("app/src/main.rs", "    if turning && port::turns_late() {", "    if false {", "an_add_on_that_loads_after_a_crash_is_removed"),
    ("app/src/port.rs", "| (Waiting, Ask::Free) =>", "| (Resting | Waiting, Ask::Free) =>", "headphones_the_kindle_cannot_power"),
    ("app/src/port.rs", "        (Waiting, Ask::Rest) | (Checking", "        (Checking", "the_search_waits_for_other_headphones_and_chargers"),
    ("app/src/port.rs", "                if busy() {", "                if false {", "the_search_waits_for_other_headphones_and_chargers"),
    ("app/src/port.rs", "(Attached(_, early), Plug::Empty | Plug::Powered)", "(Attached(_, early), Plug::Empty)", "usb_c_headphones_are_pulled_out_at_once"),
    ("app/src/port.rs", "within(NOTICED, || !supplied());", "", "a_charger_right_after_the_headphones"),
    ("app/src/port.rs", "        (Attached(_, early), Plug::Empty | Plug::Powered) if early + 1 < EARLY", "        (Attached(_, early), Plug::Empty | Plug::Powered) if early + 1 < 99", "usb_c_headphones_with_a_loose_plug"),
    ("app/src/port.rs", "false if acts.contains(&Act::Look) && busy()", "false if false", "a_charger_right_after_the_headphones"),
    ("app/src/port.rs", "                Ok(Ask::Check) if idle => continue,\n", "", "turned_off_the_port_is_never_touched"),
    ("kindle/install.pl", "    same_kindle($mine);\n    my $client =", "    my $client =", "another_kindle_is_never_written_to"),
    ("kindle/install.pl", "    same_kindle($mine);\n    if (defined $mine->{verifier})", "    if (defined $mine->{verifier})", "another_kindle_is_never_written_to"),
    ("kindle/install.pl", "    same_kindle($mine);\n    erase(\"$drive/spindle/$_.new\")", "    erase(\"$drive/spindle/$_.new\")", "another_kindle_is_never_written_to"),
    ("kindle/install.pl", "    same_kindle($mine);\n    put(\"$drive/documents/Uninstall", "    put(\"$drive/documents/Uninstall", "another_kindle_is_never_written_to"),
    ("kindle/install.pl", "$mine->{another_app} ? () : kindles_link", "kindles_link", "the_app_behind_the_kindles_link_can_be_replaced"),
    ("kindle/install.pl", " && $mine->{choice} ne 'new key'", "", "a_new_key_can_be_entered"),
    ("kindle/install.pl", "                undef $asked;\n", "", "the_app_behind_the_kindles_link_can_be_replaced"),
    ("kindle/install.pl", "    return '' if -s _ > $longest_file;\n", "", "huge_files_on_the_drive_do_no_harm"),
    ("app/src/oauth.rs", " && started.code.is_none()", "", "unit"),
    ("kindle/install.pl", "    return if ($value{state} // '') ne $state;\n", "", "only_spotifys_answer_counts"),
    ("kindle/install.pl", "    system('stty -icanon -echo < /dev/tty');\n", "", "installs_in_one_go"),
    ("kindle/install.pl", "    system('stty -icanon -echo < /dev/tty');\n", "    system('stty -echo < /dev/tty');\n", "a_wrong_key_is_noticed"),
    ("kindle/install.pl", "    show_typing();\n    system('rm'", "    system('rm'", "stopping_leaves_a_usable_terminal"),
    ("kindle/install.pl", "        if ($sum // '') ne $checksum;", "        if !$sum;", "a_download_is_checked"),
    ("kindle/install.pl", "    die \"The Kindle was disconnected too early.\\n\" if !present($drive);\n", "", "the_cable_may_come_out_at_any_step"),
    ("kindle/install.pl", "        push @visitors, [$visitor, ''];\n", "        sysread($visitor, my $text, 1024);\n        push @visitors, [$visitor, $text // ''];\n", "silent_visitors_do_not_hold_up_the_sign_in"),
    ("kindle/install.pl", ", 1) if -l $at;", ", 1) if 0;", "links_on_the_drive_are_not_followed"),
    ("kindle/install.pl", "    unlink $new;\n    my $done = sysopen(my $out, $new, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0600);", "    my $done = open(my $out, '>', $new);", "links_on_the_drive_are_not_followed"),
    ("kindle/install.pl", "        return if exists $given{$name};\n", "", "the_kindles_own_link_is_used"),
    ("kindle/install.pl", " || keys %given != 7;", ";", "the_kindles_own_link_is_used"),
    ("kindle/install.pl", "        scope => escaped($scopes), redirect_uri", "        redirect_uri", "the_kindles_own_link_is_used"),
    ("kindle/install.pl", "    return remove_from($drive, $mine) if $mine->{choice} eq 'remove';\n", "", "removing_is_prepared"),
    ("kindle/install.pl", "write_setup($folder, $mine) if defined $mine->{key};", "write_setup($folder, $mine);", "signing_in_again"),
    ("kindle/install.pl", "$typed eq '3' && $seen->{usb_c} ne 'not possible'", "$typed eq '3'", "usb_c_headphones_are_a_choice"),
    ("kindle/install.pl", "accounts\\.spotify\\.com/authorize", "[^/]+/authorize", "the_kindles_own_link_is_used"),
    ("kindle/install.pl", "    while ($seen->{missing}) {", "    while (0) {", "missing_space_is_named"),
    ("kindle/install.pl", "            last;\n        }\n        select(undef, undef, undef, 0.1);", "            last;\n        }\n        redo;", "a_browser_that_keeps_its_program_running"),
    ("app/src/run.rs", "        if !finish(&waiting) {", "        let done = finish(&waiting);\n        waiting.send(Event::Setup(Setup::Starting));\n        if !done {", "a_slow_sign_in_reaches_the_library"),
    ("app/src/run.rs", "        if !http::reachable() {\n            return Ok(Some(Setup::Unreachable));\n        }\n", "", "the_download_waits_for_wifi"),
    ("kindle/Sign in to Spotify.command", "        push @visitors, [$visitor, ''];\n", "        my $text = '';\n        sysread($visitor, $text, 1024);\n        return ($visitor, $text =~ /^(.*?)\\r\\n/ ? $1 : '');\n", "the_mac_explains_what_went_wrong"),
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
