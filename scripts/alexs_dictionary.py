"""Compile private Alex's Mobs 1.22.9 dictionary resources for pack screens."""

from __future__ import annotations

import hashlib
import io
import json
import math
import os
from pathlib import Path
import re
import shutil
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo


ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / "cache"
JAR_SHA256 = "16bc5bcc19db9029c24f951346ec71098e6f5b0afef96e61894a2e9407aad37c"
ICON_SOURCE_SHA1 = "753e441a2bba4edca322b7e45a15c5faef1bceef"
ICON_SOURCE = (
    "src/main/java/com/github/alexthe666/alexsmobs/"
    "client/render/AMMobIcons.java"
)
BOOK = "assets/alexsmobs/book/animal_dictionary/"
DATA = "data/alexsmobs/dictionary/"
VISUAL = DATA + "illustrated/"
CATALOG = "assets/alexsmobs/moddedmc/screens.json"
MARKER = DATA + "illustrated.bin"

KEY = re.compile(r"[a-z0-9_]+")
LOCALE = re.compile(r"[a-z]{2,3}(?:_[a-z0-9]{2,8})?")
IDENTIFIER = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+")
PAGE_LIMIT = 65536
TOTAL_LIMIT = 12 << 20

# These are display fallbacks when the client cannot resolve a legacy tag.
# Keep the tag itself so a renderer with an authoritative resolver can use it.
TAG_FALLBACKS = {
    "forge:ingots/iron": ["minecraft:iron_ingot"],
    "forge:nuggets/iron": ["minecraft:iron_nugget"],
    "forge:ingots/netherite": ["minecraft:netherite_ingot"],
    "forge:rods/wooden": ["minecraft:stick"],
    "forge:string": ["minecraft:string"],
    "minecraft:sand": ["minecraft:sand", "minecraft:red_sand"],
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def encode(value):
    return json.dumps(
        value, ensure_ascii=False, allow_nan=False,
        separators=(",", ":"), sort_keys=True,
    ).encode("utf-8")


def unique(pairs):
    out = {}
    for key, value in pairs:
        require(key not in out, f"duplicate JSON key {key}")
        out[key] = value
    return out


def decode(raw):
    value = json.loads(raw.decode("utf-8-sig"), object_pairs_hook=unique)
    encode(value)  # rejects non-finite numbers
    return value


def local_path(path, *, output=False):
    root = CACHE.resolve(strict=True)
    path = Path(path).resolve(strict=not output)
    require(path.is_relative_to(root), "use an ignored cache/ path")
    if not output:
        require(path.is_file(), f"missing local input {path}")
    return path


def bounded_file(path, limit):
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    require(0 < len(data) <= limit, f"oversized or empty {path.name}")
    return data


def members(archive):
    seen = set()
    for member in archive.infolist():
        name = member.filename
        require(
            member.orig_filename == name
            and name not in seen
            and not name.startswith("/")
            and "\\" not in name
            and ".." not in name.split("/")
            and not member.flag_bits & 1,
            f"ambiguous archive member {name!r}",
        )
        seen.add(name)
    return seen


def read(archive, name, limit=PAGE_LIMIT):
    info = archive.getinfo(name)
    require(0 < info.file_size <= limit, f"invalid member size {name}")
    with archive.open(info) as stream:
        raw = stream.read(limit + 1)
    require(len(raw) == info.file_size, f"truncated member {name}")
    return raw


def identifier(value):
    require(
        isinstance(value, str)
        and len(value) <= 160
        and IDENTIFIER.fullmatch(value)
        and all(p not in ("", ".", "..") for p in value.split(":")[1].split("/")),
        f"invalid resource identifier {value!r}",
    )
    return value


def position(row):
    for field, limit in (("page", 31), ("x", 389), ("y", 193)):
        require(
            type(row.get(field)) is int and 0 <= row[field] <= limit,
            f"invalid {field} in illustration",
        )
    scale = row.get("scale")
    require(
        type(scale) in (int, float)
        and math.isfinite(scale) and 0 < scale <= 16,
        "invalid illustration scale",
    )
    return {k: row[k] for k in ("page", "x", "y", "scale")}


def java_words(source):
    # BufferedReader.readLine followed by Java String.split(" ").
    # Java strips trailing empty fields, except for an empty input string.
    lines = re.split(r"\r\n|\r|\n", source)
    if lines and lines[-1] == "":
        lines.pop()
    for line in lines:
        if not line:
            yield ""
            continue
        parts = line.split(" ")
        while parts and not parts[-1]:
            parts.pop()
        yield from parts


def utf16_length(value):
    return len(value.encode("utf-16-le")) // 2


def paginate(source, spaces=()):
    """Return Citadel line positions and the last printed spread.

    Space tuples contain spread, x, y, height and downward-only spacing.
    Coordinates in the returned lines are relative to the book origin.
    """
    words = list(java_words(source))
    require(len(words) <= 16384, "too many book words")
    page = x = y = 0
    line = ""
    rows = []

    def emit(value):
        require(page <= 63 and len(rows) < 2048, "book pagination overflow")
        rows.append([page, 10 + x, 10 + y * 12, value])

    for index, word in enumerate(words):
        cutoff = 30 if x > 100 else 35
        newline = word == "<NEWLINE>"

        # This deliberately runs once per word, including explicit newlines.
        for spread, sx, sy, height, down in spaces:
            if spread != page or (sx < 90) != (x < 90):
                continue
            lower = sy if down else sy - height
            if lower <= y * 12 <= sy + height:
                y += 2 if down else 1

        last = index == len(words) - 1
        if utf16_length(line) + utf16_length(word) + 1 >= cutoff or newline:
            if y > 13:
                if x:
                    page += 1
                    x = 0
                else:
                    x = 200
                y = 0
            # GuiBasicBook appends the final token on the overflow branch.
            if last:
                line += " " + word
            emit(line)
            y += 2 if newline else 1
            line = "" if newline else word
        else:
            line += " " + word
            if last:
                emit(line)
                y += 1

    return rows, page


def ingredient(value):
    require(isinstance(value, dict), "invalid crafting ingredient")
    if set(value) == {"item"}:
        return {"item": identifier(value["item"])}
    if set(value) == {"tag"}:
        tag = identifier(value["tag"])
        require(tag in TAG_FALLBACKS, f"unreviewed recipe tag {tag}")
        return {"tag": tag, "fallback": TAG_FALLBACKS[tag]}
    raise ValueError("unsupported ingredient or component predicate")


def recipe_data(recipe, placement):
    out = position(placement)
    out["id"] = identifier(placement["recipe"])
    kind = recipe["type"]
    shapeless = kind == "minecraft:crafting_shapeless"
    require(type(placement["shapeless"]) is bool, "invalid shapeless flag")
    require(shapeless == placement["shapeless"], "recipe layout mismatch")

    if shapeless:
        require(set(recipe) == {"type", "ingredients", "result"},
                "unreviewed shapeless recipe")
        cells = [ingredient(v) for v in recipe["ingredients"]]
    else:
        require(kind == "minecraft:crafting_shaped", "unsupported recipe type")
        require(set(recipe) == {"type", "pattern", "key", "result"},
                "unreviewed shaped recipe")
        pattern = recipe["pattern"]
        require(
            isinstance(pattern, list) and 1 <= len(pattern) <= 3
            and all(isinstance(row, str) for row in pattern)
            and 1 <= len(pattern[0]) <= 3
            and all(len(row) == len(pattern[0]) for row in pattern),
            "invalid crafting pattern",
        )
        keys = recipe["key"]
        symbols = set("".join(pattern)) - {" "}
        require(symbols == set(keys), "ambiguous recipe symbols")
        # Crafting ingredients are flat. Citadel uses i % 3, i / 3 even
        # for a one-column or two-column shaped recipe.
        cells = [
            None if symbol == " " else ingredient(keys[symbol])
            for row in pattern for symbol in row
        ]

    require(1 <= len(cells) <= 9, "recipe slot overflow")
    result = recipe["result"]
    require(set(result) in ({"item"}, {"item", "count"}), "unsupported result")
    count = result.get("count", 1)
    require(type(count) is int and 1 <= count <= 99, "invalid result count")
    out.update(
        shapeless=shapeless,
        cells=cells,
        result={"item": identifier(result["item"]), "count": count},
    )
    return out


def entity_data(row):
    out = position(row)
    out["entity"] = identifier(row["entity"])
    for old, new in (("rot_x", "pitch"), ("rot_y", "yaw"), ("rot_z", "roll")):
        angle = row[old]
        require(
            type(angle) in (int, float)
            and math.isfinite(angle) and abs(angle) <= 360,
            "invalid portrait rotation",
        )
        out[new] = angle
    require(type(row["follow_cursor"]) is bool, "invalid cursor flag")
    out["follow"] = row["follow_cursor"]
    if "entity_data" in row:
        match = re.fullmatch(r"\{BodyModel:([123])\}", row["entity_data"])
        require(
            match is not None and out["entity"] == "alexsmobs:anaconda_part",
            "unreviewed entity display data",
        )
        out["variant"] = {"BodyModel": int(match[1])}
    return out


def icon_cycle(source_root):
    source_root = Path(source_root).resolve(strict=True)
    path = (source_root / ICON_SOURCE).resolve(strict=True)
    require(path.is_relative_to(source_root), "icon source escaped checkout")
    data = bounded_file(path, 65536).replace(b"\r\n", b"\n")
    blob = b"blob " + str(len(data)).encode() + b"\0" + data
    require(hashlib.sha1(blob, usedforsecurity=False).hexdigest() == ICON_SOURCE_SHA1,
            "wrong AMMobIcons source")
    matches = re.findall(
        r"new Pair<>\(AMEntityRegistry\.(\w+)\.get\(\), ([\d.]+)F\)",
        data.decode("utf-8"),
    )
    cycle = [
        {"entity": identifier("alexsmobs:" + name.lower()), "scale": float(scale)}
        for name, scale in matches
    ]
    require(len(cycle) == 89, "unexpected tab icon cycle")
    return cycle


def link_data(button):
    pos = position(button)
    name = button["linked_page"]
    require(name.endswith(".json") and KEY.fullmatch(name[:-5]), "invalid link")
    key = name[:-5]
    entity = identifier(button["entity"])
    expected = "centipede_head" if key == "cave_centipede" else key
    require(entity == "alexsmobs:" + expected, f"unexpected index entity {key}")
    egg = "centipede" if key == "cave_centipede" else key
    for field in ("entity_scale", "offset_x", "offset_y"):
        value = button[field]
        require(type(value) in (int, float) and math.isfinite(value)
                and abs(value) <= 128, f"invalid index {field}")
    require(0 < button["entity_scale"] <= 16, "invalid entity scale")
    return {
        "key": key,
        "entity": entity,
        "page": pos["page"],
        "x": pos["x"] - 12,
        "y": pos["y"],
        "size": int(24 * pos["scale"]),
        "buttonScale": pos["scale"],
        "scale": button["entity_scale"],
        "dx": button["offset_x"],
        "dy": button["offset_y"],
        "icon": "alexsmobs:spawn_egg_" + egg,
    }


def spacing(items, recipes):
    spaces = [
        (v["page"], v["x"], v["y"], int(v["scale"] * 15), False)
        for v in items
    ]
    spaces.extend(
        (v["page"], v["x"], v["y"] - int(v["scale"] * 15),
         int(v["scale"] * 60), True)
        for v in recipes
    )
    spaces.append((0, 20, 5, 15, False))
    return spaces


def page_content(key, source, entities, items, recipes, links):
    spaces = spacing(items, recipes)
    last_widget = max(
        (v["page"] for group in (entities, items, recipes, links) for v in group),
        default=0,
    )
    if key == "root":
        # Citadel rebuilds only the current spread's link whitespace.
        # Recompute each visible spread as if the reader had just opened it.
        lines = []
        spread = 0
        last = last_widget
        while spread <= last:
            require(spread <= 63, "root spread overflow")
            buttons = [
                (spread, v["x"], v["y"], 20, False)
                for v in links if v["page"] == spread
            ]
            printed, stop = paginate(source, spaces + buttons)
            lines.extend(row for row in printed if row[0] == spread)
            last = max(last, stop)
            spread += 1
    else:
        lines, printed = paginate(source, spaces)
        # A short translation must not make a later recipe unreachable.
        last = max(printed, last_widget)

    return {
        "version": 1,
        "key": key,
        "last": last,
        "lines": lines,
        "entities": entities,
        "items": items,
        "recipes": recipes,
    }


def compile_book(jar, source_root):
    raw = bounded_file(Path(jar), 128 << 20)
    require(hashlib.sha256(raw).hexdigest() == JAR_SHA256,
            "expected the reviewed Alex's Mobs 1.22.9 JAR")
    cycle = icon_cycle(source_root)

    with ZipFile(io.BytesIO(raw)) as archive:
        names = members(archive)
        pages = {}
        texts = {}
        for name in sorted(names):
            if not name.startswith(BOOK) or name.endswith("/"):
                continue
            relative = name[len(BOOK):]
            if relative.endswith(".json") and "/" not in relative:
                key = relative[:-5]
                require(KEY.fullmatch(key), "invalid dictionary key")
                pages[key] = decode(read(archive, name))
                continue

            locale, sep, filename = relative.partition("/")
            require(sep and LOCALE.fullmatch(locale) and filename.endswith(".txt"),
                    f"unexpected dictionary resource {relative}")
            if relative == "pl_pl/devil's_hole_pupfish.txt":
                filename = "devils_hole_pupfish.txt"
            key = filename[:-4]
            require(KEY.fullmatch(key) and (locale, key) not in texts,
                    f"ambiguous translated page {relative}")
            body = read(archive, name).decode("utf-8-sig")
            require(body.strip(), f"empty translated page {relative}")
            texts[locale, key] = body

        require(len(pages) == 91 and "root" in pages, "wrong page inventory")
        require(len(texts) == 1348 and len({l for l, _ in texts}) == 15,
                "unexpected translation inventory")
        require(all(key in pages for _, key in texts), "translation without page")
        require(all(("en_us", k) in texts for k in pages), "missing English page")

        links = [link_data(v) for v in pages["root"]["entity_buttons"]]
        require([sum(v["page"] == n for v in links) for n in range(3)]
                == [25, 50, 14], "wrong index spread counts")
        require(len(links) == 89 and {v["key"] for v in links}
                == set(pages) - {"root", "sea_bear"}, "wrong dictionary links")
        require({v["entity"] for v in links} == {v["entity"] for v in cycle},
                "wrong rotating icon inventory")

        visuals = {}
        for key, page in pages.items():
            require(page["text"] == key + ".txt"
                    and page["parent"] == ("" if key == "root" else "root.json"),
                    f"wrong dictionary parent or text {key}")
            require(not any(page.get(k) for k in
                            ("images", "linked_page_buttons", "tabula_renders")),
                    f"unsupported illustration type {key}")
            require(key == "root" or not page.get("entity_buttons"),
                    f"unexpected nested links {key}")
            entities = [entity_data(v) for v in page.get("entity_renders", [])]
            require(bool(entities) == (key != "root"), f"missing portrait {key}")
            items = []
            for row in page.get("item_renders", []):
                require(key == "root" and row["item"] == "alexsmobs:tab_icon",
                        "unexpected item illustration")
                items.append({
                    **position(row), "item": row["item"],
                    "cycle": cycle, "period": 40,
                })

            recipes = []
            for placement in page.get("recipes", []):
                recipe_id = identifier(placement["recipe"])
                ns, path = recipe_id.split(":")
                require(ns == "alexsmobs" and KEY.fullmatch(path),
                        "unexpected recipe namespace or path")
                recipe = decode(read(archive, f"data/{ns}/recipes/{path}.json"))
                recipes.append(recipe_data(recipe, placement))
            visuals[key] = entities, items, recipes

        require(tuple(sum(len(v[i]) for v in visuals.values()) for i in range(3))
                == (112, 1, 33), "unexpected illustration inventory")
        require(sum(bool(v[2]) for v in visuals.values()) == 29,
                "unexpected number of illustrated recipe subjects")

        extra = {}
        total = 0
        for (locale, key), body in sorted(texts.items()):
            entities, items, recipes = visuals[key]
            content = page_content(
                key, body, entities, items, recipes,
                links if key == "root" else [],
            )
            raw_page = encode(content)
            require(len(raw_page) <= PAGE_LIMIT, f"oversized page {locale}/{key}")
            total += len(raw_page)
            require(total <= TOTAL_LIMIT, "illustrated dictionary too large")
            extra[f"{VISUAL}{locale}/{key}.bin"] = raw_page

    return links, extra


MODEL_DIR = "assets/alexsmobs/moddedmc/mob_models/"
CITADEL_TEXTURES = {
    "book_binding": ("127bf0fdcf03be0daef42a61c65862e7a74bc92f", 512),
    "book_pages": ("4c27fd27e96386050671619e97eec344301dac8f", 512),
    "widgets": ("5a56b314287ed662d57f1abb39132e566ab787dc", 256),
}


def git_blob(data):
    return hashlib.sha1(
        b"blob " + str(len(data)).encode() + b"\0" + data,
        usedforsecurity=False,
    ).hexdigest()


def book_art(citadel):
    atlases, extra = {}, {}
    with ZipFile(citadel) as archive:
        members(archive)
        for name, (digest, size) in CITADEL_TEXTURES.items():
            path = f"textures/gui/book/{name}.png"
            raw = read(archive, "assets/citadel/" + path, 8 << 20)
            require(raw.startswith(b"\x89PNG\r\n\x1a\n")
                    and raw[12:16] == b"IHDR"
                    and int.from_bytes(raw[16:20], "big") == size
                    and int.from_bytes(raw[20:24], "big") == size
                    and git_blob(raw) == digest,
                    f"wrong Citadel 2.6.0 book texture: {name}")
            extra["assets/alexsmobs/" + path] = raw
            atlases[name] = {"texture": path, "width": size, "height": size}
    return atlases, extra


# Gameplay selects one root of each interchangeable model via part samples.
# A book preview has no entity, so supply the ordinary adult selection.
DEFAULT_POSES = {
    # Undo the worker rig's 4x enlargement for the queen's texture grid, as in insects.rs.
    "alexsmobs:leafcutter_ant": ("worker", 0.25),
    "alexsmobs:tarantula_hawk": ("adult", 0.9),
    "alexsmobs:flutter": ("base", 1.0),
}


# The index is the release's BodyModel value, with zero the default.
SEGMENT_POSES = {
    "alexsmobs:anaconda_part": [
        (part + "_anchor", "green", 1.01) for part in ("body", "neck", "body", "tail")
    ],
    "alexsmobs:bone_serpent_part": [("body_anchor", "body", 1.0)],
    "alexsmobs:void_worm_part": [("body_anchor", "body", 1.0)],
}


def default_poses(package, models):
    poses = {}
    for kind, (variant, scale) in DEFAULT_POSES.items():
        if kind not in models:
            continue
        path = MODEL_DIR + kind.split(":")[1] + ".json"
        model = decode(read(package, path, 8 << 20))
        require("root" in model.get("hidden", [])
                and any(p["name"] == "root" and not p.get("parent") for p in model["parts"])
                and variant in model.get("variant_textures", {}),
                f"unavailable default preview for {kind}")
        poses[kind] = [{"part": "root", "variant": variant, "scale": scale}]
    for kind, selections in SEGMENT_POSES.items():
        if kind not in models:
            continue
        path = MODEL_DIR + kind.split(":")[1] + ".json"
        model = decode(read(package, path, 8 << 20))
        parts = {p["name"] for p in model["parts"]}
        poses[kind] = []
        for part, variant, scale in selections:
            require(part in parts and part in model.get("hidden", [])
                    and variant in model.get("variant_textures", {}),
                    f"unavailable segment preview for {kind}")
            poses[kind].append({"part": part, "variant": variant, "scale": scale})
    return poses


def packaged_models(package, names):
    result = []
    for name in sorted(names):
        if not name.startswith(MODEL_DIR) or not name.endswith(".json"):
            continue
        kind = identifier("alexsmobs:" + name[len(MODEL_DIR):-5])
        desc = decode(read(package, name, 8 << 20))
        require(isinstance(desc, dict) and desc.get("version") == 1,
                f"unsupported model descriptor {kind}")
        textures = desc.get("textures")
        require(isinstance(textures, list) and 1 <= len(textures) <= 64,
                f"invalid texture list {kind}")
        require(isinstance(desc.get("parts"), list) and desc["parts"],
                f"missing model parts {kind}")
        for texture in textures:
            namespace, path = identifier(texture).split(":")
            require(path.startswith("textures/entity/") and path.endswith(".png"),
                    f"invalid entity texture {texture}")
            member = f"assets/{namespace}/{path}"
            require(member in names, f"missing model texture {member}")
            info = package.getinfo(member)
            require(0 < info.file_size <= 8 << 20, f"invalid texture size {member}")
        result.append(kind)
    require(1 <= len(result) <= 256 and len(set(result)) == len(result),
            "missing, duplicate or oversized model inventory")
    return result


def verify_media(package, jar):
    # Only compare original media. Additional generated resources are permitted.
    raw = bounded_file(Path(jar), 128 << 20)
    require(hashlib.sha256(raw).hexdigest() == JAR_SHA256, "wrong Alex release")
    count = 0
    with ZipFile(io.BytesIO(raw)) as release:
        for name in sorted(members(release)):
            if not name.startswith("assets/alexsmobs/"):
                continue
            if not name.endswith((".png", ".ogg")):
                continue
            require(read(release, name, 8 << 20) == read(package, name, 8 << 20),
                    f"missing or changed release media: {name}")
            count += 1
    require(count > 0, "empty release media inventory")
    return count


def finish(args, layout, extra):
    """Finish the sibling artwork stage without replacing its input archive."""
    destination = local_path(args.output, output=True)
    source = local_path(args.input)
    require(destination.suffix == ".mmc" and destination != source,
            "choose a distinct .mmc output")
    require(not destination.exists(), "output already exists")
    require(source.stat().st_size <= 512 << 20, "oversized input package")
    links, resources = compile_book(args.jar, args.source)
    layout["book"]["links"] = links

    require(not set(extra).intersection(resources), "duplicate staged resource")
    extra = dict(extra)
    extra.update(resources)
    require(CATALOG not in extra and MARKER not in extra, "duplicate catalog")
    extra[MARKER] = b"2"

    destination.parent.mkdir(parents=True, exist_ok=True)
    require(destination.parent.resolve().is_relative_to(CACHE.resolve()),
            "output parent escaped cache/")

    with tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        working = Path(temp) / "dictionary.mmc"
        with source.open("rb") as original, working.open("xb") as target:
            shutil.copyfileobj(original, target)
        with ZipFile(working, "a", compression=ZIP_DEFLATED) as output:
            names = members(output)
            require(decode(read(output, "mod.json"))["id"] == "alexs-mobs",
                    "wrong mod package")
            models = packaged_models(output, names)
            expected = getattr(args, "expect_models", None)
            if expected is not None:
                require(len(models) == expected,
                        f"expected {expected} packaged models, found {len(models)}")
            layout["book"]["models"] = models
            layout["book"]["default_poses"] = default_poses(output, models)
            media_count = verify_media(output, args.jar)
            extra[CATALOG] = encode({"dictionary": layout})
            require(len(extra[CATALOG]) <= 256 * 1024, "screen catalog too large")
            require(not names.intersection(extra), "archive resource collision")
            require(not any(n.startswith(VISUAL) for n in names),
                    "existing illustrated resources")
            for name in resources:
                if name.startswith(VISUAL + "en_us/"):
                    key = name.rsplit("/", 1)[-1][:-4]
                    require(DATA + key + ".0.bin" in names,
                            f"missing fallback dialog page {key}")
            for name, data in sorted(extra.items()):
                info = ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
                info.compress_type = ZIP_DEFLATED
                output.writestr(info, data)

        with ZipFile(working) as check:
            require(check.testzip() is None, "archive CRC failure")
            require(all(check.read(k) == v for k, v in extra.items()),
                    "staged dictionary verification failed")

        # Same-volume, exclusive publication. Never truncate an existing file.
        os.link(working, destination)

    return {
        "archive": str(destination),
        "entries": len(links),
        "models": len(models),
        "raw_media": media_count,
        "missing_index_models": sorted({v["entity"] for v in links} - set(models)),
        "missing_illustration_models": sorted({
            row["entity"]
            for path, raw in resources.items()
            if path.startswith(VISUAL + "en_us/")
            for row in decode(raw)["entities"]
        } - set(models)),
        "localized_pages": len(resources),
        "catalog_bytes": len(extra[CATALOG]),
        "content_bytes": sum(map(len, resources.values())),
    }
