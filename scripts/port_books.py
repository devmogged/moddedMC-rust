#!/usr/bin/env python3
"""Import guide navigation into Rust and stage local reading text for the packer."""

import argparse
import base64
import hashlib
import json
import re
import sys
from pathlib import Path

from port_jar import Release, changed_files, decode, identifier, lang, safe_path, write_files
from port_native import literal

OUTPUT = "src/release_book.rs"
LINK = re.compile(r"(?:•\s*)?\{([^{}|]+)\|([^{}|]+)\.json\}")
VISUALS = {"widgets", "images", "item_renders", "recipes", "tabula_renders", "entity_renders"}
BUTTON = {"x", "y", "offset_x", "offset_y", "scale", "entity_scale", "entity", "linked_page", "page", "hover_text"}


def path(value):
    if (not isinstance(value, str) or len(value) > 180
            or not all(map(identifier, value.split("/")))):
        raise ValueError(f"invalid book path {value!r}")
    return value


def location(value):
    if not isinstance(value, str) or ":" not in value:
        raise ValueError("expected a namespaced book location")
    namespace, key = value.split(":", 1)
    if not identifier(namespace):
        raise ValueError(f"invalid book namespace {namespace!r}")
    return namespace, path(key)


def target(value):
    if not isinstance(value, str) or not value.endswith(".json"):
        raise ValueError(f"invalid page reference {value!r}")
    return path(value[:-5])


def chapter(text, links):
    paragraphs = []
    for line in text.splitlines():
        line = line.strip()
        if match := LINK.fullmatch(line):
            links.append((path(match[2]), match[1]))
        elif "{" in line or "}" in line:
            raise ValueError("review embedded or malformed chapter link")
        elif line:
            paragraphs.append(re.sub("§[lr]", "", line))
    return "\n".join(paragraphs)


LOCALE = re.compile(r"[a-z]{2,3}(?:_[a-z0-9]{2,8})?")
MAX_LOCALIZED_BYTES = 12 << 20
MAX_LOCALES = 32


def prose(source):
    return "\n".join(" ".join(p.split()) for p in source.split("<NEWLINE>") if p.strip())


def verified_locale_source(archive, policy, lock):
    # English is already bound by the generated book digest. Translated companion bytes
    # are not in that digest, so only the exact independently locked release may supply them.
    if not isinstance(lock, dict) or lock.get("format") != 1:
        return None
    ns = location(policy["id"])[0]
    mods = lock.get("mods")
    if not isinstance(mods, list) or not all(isinstance(mod, str) and mod for mod in mods) or ns not in mods:
        return None
    book = lock.get("modules", {})
    if (not isinstance(book, dict) or not isinstance(book.get("book"), dict)
            or book["book"].get("path") != OUTPUT):
        return None
    sha = lock.get("sha256")
    if not isinstance(sha, str) or not re.fullmatch("[a-f0-9]{64}", sha):
        return None
    with Path(archive).open("rb") as stream:
        return sha if hashlib.file_digest(stream, "sha256").hexdigest() == sha else None


def select(archive, policy, *, expected=None, optional=False, localized_sha=None):
    if (not isinstance(policy, dict) or policy.keys() != {"source", "id", "layout", "unlisted", "categories"}
            or policy["layout"] not in ("entities", "chapters")
            or any(not isinstance(policy[k], list) or not all(isinstance(v, str) for v in policy[k])
                   for k in ("unlisted", "categories"))):
        raise ValueError("expected book source, id, layout, unlisted pages and reviewed categories")
    namespace, folder = location(policy["source"])
    if location(policy["id"])[0] != namespace:
        raise ValueError("book id and source must share a namespace")
    prefix = f"assets/{namespace}/{folder}/"
    labels = f"assets/{namespace}/lang/en_us.json"
    files = {}
    localized = localized_sha is not None and policy["layout"] == "entities"
    localized_files, locale_labels = {}, {}
    localized_bytes = 0
    lang_prefix = f"assets/{namespace}/lang/"

    def visit(kind, key, raw):
        nonlocal localized_bytes
        if localized:
            if key.startswith(lang_prefix) and key.endswith(".json"):
                code = key[len(lang_prefix):-5]
                if code != "en_us" and LOCALE.fullmatch(code):
                    if len(locale_labels) >= MAX_LOCALES or len(raw) > 1 << 20:
                        raise ValueError("guide locale label limit exceeded")
                    locale_labels[code] = raw
                    localized_bytes += len(raw)
            elif key.startswith(prefix) and key.endswith(".txt"):
                code, sep, relative = key[len(prefix):].partition("/")
                if sep and code != "en_us" and LOCALE.fullmatch(code):
                    if len(raw) > 65536:
                        raise ValueError("guide locale page exceeds staging limit")
                    if code not in localized_files and len(localized_files) >= MAX_LOCALES:
                        raise ValueError("too many guide locales")
                    localized_files.setdefault(code, {})[relative] = raw
                    localized_bytes += len(raw)
            if localized_bytes > MAX_LOCALIZED_BYTES:
                raise ValueError("guide locales exceed aggregate staging limit")

        if key == labels or key.startswith(prefix) and (key.endswith(".json") or key.startswith(prefix + "en_us/")):
            files[key] = raw

    release = Release(archive, visit, normalize=False)
    if localized and release.sha256 != localized_sha:
        raise ValueError("locale source changed during book analysis")
    if expected is not None and release.sha256 != expected:
        raise ValueError("release changed during book analysis")
    if optional and not (files.keys() - {labels}):
        return None
    translations = lang(files.get(labels, b"{}"), labels)
    pages = {path(key[len(prefix):-5]): decode(raw, key)[0] for key, raw in files.items()
             if key.startswith(prefix) and key.endswith(".json")}
    if "root" not in pages or len(pages) > 2048:
        raise ValueError("missing book root or too many pages")
    entities = policy["layout"] == "entities"
    entries, text, edges, visuals = {}, {}, {}, set()
    for key, page in sorted(pages.items()):
        if (not isinstance(page, dict) or not {"title", "parent", "text"} <= page.keys()
                or page.keys() - VISUALS - {"title", "parent", "text", "required_progression",
                                          "entity_buttons", "linked_page_buttons"}
                or page.get("linked_page_buttons") or page["text"] != key + ".txt"):
            raise ValueError(f"{key}: review unsupported book fields or links")
        visuals.update(v for v in VISUALS if page.get(v))
        title = translations.get(page["title"]) if isinstance(page["title"], str) else None
        if not isinstance(title, str) or not title.strip() or not title.isprintable() or len(title) > 120:
            raise ValueError(f"{key}: missing or ambiguous book title")
        parent = "" if page["parent"] == "" else target(page["parent"])
        if (key == "root") != (parent == "") or parent and parent not in pages:
            raise ValueError(f"{key}: invalid book parent")
        requires = page.get("required_progression", "")
        if key != "root" and policy["categories"] and not requires:
            raise ValueError(f"{key}: missing required progression")
        if "required_progression" in page:
            owner, condition = location(requires)
            biome, _, category = condition.rpartition("_")
            if (key == "root" or owner != namespace or not biome or category not in policy["categories"]
                    or entities):
                raise ValueError(f"{key}: unreviewed progression {requires}")
        raw = files.get(prefix + "en_us/" + page["text"])
        if not raw or len(raw) > 65536:
            raise ValueError(f"{key}: missing or oversized book text")
        source = raw.decode("utf-8-sig")
        links = edges[key] = []
        if "entity_buttons" in page:
            if not entities or key != "root" or not isinstance(page["entity_buttons"], list):
                raise ValueError(f"{key}: unexpected entity buttons")
            previous = -1
            for button in page["entity_buttons"]:
                if (not isinstance(button, dict) or button.keys() - BUTTON or type(button.get("page")) is not int
                        or button["page"] < previous or not isinstance(button.get("hover_text"), str)):
                    raise ValueError("review entity index order or title")
                previous = button["page"]
                links.append((target(button.get("linked_page")), translations.get(button["hover_text"])))
        if entities:
            text[key] = prose(source)
        else:
            text[key] = chapter(source, links)
        if not (entities and key == "root") and len(links) > 12:
            raise ValueError(f"{key}: split this chapter before adding more than twelve links")
        entries[key] = dict(title=title, parent=parent, requires=requires, links=[dest for dest, _ in links])
    if sum(len(v.encode()) for v in text.values()) > 4 << 20:
        raise ValueError("book exceeds staging limit")
    for key, links in edges.items():
        if len(set(entries[key]["links"])) != len(links):
            raise ValueError(f"{key}: duplicate book link")
        for dest, label in links:
            if dest not in entries or entries[dest]["parent"] != key or entries[dest]["title"] != label:
                raise ValueError(f"{key}: check book link, title and parent for {dest}")
    reachable = {"root"}
    remaining = ["root"]
    while remaining:
        for dest in entries[remaining.pop()]["links"]:
            if dest not in reachable:
                reachable.add(dest)
                remaining.append(dest)
    if sorted(entries.keys() - reachable) != sorted(policy["unlisted"]) or any(
            entries[k]["parent"] not in reachable or entries[k]["links"] for k in policy["unlisted"]):
        raise ValueError("review unlisted or unreachable book pages")
    result = dict(id=policy["id"], separate_index=entities, entries=entries, text=text, visuals=sorted(visuals))
    if localized:
        # These optional resources only affect the presentation of verified public page identities.
        # Neither local prose nor labels can add a menu action, grant access or change its target.
        if any(key == "locales" or key.startswith("locales/") for key in entries):
            raise ValueError("book entry conflicts with the localized resource folder")
        result["locales"] = {}
        result["unavailable_locale_labels"] = []
        locales = localized_files.keys() | locale_labels.keys()
        if len(locales) > MAX_LOCALES:
            raise ValueError("too many distinct guide locales")
        for locale in sorted(locales):
            locale_files = localized_files.get(locale, {})
            try:
                words = lang(locale_labels.get(locale, b"{}"), f"{lang_prefix}{locale}.json")
            except ValueError:
                # Keep optional malformed labels separate from verified prose.
                # The reader already falls back to the English title per page.
                words = {}
                result["unavailable_locale_labels"].append(locale)
            rows = {}
            for key, page in pages.items():
                raw = locale_files.get(page["text"])
                title = words.get(page["title"])
                if isinstance(title, str) and title.strip() and title.isprintable() and len(title) <= 120:
                    rows[f"{key}.title.bin"] = title
                if raw:
                    body = prose(raw.decode("utf-8-sig"))
                    if body:
                        rows[f"{key}.0.bin"] = body
            if rows:
                result["locales"][locale] = rows
    return result


def module(book):
    normalized = json.dumps(book["text"], sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode()
    digest = hashlib.sha256(normalized).hexdigest()
    lines = ["// Generated by scripts/port_books.py. Local text SHA-256 " + digest,
             "use moddedmc_api::guide::{Book, Entry};", "", "#[rustfmt::skip]",
             "pub(crate) static BOOK: Book = Book {", f'    id: {literal(book["id"])},',
             f'    separate_index: {str(book["separate_index"]).lower()},', "    entries: &["]
    for key, entry in book["entries"].items():
        lines.append(f'        Entry {{ path: {literal(key)}, title: {literal(entry["title"])}, '
                     f'parent: {literal(entry["parent"])}, requires: {literal(entry["requires"])}, '
                     f'links: &{literal(entry["links"])} }},')
    return ("\n".join([*lines, "    ],", "};", ""])).encode()


def summary(book):
    pages = book["entries"]
    return dict(pages=len(pages), links=sum(len(v["links"]) for v in pages.values()),
                gated=sum(bool(v["requires"]) for v in pages.values()), visual_fields=book["visuals"])


def resources(book):
    folder = "data/" + book["id"].replace(":", "/")
    rows = {f"{folder}/{key}.0.bin": base64.b64encode(body.encode()).decode()
            for key, body in book["text"].items() if body}
    for locale, files in book.get("locales", {}).items():
        for key, body in files.items():
            rows[f"{folder}/locales/{locale}/{key}"] = base64.b64encode(body.encode()).decode()
    return rows


def scenario(book, policy, package, item, research):
    """Open every release entry and prove the local text reached the dialog."""
    if not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", package) or not identifier(package):
        raise ValueError("invalid package")
    location(item)
    lines = [f"mods target/mods/{package}.mmc", "start", "cmd difficulty peaceful", "botstart reader",
             r"await 30 \[bot\] joined as reader", "cmd gamemode survival reader",
             f"cmd item replace entity reader hotbar.0 with {item}", "bot hotbar 0",
             f"await-cmd 8 Found 1 matching item && clear reader {item} 0",
             "bot use-item main", r"await 8 \[bot\] dialog: .*" + re.escape(book["entries"]["root"]["title"])]
    levels = {}
    for entry in book["entries"].values():
        if entry["requires"]:
            region, category = entry["requires"].rsplit("_", 1)
            levels[region] = max(levels.get(region, 0), policy["categories"].index(category) + 1)
    if levels:
        if not research or not re.fullmatch("[A-Za-z][A-Za-z0-9_]*", research[1]):
            raise ValueError("supply the reviewed --research ITEM FIELD to unlock chapters")
        unlock, field = research
        location(unlock)
        for region, count in sorted(levels.items()):
            lines.append(f'cmd item replace entity reader weapon.offhand with {unlock}'
                         f'[minecraft:custom_data={{{field}:"{region}"}}] {count}')
            lines.append(f"await-cmd 8 Found {count} matching item && clear reader {unlock} 0")
            for remaining in reversed(range(count)):
                lines.append("bot use-item off")
                reply = f"Found {remaining} matching item" if remaining else "No items were found"
                lines.append(f"await-cmd 8 {reply} && clear reader {unlock} 0")
    for key, entry in book["entries"].items():
        # The protocol bot prints printable ASCII. Do not mistake a title or a fallback for prose.
        marker = re.search(r"[A-Za-z][a-zA-Z ,'.-]{12,32}", book["text"][key][:180])
        if not marker or not entry["title"].isascii():
            raise ValueError(f"{key}: no printable title or first-page sample")
        lines.extend([f'bot click {book["id"]}/entry/{key}',
                      r"await 8 \[bot\] dialog: (?=.*title " + re.escape(entry["title"]) +
                      r").*contents .*" + re.escape(marker[0].strip())])
    lines.extend([f"await-cmd 8 Found 1 matching item && clear reader {item} 0",
                  r"reject (?i)panicked|trapped|\[bot\] error", "bot quit", "stop"])
    return ("\n".join(lines) + "\n").encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--port", required=True, type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true")
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--pack", action="store_true", help="emit verified local resources for pack-mod")
    mode.add_argument("--scenario", type=Path, help="write a local all-entry text check")
    parser.add_argument("--item", help="book item ID for the scenario")
    parser.add_argument("--research", nargs=2, metavar=("ITEM", "FIELD"), help="unlock one level per item use")
    parser.add_argument("--optional", action="store_true", help="allow an asset pack without this book")
    args = parser.parse_args()
    try:
        rules = safe_path(args.port / "book-rules.json")
        policy = decode(rules.read_bytes(), rules)[0]
        localized_sha = None
        if args.pack and policy.get("layout") == "entities":
            lock = args.port / "module-lock.json"
            if lock.is_file():
                lock = safe_path(lock)
                localized_sha = verified_locale_source(args.archive, policy, decode(lock.read_bytes(), lock)[0])
        book = select(args.archive, policy, optional=args.optional and args.pack, localized_sha=localized_sha)
        if book is None:
            print("{}")
            return 0
        output = args.port / OUTPUT
        changes = changed_files({output: module(book)}, {}, args.write)
        if args.pack:
            if changes:
                raise ValueError(f"{output}: book content differs from the reviewed module")
            for locale in book.get("unavailable_locale_labels", []):
                print(f"guide {locale}: malformed optional labels; using English titles", file=sys.stderr)
            print(json.dumps(resources(book), separators=(",", ":")))
            return 0
        if args.scenario:
            from port_probe import package_name
            if args.scenario.suffix != ".txt" or args.scenario.exists():
                raise ValueError("choose a new .txt scenario")
            if changes:
                raise ValueError("verify the generated module before testing entries")
            raw = scenario(book, policy, package_name(args.port), args.item, args.research)
            write_files({args.scenario: raw})
        print(json.dumps(dict(summary(book), changed=bool(changes))))
        if args.write:
            write_files(changes)
        return int(args.check and bool(changes))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
