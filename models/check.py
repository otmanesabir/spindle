#!/usr/bin/env python3
"""Checks every TLA+ model, then breaks each one in every way it knows and expects a complaint.

usage: check.py <tla2tools.jar> [model...] [--models-only]

A model is NAME.tla with NAME.cfg. A mutation changes one line between BEGIN ACTIONS and END ACTIONS,
which hold what Spindle does. What happens to it, such as being killed, belongs after END ACTIONS.
It has to violate a property or leave the state graph exactly as it was. Any other survivor must be
listed in NAME.survivors with the reason it is harmless.

Models of app/src/app.rs and app/src/port.rs are also compared with the program itself, step by step:
a test called explore_NAME walks through everything the real code can do.
"""

import concurrent.futures
import hashlib
import os
import pathlib
import re
import shutil
import signal
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
JAR_SHA256 = "b6cd3c359d6b9f5ee8af6699fb8e0e87606cbbff644954fbe79fd8f4b68da6f7"
LIMIT = 300
LABEL = r'^(-?\d+) \[label="((?:[^"\\]|\\.)*)"'
EXPLORED = [HERE.parent / "app/src" / name for name in ("explore.rs", "port.rs")]


def tlc(jar, folder, name, *options, workers="1"):
    command = ["java", "-XX:+UseSerialGC", "-XX:TieredStopAtLevel=1", "-Xshare:auto", "-Xmx1g", "-cp", jar, "tlc2.TLC", "-workers", workers,
               "-noGenerateSpecTE", "-metadir", folder / "states", *options, name]
    try:
        done = subprocess.run(command, cwd=folder, capture_output=True, text=True, timeout=LIMIT)
    except subprocess.TimeoutExpired:
        return -1, "took too long"
    output = done.stdout + done.stderr
    if done.returncode and re.search(r"IOException|No space left|quota exceeded|OutOfMemoryError", output):
        sys.exit(f"{folder.name} could not be checked:\n{output[-2000:]}")
    return done.returncode, output


def place(folder, name, text):
    folder.mkdir()
    for other in HERE.glob("*.tla"):
        shutil.copyfile(other, folder / other.name)
    (folder / f"{name}.tla").write_text(text)
    shutil.copyfile(HERE / f"{name}.cfg", folder / f"{name}.cfg")


def size(output):
    found = re.findall(r"^(\d+) states generated, (\d+) distinct states found, 0 states", output, re.M)
    return tuple(map(int, found[-1])) if found else (0, 0)


def check(jar, name, folder):
    """The model as written: no violation, and no action that never happens."""
    text = (HERE / f"{name}.tla").read_text()
    place(folder, name, text)
    code, output = tlc(jar, folder, name, "-coverage", "1", workers="4")
    problems = [] if code == 0 else [output.split("The coverage statistics")[0][-6000:]]
    return size(output), problems + [f"{action} never happens" for action in idle(output)]


def idle(output):
    """Actions that are never taken, which would make the properties hold for the wrong reason."""
    final = output.rsplit("The coverage statistics", 1)[-1]
    found = re.findall(r"^<(\w+) line [^>]*>: \d+:(\d+)", final, re.M)
    return [action for action, taken in found if taken == "0" and action != "Init"]


# Each entry turns a line into changed versions of itself.
def drop_condition(line):
    if re.match(r"\s*/\\ (?!IF )", line) and "'" not in line and "UNCHANGED" not in line:
        yield re.sub(r"/\\ .*", r"/\\ TRUE", line)


def negate_condition(line):
    found = re.match(r"(\s*/\\ )(?!IF )(.*)$", line)
    if found and balanced(found[2]) and "'" not in line and "UNCHANGED" not in line:
        yield f"{found[1]}~({found[2]})"


def forget_change(line):
    """Works on each part of a line that does several things."""
    parts = re.split(r"( /\\ | THEN | ELSE )", line)
    for i, part in enumerate(parts):
        found = re.match(r"(\s*(?:/\\|\\/|THEN|ELSE)? *(?:/\\ )?)(\w+)' (?:=|\\in) (.*)$", part)
        if found and balanced(found[3]):
            yield "".join(parts[:i] + [f"{found[1]}{found[2]}' = {found[2]}"] + parts[i + 1:])


def change_choice(line):
    found = re.match(r"(.*\bIF )(.*?)( THEN .*)?$", line)
    if found and "'" not in found[2] and balanced(found[2] + " "):
        for choice in ("TRUE", "FALSE", f"~({found[2]})"):
            yield found[1] + choice + (found[3] or "")


def swap(old, new, everywhere=True):
    def change(line):
        if not everywhere and ("'" in line or "UNCHANGED" in line):
            return
        for found in re.finditer(old, line):
            yield line[:found.start()] + new + line[found.end():]
    return change


def balanced(text):
    return all(text.count(a) == text.count(b) for a, b in ("()", "[]", "{}")) \
        and text.count("IF") == text.count("ELSE") and not text.rstrip().endswith(("=", "/\\", "\\/"))


MUTATIONS = {
    "drop condition": drop_condition,
    "negate condition": negate_condition,
    "forget change": forget_change,
    "change choice": change_choice,
    "true to false": swap(r"\bTRUE\b", "FALSE"),
    "false to true": swap(r"\bFALSE\b", "TRUE"),
    "equal to different": swap(r"(?<![:<>=/|'])(?<!' )=(?![>=])", "#"),
    "different to equal": swap(r"#", "="),
    "and to or": swap(r"(?<=\S )/\\(?= )", "\\/", False),
    "or to and": swap(r"(?<=\S )\\/(?= )", "/\\", False),
    "less to at most": swap(r"(?<= )<(?= )", "<="),
    "at least to more": swap(r"(?<= )>=(?= )", ">"),
    "add nothing": swap(r"\+ 1\b", "+ 0"),
    "take nothing": swap(r"- 1\b", "- 0"),
    "union to difference": swap(r"\\cup\b", "\\"),
    "difference to union": swap(r"(?<= )\\(?= )", r"\cup"),
}


def mutants(text):
    lines = text.splitlines()
    start = next(i for i, line in enumerate(lines) if "BEGIN ACTIONS" in line)
    end = next(i for i, line in enumerate(lines) if "END ACTIONS" in line)
    seen = {text}
    for number in range(start + 1, end):
        code, mark, comment = lines[number].partition("\\*")
        for kind, change in MUTATIONS.items():
            for changed in change(code.rstrip()):
                mutant = "\n".join(lines[:number] + [changed] + lines[number + 1:]) + "\n"
                if mutant not in seen:
                    seen.add(mutant)
                    yield number + 1, kind, code.strip(), changed.strip(), mutant


def graph(jar, folder, name):
    """A fingerprint of every state and step, to recognise mutations that change nothing."""
    code, output = tlc(jar, folder, name, "-dump", "dot,actionlabels", "graph.dot")
    if code:
        sys.exit(f"{folder.name} could not be compared:\n{output[-2000:]}")
    text = (folder / "graph.dot").read_text()
    labels = dict(re.findall(LABEL, text, re.M))
    steps = {(labels.get(a), labels.get(b)) for a, b in re.findall(r"^(-?\d+) -> (-?\d+)", text, re.M)
             if a != b}
    whole = sorted(labels.values()) + sorted(map(str, steps))
    return code, hashlib.sha256("\n".join(whole).encode()).hexdigest()


def steps(jar, folder, name):
    """Every step as (state before, event, effects, state after)."""
    tlc(jar, folder, name, "-dump", "dot,actionlabels", "graph.dot")
    text = (folder / "graph.dot").read_text()

    def read(label):
        pairs = re.findall(r"(\w+) = (.*?)(?:\\n|$)", label.replace('\\"', ""))
        state = {key: value.lower() for key, value in pairs}
        effects = ",".join(sorted(re.findall(r"[a-z][a-z ]*", state.pop("effects"))))
        event = state.pop("event")
        return " ".join(f"{k}={v}" for k, v in sorted(state.items())), event, effects

    nodes = {n: read(label) for n, label in re.findall(LABEL, text, re.M)}
    edges = re.findall(r"^(-?\d+) -> (-?\d+)", text, re.M)
    return {(nodes[a][0], nodes[b][1], nodes[b][2], nodes[b][0]) for a, b in edges}


def compare(jar, name, folder):
    """Whether the program takes exactly the steps of the model."""
    program = subprocess.run(
        ["cargo", "test", "-q", "-p", "spindle", f"explore_{name.lower()}", "--", "--nocapture",
         "--ignored"], cwd=HERE.parent, capture_output=True, text=True).stdout
    taken = {tuple(line[5:].split("|")) for line in program.splitlines() if line.startswith("step ")}
    known = steps(jar, folder, name)
    only = [("only the program", taken - known), ("only the model", known - taken)]
    return len(taken), [f"{who} does this: {' | '.join(step)}" for who, found in only
                        for step in sorted(found)[:6]]


def judge(jar, name, folder, original, mutant):
    try:
        return verdict(jar, name, folder, original, mutant)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def verdict(jar, name, folder, original, mutant):
    line, kind, before, after, text = mutant
    place(folder, name, text)
    code, output = tlc(jar, folder, name, "-coverage", "1")
    where = f"{name}:{line} {kind}: {before}  ==>  {after}"
    if code == -1:
        return "grew", where, "the state space no longer ends"
    if code != 0:
        broken = re.search(r"(?:Invariant|property|Property|Action property) (\w+)", output)
        reason = broken[1] if broken else "deadlock" if "Deadlock" in output else \
            "liveness" if re.search(r"Temporal propert(y|ies) .*violated", output) else "invalid"
        return ("invalid" if reason == "invalid" else "caught"), where, reason
    if idle(output):
        return "caught", where, f"{idle(output)[0]} never happens"
    if graph(jar, folder, name)[1] == original:
        return "same", where, ""
    known = HERE / f"{name}.survivors"
    listed = known.read_text() if known.exists() else ""
    return ("accepted" if f"{before}  ==>  {after}" in listed else "SURVIVED"), where, ""


def main():
    arguments = [a for a in sys.argv[1:] if not a.startswith("--")]
    jar = pathlib.Path(arguments[0]).resolve()
    if hashlib.sha256(jar.read_bytes()).hexdigest() != JAR_SHA256:
        sys.exit("this is not the expected tla2tools.jar")
    names = arguments[1:] or sorted(p.stem for p in HERE.glob("*.cfg"))
    failed = False
    # A run that is stopped clears up as well. The files of one model can take gigabytes.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("stopped"))
    root = pathlib.Path(tempfile.mkdtemp(prefix="spindle-models-"))
    pool = concurrent.futures.ThreadPoolExecutor(max(4, (os.cpu_count() or 8) * 3 // 4))
    try:
        for name in names:
            (generated, distinct), problems = check(jar, name, root / name)
            print(f"{name}: {distinct} states, {generated} steps, "
                  f"{'ok' if not problems else 'FAILED'}", flush=True)
            for problem in problems:
                failed = True
                print("  " + problem.replace("\n", "\n  "))
            if not problems and any(f"fn explore_{name.lower()}()" in path.read_text() for path in EXPLORED):
                count, problems = compare(jar, name, root / name)
                print(f"  the program takes the same {count} steps" if not problems else
                      "  the program differs:\n    " + "\n    ".join(problems), flush=True)
                failed |= bool(problems)
            if problems or "--models-only" in sys.argv:
                continue
            original = graph(jar, root / name, name)[1]
            text = (HERE / f"{name}.tla").read_text()
            jobs = [pool.submit(judge, jar, name, root / f"{name}-{i}", original, mutant)
                    for i, mutant in enumerate(mutants(text))]
            results = [job.result() for job in jobs]
            count = {}
            for verdict, where, reason in results:
                count[verdict] = count.get(verdict, 0) + 1
                if verdict == "SURVIVED" or "--all" in sys.argv:
                    print(f"  {verdict}  {where}  {reason}")
            failed |= "SURVIVED" in count
            print("  " + ", ".join(f"{v} {k}" for k, v in sorted(count.items())), flush=True)
    finally:
        pool.shutdown(cancel_futures=True)
        shutil.rmtree(root, ignore_errors=True)
    sys.exit(1 if failed else 0)


main()
