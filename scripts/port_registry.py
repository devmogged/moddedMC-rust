"""Check literal Minecraft IDs in native SDK calls against the selected engine's registries."""

import hashlib
import json
import re
from collections import Counter
from pathlib import Path

from port_jar import safe_path

ASSETS = Path(__file__).resolve().parents[1] / "engine/pumpkin/assets"
# Method, arity -> registry file, argument positions. World and Effects both emit game events.
SITES = {
    ("emit_game_event", 3): ("game_event", (0,)),
    ("emit_game_event", 4): ("game_event", (1,)),
    ("particles", 6): ("particles", (1,)),
    ("particles_with_options", 8): ("particles", (1,)),
    ("play_sound", 6): ("sounds", (2,)),
    ("play_entity_sound", 6): ("sounds", (2,)),
    ("play_player_sound", 6): ("sounds", (2,)),
    ("mob_sounds", 6): ("sounds", (2, 3, 4, 5)),
    ("alternate_mob_sounds", 7): ("sounds", (5, 6)),
    ("attribute_value", 1): ("attributes", (0,)),
    ("attribute_base", 2): ("attributes", (1,)),
    ("set_attribute", 3): ("attributes", (1,)),
    ("has_effect", 2): ("effect", (1,)),
    ("add_effect", 5): ("effect", (0,)),
    ("remove_effect", 1): ("effect", (0,)),
    ("apply_instant_effect", 3): ("effect", (1,)),
}
CALL = re.compile(r"\.\s*(" + "|".join(sorted({name for name, _ in SITES})) + r")\s*\(")
ID = re.compile(r'"minecraft:([a-z0-9_./-]+)"')
# Hide delimiters in comments and literals before walking argument lists.
SKIP = re.compile(r"""//[^\n]*|/\*|\b[bc]?r(#*)".*?"\1|"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)'""", re.S)
BLOCK = re.compile(r"/\*|\*/")
DELIMITER = re.compile(r"[][(){},]")


def registries():
    names, hashes = {}, {}
    for key in sorted({key for key, _ in SITES.values()}):
        path = ASSETS / (key + ".json")
        if not path.is_file():
            return {}, {}
        raw = path.read_bytes()
        hashes[key] = hashlib.sha256(raw).hexdigest()
        values = json.loads(raw)
        names[key] = set(v["name"] for v in values) if key == "game_event" else set(values)
    return names, hashes


def masked(source):
    """Keep byte-independent character offsets and skip nested Rust comments."""
    parts, pos = [], 0
    while token := SKIP.search(source, pos):
        start, end = token.span()
        parts.append(source[pos:start])
        if token[0] == "/*":
            depth = 1
            for marker in BLOCK.finditer(source, end):
                depth += 1 if marker[0] == "/*" else -1
                if not depth:
                    end = marker.end()
                    break
            else:
                end = len(source)
        if ID.fullmatch(token[0]):
            parts.append(token[0])
        else:
            fill = " " if token[0].startswith("/") else "_"
            parts.append(fill * (end - start))
        pos = end
    parts.append(source[pos:])
    return "".join(parts)


def arguments(code, pos):
    depth, args = 0, []
    for marker in DELIMITER.finditer(code, pos, pos + 16384):
        if not depth and marker[0] in ",)":
            arg = code[pos:marker.start()].strip()
            if arg:
                args.append(arg)
            if marker[0] == ")":
                return args
            pos = marker.end()
        elif marker[0] != ",":
            depth += 1 if marker[0] in "([{" else -1
    return []


def sites(code):
    for call in CALL.finditer(code):
        args = arguments(code, call.end())
        if rule := SITES.get((call[1], len(args))):
            registry, slots = rule
            for index in slots:
                yield call.start(), call[1], registry, args[index]


# Also catch simple local helpers like sound(world, pos, id) forwarding id unchanged.
HELPER = re.compile(r"(?m)^(?:pub(?:\(\w+\))?\s+)?fn\s+(\w+)\s*\(([^(){}]*)\)\s*\{")
END = re.compile(r"(?m)^}")


def forwarded(code, direct):
    helpers = {}
    for function in HELPER.finditer(code):
        if "&str" not in function[2] or not (end := END.search(code, function.end())):
            continue
        params = function[2].rstrip().removesuffix(",").split(",")
        keys = {m[1]: i for i, p in enumerate(params) if (m := re.fullmatch(r"\s*(\w+)\s*:\s*&str\s*", p))}
        used = {(method, registry, keys[arg]) for start, method, registry, arg in direct
                if function.end() <= start < end.start() and arg in keys}
        if used:
            helpers[function[1]] = (len(params), sorted(used))
    if not helpers:
        return
    for call in re.finditer(r"(?<![\w.:])(" + "|".join(helpers) + r")\s*\(", code):
        arity, used = helpers[call[1]]
        args = arguments(code, call.end())
        if len(args) == arity:
            for method, registry, index in used:
                yield call.start(), call[1] + " -> " + method, registry, args[index]


def inspect(port, names):
    """Advisory only. A method name and arity cannot prove a Rust receiver type."""
    checked, missing = Counter(), []
    for path in sorted((port / "src").rglob("*.rs")):
        source = safe_path(path).read_text(encoding="utf-8")
        if not CALL.search(source):
            continue
        code = masked(source)
        direct = list(sites(code))
        for start, method, registry, arg in [*direct, *forwarded(code, direct)]:
            if not (key := ID.fullmatch(arg)):
                continue
            checked[registry] += 1
            if key[1] not in names[registry]:
                missing.append(dict(path=str(path), line=source.count("\n", 0, start) + 1,
                                    method=method, registry=registry, id="minecraft:" + key[1]))
    return dict(checked=dict(checked), missing=missing)
