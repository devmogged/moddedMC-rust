"""Local checklist evidence and ranked search leads for a port. Never authorize a check."""

from collections import Counter
from hashlib import sha256
from importlib import import_module
import os
from pathlib import Path
import re

import port_actions
from port_jar import decode, identifier, safe_path

ROOT = Path(__file__).resolve().parents[1]
LINK = re.compile(r"\]\(\.\./tests/(scenarios|client)/([a-z0-9_/-]+)\.txt(?:#[^)]*)?\)")
FUNCTION = re.compile(r"(?m)^[ \t]*(?P<public>pub(?:\([^)\n]+\))?\s+)?(?:async\s+|unsafe\s+|const\s+)*fn\s+(\w+)")
CALL = re.compile(r"(?:\.|::)([a-z_]\w*)\s*(?:::<[^;(){}]*>)?\(")
REQUIRE = re.compile(r"\blet\s+(?:Ok\(|Some\()?(?:mut\s+)?(\w+)\)?\s*=\s*(?:moddedmc_api::)?(\w+)::(require\w*)\(")
FACTORY = re.compile(r"\bfn\s+(require\w*)\(\s*\)\s*->\s*(?:Result|Option)<(\w+)")
IMPL = re.compile(r"(?m)^impl(?:<[^>\n]+>)?\s+(\w+)(?:<[^>\n]+>)?\s*\{|^}")
WORDS = re.compile(r"[A-Z]+(?=[A-Z][a-z]|\b)|[A-Z]?[a-z]+|[A-Z]+|[0-9]+")
COMMON = set("the an is of or on to in up at as be by how it no if and has use for with one are all into from its "
             "that this their when only still need needs under over about each other after then can must does not "
             "without while through exact real release released original native stock "
             "java case item block mod player server client".split())


def words(text):
    return [word.lower() for word in WORDS.findall(text) if len(word) > 1]


def focus(text):
    tokens = words(text)
    selected = [t for t in tokens if t not in COMMON] or tokens
    # Opening nouns usually identify the object. Later words describe the action or refusal.
    return Counter({name: 1 + (i < 6) + 2 * (i < 2) for i, name in enumerate(dict.fromkeys(selected[:32]))})


def score(tokens, text):
    return sum(tokens.get(t, 0) for t in set(words(text)))


def port_info(name):
    ports = import_module("port-progress").PORTS
    matches = [(heading, crate, mod) for heading, _, _, mod, crate in ports
               if name in (heading, crate, mod)]
    if len(matches) > 1:
        raise ValueError("use a specific mod ID: " + ", ".join(row[2] for row in matches))
    heading, crate, mod = matches[0] if matches else (name, name, name)
    if not crate or not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", crate) or not identifier(crate):
        raise ValueError("expected a local port crate or mod ID")
    port = safe_path(ROOT / "mods" / crate, directory=True)
    if not port.is_dir() or not safe_path(port / "Cargo.toml").is_file():
        raise ValueError(f"no local port mods/{crate}. Use port_batch.py JAR --plan for a new port")
    return heading, port, mod


def checklist(heading):
    rows = []
    for (section, label), items in port_actions.mechanics(notes=True).items():
        if section != heading:
            continue
        for item in items:
            key = sha256((heading + "\n" + label).encode()).hexdigest()[:12]
            item["key"] = "@" + key
            rows.append(item)
    return sorted(rows, key=lambda row: row["line"])


def select(rows, query):
    if query.startswith("@"):
        hits = [r for r in rows if r["key"] == query]
        if len(hits) != 1:
            raise ValueError("stale or ambiguous mechanic key. Run next again")
        return hits
    terms = set(words(query))
    if query and not terms:
        raise ValueError("use a descriptive topic or a mechanic key from next")
    return [r for r in rows if terms.issubset(words(r["label"]))]


def short(row):
    return dict(key=row["key"], line=row["line"], checked=row["checked"], label=row["label"][:320])


def local_links(port, rows):
    """Keep authored links separate from filename matches, including missing fixtures."""
    actions, stale = port_actions.bindings(port)
    sources = {}
    handlers, rust = [], set()
    for row in rows:
        for kind, name in LINK.findall("\n".join([row["label"], *row.get("notes", [])])):
            pattern = port_actions.CLIENT_SCENARIO if kind == "client" else port_actions.SCENARIO
            if pattern.fullmatch(name):
                sources.setdefault((kind, name), "checklist")
        for handler, action in actions.items():
            mechanic = action.get("mechanic")
            if not isinstance(mechanic, dict) or mechanic["line"] != row["line"]:
                continue
            handlers.append(handler)
            if "rust" in action:
                rust.add(action["rust"])
            for kind in ("scenarios", "client"):
                for name in action.get(kind, []):
                    sources[kind, name] = "hook-checks"
    return sources, handlers, rust, stale


def mechanic_links(heading, port, topic):
    rows = select(checklist(heading), topic)
    if len(rows) != 1:
        raise ValueError(f"expected one checklist row, found {len(rows)}. Use a quoted @key from next")
    links, _, _, _ = local_links(port, rows)
    return rows[0], links


def standalone_bot_verbs(source):
    """Read only the current outer Bot dispatch's literal names, never its argument grammar.

    This deliberately recognizes the existing rustfmt-shaped match, not arbitrary
    Rust. If that dispatch moves or becomes another form, fail closed rather than
    silently accepting unknown commands or maintaining a second list.
    """
    header = "        let result = match verb {\n"
    footer = '            _ => Err(format!("unknown step: {line}")),\n        };\n'
    error = "current Bot standalone dispatch source shape changed; cannot verify names"
    if source.count(header) != 1 or source.count(footer) != 1:
        raise ValueError(error)
    start, stop = source.index(header) + len(header), source.index(footer)
    if not start < stop:
        raise ValueError(error)
    literal = r'"[a-z][a-z0-9-]{0,63}"'
    pattern = re.compile(rf'(?:\|\s*)?{literal}(?:\s*\|\s*{literal})*')
    names, pending = set(), False
    for raw in source[start:stop].splitlines():
        row = raw.strip()
        if not row or row.startswith("//"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        if indent < 12:
            raise ValueError(error)
        if indent == 12:
            if row.startswith(('"', "|")):
                if row.startswith("|") != pending:
                    raise ValueError(error)
                matched = pattern.match(row)
                if matched is None:
                    raise ValueError(error)
                tail = row[matched.end():].strip()
                if tail and not tail.startswith(("if ", "=>")):
                    raise ValueError(error)
                names.update(value[1:-1] for value in re.findall(literal, matched.group()))
                pending = "=>" not in tail
            elif pending or row not in {"{", "}", "},", ")", "),"}:
                raise ValueError(error)
        elif pending:
            # Only a multiline guard or its terminating arrow may precede
            # the next top-level body. Do not extract strings from its tests.
            if indent <= 12 or not row.startswith(("if ", "|| ", "&& ", "=>")):
                raise ValueError(error)
            if "=>" in row:
                pending = False
    if pending or not names:
        raise ValueError(error)
    return frozenset(names)


def native_inputs(name, packages, *, fast=False):
    """Preview only the inputs. Native preparation will verify all blobs against Git."""
    import fast_scenario
    import native_batch

    files = {}
    total = 0
    bot_verbs = None

    def stage(*paths):
        nonlocal total, bot_verbs
        for path in paths:
            if path in files:
                continue
            if not native_batch.allowed(path):
                raise ValueError(f"invalid capsule path {path}")
            file = safe_path(ROOT / path)
            size = file.stat().st_size
            total += size
            if size > 8 << 20 or total > 32 << 20:
                raise ValueError(f"oversized capsule fixture {path}")
            raw = file.read_bytes()
            if b"\0" in raw:
                raise ValueError(f"expected text fixture {path}")
            encoding = "ascii" if path.endswith(".nbt.hex") else "utf-8-sig"
            files[path] = raw.decode(encoding).splitlines()
            if path.startswith(("tests/scenarios/", "tests/fixtures/scenario-steps/")):
                for number, line in enumerate(files[path], 1):
                    parts = line.split(None, 2)
                    if not parts or parts[0].lower() != "bot":
                        continue
                    if bot_verbs is None:
                        dispatch = safe_path(ROOT / "engine/moddedmc-bot/src/main.rs")
                        if not dispatch.is_file():
                            raise ValueError("current Bot dispatch source is missing")
                        with dispatch.open("rb") as source:
                            data = source.read((1 << 20) + 1)
                        if len(data) > 1 << 20 or b"\0" in data:
                            raise ValueError("current Bot dispatch source is oversized or not text")
                        bot_verbs = standalone_bot_verbs(data.decode("utf-8").replace("\r\n", "\n"))
                    if len(parts) < 2 or parts[1] not in bot_verbs:
                        verb = parts[1] if len(parts) >= 2 else ""
                        raise ValueError(f"{path}:{number}: unknown standalone bot verb {verb!r} "
                                         "(current Bot dispatch; arguments are not checked)")

    def datapack_members(relative):
        _, members = fast_scenario.strict_datapack_members(ROOT, relative)
        return [p.relative_to(ROOT).as_posix() for p in members]

    stage(f"tests/scenarios/{name}.txt")
    native_batch.inspect_inputs([dict(name=name)], packages, files.__getitem__, stage,
                                profile="importer", infer_seeds=True,
                                datapack_members=datapack_members if fast else None)


def fixture(kind, name, source):
    import fast_scenario
    import importer_cohort
    import port_checks

    file = safe_path(ROOT / "tests" / kind / (name + ".txt"))
    result = dict(name=name, source=source, exists=file.is_file())
    if not result["exists"]:
        return result
    if kind == "client":
        try:
            lines = file.read_text(encoding="utf-8-sig").splitlines()
            result["stock_mode"] = importer_cohort.stock_warm_admission(file, lines=lines)
            declared, inputs = importer_cohort.stock_fixture_sources(ROOT, file, lines=lines)
            if declared:
                result["declared_packages"] = sorted(declared)
            for relative in inputs:
                dep = safe_path(ROOT / relative)
                if not dep.is_file() or dep.stat().st_size > 64 << 20:
                    raise ValueError(f"missing or oversized stock fixture input {relative}")
        except (OSError, ValueError) as error:
            result["kit_issue"] = str(error)[:800]
        return result
    try:
        steps, settings = fast_scenario.read_strict_scenario(file)
    except (ValueError, OSError) as error:
        result["v3_issue"] = str(error)[:200]
        if not isinstance(error, fast_scenario.OtherProfile):
            return result
        if error.directive == "datapack":
            result.update(runner="scenario.ps1", standalone="Review the datapack directories outside a cohort.")
        else:
            result["runner"] = "pwsh-v2"
        steps = [line.strip() for line in file.read_text(encoding="utf-8-sig").splitlines() if line.strip()]
        settings = fast_scenario.authored_settings(file)
    else:
        result["runner"] = "python-v3"
        result["v3_syntax"] = "accepted"
    result["boots"] = sum(line.split()[0] in {"start", "start-crash", "recover-crash"} for line in steps)
    if "seed" in settings:
        result["seed"] = settings["seed"]
    if not any(line.split()[0] == "mods" for line in steps):
        result.update(runner="scenario.ps1", standalone="Supply a reviewed kit or declare exact packages before boot.",
                      needs_kit=True)
        return result
    try:
        packages = result["declared_packages"] = sorted(f"{p}.mmc" for p in port_checks.packages(file))
        if "standalone" not in result:
            native_inputs(name, packages, fast=result["runner"] == "python-v3")
    except (OSError, ValueError) as error:
        result["kit_issue"] = str(error)[:240]
    return result


def checks(tokens, port, mod, sources, limit):
    tests = {}
    for kind in ("scenarios", "client"):
        folder = safe_path(ROOT / "tests" / kind, directory=True)
        selected = {name: reason for (group, name), reason in sources.items() if group == kind}
        linked = len(selected)
        if len(selected) < limit:
            # A filename is only a search lead. Never use it to enroll a scenario in a gate.
            prefixes = tuple(prefix + sep for prefix in (mod, port.name) for sep in "-/_")
            pattern = port_actions.CLIENT_SCENARIO if kind == "client" else port_actions.SCENARIO
            names = []
            for parent, dirs, files in os.walk(folder):
                if kind == "scenarios":
                    dirs.clear()
                elif parent == str(folder):
                    dirs[:] = [d for d in dirs if (d + "/").startswith(prefixes)]
                relative = Path(parent).relative_to(folder).as_posix()
                base = "" if relative == "." else relative + "/"
                for file in files:
                    if not file.endswith(".txt") or not (base + file).startswith(prefixes):
                        continue
                    name = base + file[:-4]
                    if name not in selected and pattern.fullmatch(name) and (value := score(tokens, file[:-4])):
                        names.append((-value, name))
            for _, name in sorted(names)[:limit - len(selected)]:
                selected[name] = "filename"
        results = []
        for name, source in sorted(selected.items(), key=lambda pair: (
                pair[1] == "filename", -score(tokens, pair[0])))[:limit]:
            results.append(fixture(kind, name, source))
        tests[kind] = dict(linked=linked, matches=results)
    return tests


def rust_files(folder, generated):
    if not safe_path(folder, directory=True).is_dir():
        return
    budget = 48 << 20
    for path in sorted(folder.rglob("*.rs")):
        if path.relative_to(folder.parent).as_posix() in generated:
            continue
        size = safe_path(path).stat().st_size
        budget -= size
        if size > 4 << 20 or budget < 0:
            raise ValueError(f"Rust search input exceeds the size bound at {path.name}")
        yield path, path.read_text(encoding="utf-8-sig")


def declarations(path, text):
    matches = list(FUNCTION.finditer(text))
    rel = path.relative_to(ROOT).as_posix()
    line, start = 1, 0
    for i, match in enumerate(matches):
        line += text.count("\n", start, match.start())
        start = match.start()
        end = matches[i + 1].start() if i + 1 < len(matches) else len(text)
        yield rel, line, match, text[start:min(end, start + 16384)]


def ownership(port):
    for file in ("module-lock.json", "release-lock.json"):
        lock = safe_path(port / file)
        if lock.is_file():
            data, _ = decode(lock.read_bytes(), lock)
            if file == "release-lock.json":
                return data.get("sha256"), set(data["files"])
            return data.get("sha256"), {row["path"] for row in data["modules"].values()}
    return None, set()


def rust_leads(port, tokens, bound, generated, limit):
    hits = []
    for path, text in rust_files(port / "src", generated):
        local = path.relative_to(port).as_posix()
        affinity = score(tokens, local)
        for rel, line, match, body in declarations(path, text):
            name = match[2]
            direct = score(tokens, name)
            # Prefer an operation in the right module over a shared word in an unrelated body.
            if not (affinity or direct or local in bound):
                continue
            weight = 4 * affinity + 4 * direct + score(tokens, body[:2048]) + 20 * (local in bound)
            hits.append((-weight, rel, line, name, body, local in bound))
    picks, calls = [], Counter()
    for _, rel, line, name, body, linked in sorted(hits)[:limit]:
        picks.append(dict(path=rel, line=line, symbol=name, linked_file=linked))
        calls.update({s: limit + 1 - len(picks) for s in set(CALL.findall(body))})
        for variable, module, factory in REQUIRE.findall(body):
            for method in re.findall(r"\b" + re.escape(variable) + r"\s*\.\s*(\w+)\s*\(", body):
                calls[module, factory, method] += 1
    return picks, calls, sorted(bound & generated)


def sdk_leads(tokens, calls, candidates, limit):
    # An ABI field often has a different Rust wrapper name (e.g. exchange_at_use_ray -> exchange).
    suggested = [tuple(target.partition(":")[2].split(".", 1)) for target in candidates if "." in target]
    receivers = [key for key in calls if isinstance(key, tuple)]
    hits = []
    for path, text in rust_files(ROOT / "api/src", ()):
        fields = [re.compile(r"\b" + re.escape(field) + r"\b") for module, field in suggested
                  if path.stem == module]
        factories = dict(FACTORY.findall(text))
        resolved = {(factories[factory], method) for module, factory, method in receivers
                    if path.stem == module and factory in factories}
        scopes = iter(IMPL.finditer(text))
        boundary, owner = next(scopes, None), None
        for rel, line, match, body in declarations(path, text):
            name = match[2]
            if not match["public"] or match["public"].strip() != "pub":
                continue
            while boundary and boundary.start() < match.start():
                owner = boundary[1]
                boundary = next(scopes, None)
            mapped = any(pattern.search(body) for pattern in fields)
            receiver = (owner, name) in resolved
            if not mapped and not receiver and (name in {"new", "at", "get", "set", "require", "from", "default",
                                                        "empty", "state", "read", "write", "view", "stack", "len"}
                                                or not (name in calls or score(tokens, name))):
                continue
            weight = 100 * mapped + 24 * receiver + 2 * min(calls[name], limit) + 2 * score(tokens, name)
            weight += score(tokens, path.stem) + score(tokens, owner or "") + min(5, name.count("_"))
            reason = "ABI field" if mapped else "receiver" if receiver else "call name" if name in calls else "topic"
            signature = " ".join(body[:512].partition("{")[0].split())[:240]
            hits.append((-weight, rel, line, signature, reason, owner, name))
    picks, seen = [], set()
    for _, path, line, signature, reason, owner, name in sorted(hits):
        if name in seen and reason not in ("ABI field", "receiver"):
            continue
        picks.append(dict(path=path, line=line, signature=signature, source=reason, owner=owner))
        seen.add(name)
        if len(picks) == limit:
            break
    return picks
