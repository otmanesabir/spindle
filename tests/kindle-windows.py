#!/usr/bin/env python3
"""Runs Spindle under the Kindle's own window manager, to check its controls below the panel.

usage: kindle-windows.py <spindle program> <unpacked firmware>
The window manager runs in an emulated processor. Calls to the Kindle's hardware are written down.
"""

import concurrent.futures
import pathlib
import re
import signal
import subprocess
import sys
import time
import traceback

ROOT = pathlib.Path(__file__).resolve().parent.parent
FIRMWARE = pathlib.Path(sys.argv.pop(2)).resolve()
sys.path.insert(0, str(ROOT / "app/tests/kindle"))
from run import SCALE, SIZE, Kindle, Sheet, playing, rows, wait  # noqa: E402

RECORD = """
module(..., package.seeall)
local out = io.open(os.getenv("CALLS"), "a")
out:setvbuf("line")
function call(name, ...)
    local words = {name}
    for i = 1, select("#", ...) do words[i + 1] = tostring((select(i, ...))) end
    out:write(table.concat(words, " ") .. "\\n")
end
function anything(prefix)
    return setmetatable({}, {__index = function(_, key)
        return function(...) call(prefix .. key, ...) return 0 end
    end})
end
"""
STAND_INS = {
    "record": RECORD,
    "liblab126IGL": """
local record = require("record")
local names = setmetatable({}, {__index = function(_, key) return key end})
local function bits(a, b, keep)
    local result, place = 0, 1
    a, b = tonumber(a) or 0, tonumber(b) or 0
    while a > 0 or b > 0 do
        if keep(a % 2 + b % 2) then result = result + place end
        a, b, place = math.floor(a / 2), math.floor(b / 2), place * 2
    end
    return result
end
ligl = record.anything("screen.")
ligl.FLASH_MODE, ligl.FAST_MODE, ligl.ROTATION, ligl.SENSITIVITY_MODE = names, names, names, names
ligl.bitwiseAnd = function(a, b) return bits(a, b, function(n) return n == 2 end) end
ligl.bitwiseOr = function(a, b) return bits(a, b, function(n) return n > 0 end) end
ligl.init = function() return {} end
""",
    "liblipclua": """
local service = {}
function service:register_string_property(name) return {value = "", name = name} end
function service:register_int_property(name) return {value = 0, name = name} end
function service:get_string_property() end
function service:get_int_property() return 0 end
function service:set_string_property() end
function service:set_int_property() end
function service:send_event() end
function service:subscribe() return 0 end
lipc = {init = function() return service end, set_error_handler = function() end}
""",
    "llog": 'llog = require("record").anything("log.")',
    "metrics": 'metrics = require("record").anything("metrics.")',
    "devcap": """
devcap = setmetatable({}, {__index = function() return function() end end})
""",
}


class Windows:
    """The Kindle's window manager on the screen of a stand-in Kindle."""

    def __init__(self, kindle):
        folder = kindle.root / "windows"
        folder.mkdir()
        self.calls = folder / "calls"
        for name, text in STAND_INS.items():
            (folder / f"{name}.lua").write_text(text)
        feature = kindle.root / "bin/devcap-get-feature"
        feature.write_text('#!/bin/sh\ncase "$*" in *dpi*) echo 300 ;; *) echo 0 ;; esac\n')
        feature.chmod(0o755)
        rules, shared = FIRMWARE / "etc/xdg/awesome", FIRMWARE / "usr/share/awesome/lib"
        library = FIRMWARE / "usr/lib/lua"
        paths = [folder, rules, shared, library]
        lua = ";".join([f"{path}/?.lua" for path in paths] + [f"{shared}/?/init.lua"])
        environment = {**kindle.environment, "CALLS": str(self.calls), "HOME": str(folder)}
        environment.pop("DBUS_SESSION_BUS_ADDRESS", None)
        self.errors = folder / "errors"
        self.process = subprocess.Popen(
            ["qemu-arm", "-L", FIRMWARE, "-E", f"LUA_PATH={lua}",
             "-E", f"LUA_CPATH={library}/?.so", FIRMWARE / "usr/bin/awesome", "-c", rules / "rc.lua"],
            env=environment, stdout=subprocess.DEVNULL, stderr=open(self.errors, "w"),
        )
        wait(lambda: "onawesomeready" in self.text(), "the window manager to start", 30)

    def text(self):
        return self.calls.read_text() if self.calls.exists() else ""

    def clear(self):
        """The area that is not covered in grey, or nothing if there is no grey."""
        calls = re.findall(r"^screen\.apply_halftone table: \S+ \S+(.*)\n", self.text(), re.M)
        return calls and tuple(int(float(number)) for number in calls[-1].split())


    def refreshes(self, area, what, since):
        """Paper keeps what it shows until the window manager says that an area has changed."""
        x, y, width, height = area
        found = lambda: any(
            left <= x and top <= y and left + wide >= x + width and top + high >= y + height
            for left, top, wide, high in (map(int, update) for update in re.findall(
                r"^screen\.display_damage_notify table: \S+ (\d+) (\d+) (\d+) (\d+)\n",
                self.text()[since:], re.M))
        )
        wait(found, f"the screen to be refreshed after {what}")
        full = [line for line in self.text()[since:].splitlines() if "FULL" in line]
        assert not full, f"the screen flashed after {what}: {full}"


def check(kindle, windows, modality):
    playing(kindle)
    book = Sheet(kindle, title="L:A_N:application_PC:N_ID:book", area=(0, 0, *SIZE))
    time.sleep(1)
    since = len(windows.text())
    sheet = Sheet(kindle, title=f"L:D_N:quick_ID:system_LB:ON_FS:S_FH:S{modality}")
    wait(lambda: rows(kindle), "the controls")
    row = round(268 * SCALE)
    clear = (0, 0, SIZE[0], sheet.height + row)
    wait(lambda: windows.clear() == clear, "the panel and the controls to be clear of the grey")
    [(_, place, owner)] = rows(kindle)
    assert place == clear and owner == sheet.window
    controls = (0, sheet.height, SIZE[0], row)
    windows.refreshes(controls, "the controls came", since)

    before = len(kindle.commands())
    for tap, command in (((1139, 1404), "skip_next"), ((618, 1538), "set_volume"),
                         ((1139, 1404), "skip_next")):
        since = len(windows.text())
        kindle.tap(tap)
        before += 1
        wait(lambda: len(kindle.commands()) == before, f"{command} after a tap")
        assert kindle.commands()[-1] == command
        around = (round(tap[0] * SCALE) - 20, round(tap[1] * SCALE) - 20, 40, 40)
        windows.refreshes(around, f"{command}", since)
    assert not sheet.said and sheet.process.poll() is None, "the panel noticed the controls"
    kindle.tap((600, 700))
    wait(lambda: sheet.said, "a tap on the panel")
    kindle.screenshot(f"windows{modality.replace(':', '-')}")

    since = len(windows.text())
    # The strip of the book that still shows below the controls.
    kindle.tap((600, 1630))
    time.sleep(1)
    closes = "dismissible" in modality
    assert (sheet.process.poll() is not None) == closes, "a tap outside did something else"
    if modality:
        assert not book.said, "the book was tapped behind the panel"
    if not closes:
        sheet.tell("title L:D_N:quick_ID:system_LB:ON_HIDE:true")
    wait(lambda: not rows(kindle), "the controls to go")
    wait(lambda: windows.clear() == (), "the grey to go")
    windows.refreshes(controls, "the controls went", since)

    second = Sheet(kindle, title=f"L:D_N:quick_ID:system_LB:ON_FS:S_FH:S{modality}")
    wait(lambda: rows(kindle) and windows.clear() == clear, "the controls again")
    since = len(windows.text())
    kindle.stop(signal.SIGKILL)
    wait(lambda: windows.clear() == (0, 0, SIZE[0], second.height), "the panel to be as before")
    windows.refreshes(controls, "Spindle was killed", since)
    assert second.process.poll() is None, "the panel closed with Spindle"
    assert windows.process.poll() is None, "the window manager ended"
    failed = [line for line in windows.text().splitlines() if "Exception" in line]
    assert not failed, failed
    second.end()
    book.end()


def passes(modality):
    name = modality.strip("_") or "no modality"
    kindle = Kindle()
    windows = None
    try:
        windows = Windows(kindle)
        check(kindle, windows, modality)
        print(f"ok    a panel with {name}", flush=True)
        return True
    except Exception:
        print(f"FAIL  a panel with {name}, files in {kindle.root}\n{traceback.format_exc()}", flush=True)
        kindle.screenshot(f"failed-windows-{name.replace(':', '-')}")
        return False
    finally:
        # Every window ends with the screen.
        kindle.close()
        if windows:
            windows.process.kill()
            windows.process.wait()


with concurrent.futures.ThreadPoolExecutor() as pool:
    results = list(pool.map(passes, ("_M:dismissible", "_M:dismissible_PALMR:true", "_M:true", "")))
sys.exit(0 if all(results) else 1)
