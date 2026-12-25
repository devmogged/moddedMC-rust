"""Opt-in, player-free recovery of a manually triggered and later settled transfer."""
import re


def only(lines, predicate, description):
    matches = [line for line in lines if predicate(line)]
    if len(matches) != 1:
        raise ValueError(f"expected one {description}")
    return matches[0]


def offline_guard(lines, marker):
    if not isinstance(marker, str) or not re.fullmatch(r"[a-z][a-z0-9-]{0,62}", marker):
        raise ValueError("expected a simple observation marker")
    pattern = re.compile(rf"await-cmd ([0-9]+) {marker} && execute (if loaded .+) run say {marker}")
    line = only(lines, pattern.fullmatch, f"loaded-world observation for {marker}")
    timeout, conditions = pattern.fullmatch(line).groups()
    if not 1 <= int(timeout) <= 120 or " run " in conditions or "@a" in conditions:
        raise ValueError("expected a bounded loaded-world observation, independent of any player")
    return line.replace(" && execute ", " && execute unless entity @a ", 1), conditions


def unattended(row, opts, package):
    required = {"ticks", "before_marker", "settled_marker", "observer", "reconnect_at"}
    if not isinstance(opts, dict) or opts.keys() != required:
        raise ValueError("invalid unattended observation settings")
    ticks, observer, reconnect = (opts[key] for key in ("ticks", "observer", "reconnect_at"))
    if type(ticks) is not int or not 1 <= ticks <= 1200:
        raise ValueError("expected 1 through 1200 simulated recovery ticks")
    if not isinstance(observer, str) or not re.fullmatch(r"[A-Za-z0-9_]{1,16}", observer):
        raise ValueError("expected one named observer")
    def clean(name):
        return [line.strip() for line in row[name].splitlines()
                if line.strip() and not line.lstrip().startswith("#")]

    ready, before_state = offline_guard(clean("before"), opts["before_marker"])
    settled = clean("settled")
    outcome, after_state = offline_guard(settled, opts["settled_marker"])
    if before_state == after_state or opts["before_marker"] == opts["settled_marker"]:
        raise ValueError("expected distinct observations before and after the unattended transfer")
    load = only(settled, lambda s: re.fullmatch(r"cmd forceload add(?: -?[0-9]{1,8}){4}", s), "load area")
    x, z, xx, zz = map(int, load.split()[3:])
    if max(map(abs, (x, z, xx, zz))) > 30_000_000 or (abs(xx//16-x//16)+1)*(abs(zz//16-z//16)+1) > 16:
        raise ValueError("unattended recovery requires at most sixteen loaded chunks")
    extra = [s for s in settled if s != load and s != outcome.replace("unless entity @a ", "", 1)]
    if any(not re.fullmatch(r"await-cmd (?:[1-9]|[1-9][0-9]|1[01][0-9]|120) .+ && data get (?:entity|block) [^\r\n]+", s)
           for s in extra):
        raise ValueError("settled observations may only read existing block or entity data")
    success = clean("success")
    if not isinstance(reconnect, str) or not reconnect.startswith("bot cmd "):
        raise ValueError("expected an existing command for the reconnecting observer")
    tail = success[success.index(only(success, lambda s: s == reconnect, "observer reconnect point")):]
    if not any(s.startswith("bot expect ") for s in tail) or tail[-1] != "bot quit":
        raise ValueError("reconnecting observer must verify a result and leave")
    return [package, "start", row["prepare"].strip(), "cmd save-all flush", "await 30 Saved the game", "stop", "",
            "start-crash host_before_transfer_commit", row["trigger"].strip(), "await-crash",
            "expect injected process termination at host_before_transfer_commit", "", "start frozen", load, ready,
            "cmd tick unfreeze", f"cmd tick sprint {ticks}t", "await 20 The game is sprinting",
            r"await-cmd 90 ^Target tick rate: [0-9.]+ per second\.$ && tick query", outcome, *extra,
            "cmd save-all flush", "await 60 Saved the game", "stop", "start", load, outcome, *extra,
            f"botstart {observer}", rf"await 45 \[bot\] joined as {observer}", "bot physics manual",
            r"await 10 \[bot\] did: physics manual", *tail,
            r"reject-log (?i)panicked|failed to commit|failed.*recovery|malformed durable world-drop|\[bot\] error:|That position is not loaded",
            "stop"]
