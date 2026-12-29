"""Offline audit of literal own-repository latest-release download links.

Supply a saved GitHub releases/latest JSON response. No network calls, asset
downloads, release changes, or claim that that saved metadata is still live.
"""

import argparse
from collections import defaultdict
from datetime import datetime
import json
import os
from pathlib import Path
import re
import sys
from urllib.parse import quote, unquote_to_bytes

REPO = "devmogged/moddedMC-rust"
API = f"https://api.github.com/repos/{REPO}/releases"
WEB = f"https://github.com/{REPO}/releases"
TAG = re.compile(r"v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)")
LINK = re.compile(
    rf"(?P<scheme>https?)://github\.com/{re.escape(REPO)}/"
    r"(?P<route>releases/latest/download/)",
    re.IGNORECASE,
)
# Parentheses delimit actual parenthesized prose/Markdown destinations only.
# A URL-only quoted value or autolink has its own complete closing delimiter.
MARKUP_END = re.compile(r"""[\s<>"'\x60)]""")
SOURCE_END = re.compile(r"""[\s<>"'\x60]""")
DOC_SUFFIXES = {".md", ".mdx", ".html"}
SCOPES = (
    ("README.md", None),
    ("docs", DOC_SUFFIXES),
    ("engine/moddedmc-host/src", {".rs"}),
    ("agent/src", {".rs"}),
    ("app/src-tauri/src", {".rs"}),
    ("app/src-tauri/tauri.conf.json", None),
)
MAX_FILE = 4 * 1024 * 1024
MAX_TOTAL = 64 * 1024 * 1024
MAX_FILES = 10_000
MAX_DIRS = 4_096
MAX_ASSETS = 512


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"duplicate release metadata key: {key}")
        result[key] = value
    return result


def read_bounded(path, limit=MAX_FILE):
    require(path.is_file() and not path.is_symlink(), f"expected plain file: {path}")
    with path.open("rb") as source:
        data = source.read(limit + 1)
    require(len(data) <= limit, f"input exceeds size bound: {path}")
    return data


def asset_name(name):
    require(isinstance(name, str), "asset name must be a string")
    require(
        0 < len(name.encode("utf-8")) <= 255
        and name == name.strip()
        and name not in {".", ".."}
        and not any(char in "/\\" or ord(char) < 32 or ord(char) == 127 for char in name),
        f"unsafe asset name: {name!r}",
    )
    return name


def decode_asset(token):
    # Require one canonical URL component, not a path, query, fragment,
    # placeholder, double-encoded traversal, or an unescaped space.
    name = asset_name(unquote_to_bytes(token).decode("utf-8"))
    require("%" not in name and quote(name, safe="") == token, f"noncanonical asset URL component: {token!r}")
    return name


def latest_assets(metadata):
    require(isinstance(metadata, dict), "expected a complete releases/latest metadata object")
    release_id = metadata.get("id")
    require(type(release_id) is int and release_id > 0, "invalid release ID")
    tag = metadata.get("tag_name")
    require(isinstance(tag, str) and TAG.fullmatch(tag), "expected a stable project release tag")
    require(metadata.get("draft") is False and metadata.get("prerelease") is False,
            "latest metadata must identify a published stable release")
    published = metadata.get("published_at")
    require(isinstance(published, str), "missing published release timestamp")
    datetime.strptime(published, "%Y-%m-%dT%H:%M:%SZ")
    release_url = f"{API}/{release_id}"
    require(
        metadata.get("url") == release_url
        and metadata.get("assets_url") == f"{release_url}/assets"
        and metadata.get("html_url") == f"{WEB}/tag/{tag}",
        "release metadata does not identify the expected repository and tag",
    )
    assets = metadata.get("assets")
    require(isinstance(assets, list) and len(assets) <= MAX_ASSETS, "missing or oversized release assets array")
    names = set()
    ids = set()
    for asset in assets:
        require(isinstance(asset, dict), "invalid release asset entry")
        name = asset_name(asset.get("name"))
        identity = asset.get("id")
        size = asset.get("size")
        require(type(identity) is int and identity > 0 and identity not in ids, f"invalid or duplicate asset ID: {name}")
        require(name not in names, f"duplicate release asset: {name}")
        require(asset.get("state") == "uploaded" and type(size) is int and size > 0,
                f"asset not fully uploaded and nonempty: {name}")
        require(asset.get("browser_download_url") == f"{WEB}/download/{tag}/{quote(name, safe='')}",
                f"asset download URL does not match its release and name: {name}")
        ids.add(identity)
        names.add(name)
    return tag, names


def checked_scope(root, rel):
    path = root
    for segment in Path(rel).parts:
        path /= segment
        require(not path.is_symlink(), f"symlink in release link audit scope: {path.relative_to(root)}")
    return path


def walk_error(error):
    raise error


def source_paths(root):
    dirs_seen = 0
    files_seen = 0
    for relative, suffixes in SCOPES:
        scoped = checked_scope(root, relative)
        if suffixes is None:
            paths = [scoped]
        else:
            require(scoped.is_dir(), f"missing source scope: {relative}")
            paths = []
            for directory, directories, files in os.walk(scoped, onerror=walk_error, followlinks=False):
                dirs_seen += 1
                require(dirs_seen <= MAX_DIRS, "release link source directory bound exceeded")
                directories.sort()
                for name in directories:
                    require(not (Path(directory) / name).is_symlink(), f"symlink in source scope: {name}")
                for name in sorted(files):
                    path = Path(directory) / name
                    if path.suffix.lower() in suffixes:
                        paths.append(path)
                        require(len(paths) + files_seen <= MAX_FILES, "release link source file bound exceeded")
        for path in paths:
            files_seen += 1
            require(files_seen <= MAX_FILES, "release link source file bound exceeded")
            yield path


def url_component(line, match):
    # A URL occupying a quoted value, inline-code span, or angle autolink
    # must be validated through its complete delimiter. Do not truncate it at
    # whitespace or a parenthesis that occurs *inside* that value. A link in
    # a longer prose message remains a whitespace-delimited URL token.
    before = line[:match.start()].rstrip()
    opener = before[-1:]
    remainder = line[match.end():]
    if opener in ('"', "'", "`", "<"):
        closer = ">" if opener == "<" else opener
        limit = remainder.find(closer)
        require(limit >= 0, "unterminated URL literal")
        return remainder[:limit]
    if before.endswith("]("):
        limit = remainder.find(")")
        require(limit >= 0, "unterminated Markdown link destination")
        destination = remainder[:limit].rstrip()
        # Conventional Markdown permits a quoted title after the destination.
        # Arbitrary remaining text is not a valid URL/title boundary.
        with_title = re.fullmatch(r"""(\S+)\s+(?:"[^"]*"|'[^']*')""", destination)
        return with_title.group(1) if with_title else destination
    end = MARKUP_END if opener == "(" else SOURCE_END
    return end.split(remainder, maxsplit=1)[0]


def references(root):
    root = root.resolve(strict=True)
    require(root.is_dir(), "expected repository directory")
    refs = defaultdict(list)
    total = 0
    for path in source_paths(root):
        data = read_bounded(path)
        total += len(data)
        require(total <= MAX_TOTAL, "release link source byte bound exceeded")
        for number, line in enumerate(data.decode("utf-8").splitlines(), 1):
            location = f"{path.relative_to(root).as_posix()}:{number}"
            for match in LINK.finditer(line):
                require(match.group("scheme").lower() == "https" and match.group("route") == "releases/latest/download/",
                        f"{location}: noncanonical latest-release URL")
                try:
                    name = decode_asset(url_component(line, match))
                except (UnicodeError, ValueError) as error:
                    raise ValueError(f"{location}: {error}") from error
                refs[name].append(location)
    return refs


def audit(root, metadata, required=()):
    tag, names = latest_assets(metadata)
    refs = references(root)
    explicit = {asset_name(name) for name in required}
    missing = sorted((set(refs) | explicit) - names)
    if missing:
        details = []
        for name in missing:
            origins = refs.get(name, []) + (["explicit requirement"] if name in explicit else [])
            details.append(f"{name}: {', '.join(origins)}")
        raise ValueError(f"missing uploaded assets in saved latest {tag}: " + "; ".join(details))
    return tag, refs, explicit


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1],
                        help="trusted complete repository checkout")
    parser.add_argument("--latest-release", type=Path, required=True,
                        help="saved GitHub releases/latest metadata JSON (not an asset)")
    parser.add_argument("--require-asset", action="append", default=[],
                        help="extra asset name required even when no checked-in URL points to it")
    args = parser.parse_args(argv)
    try:
        metadata = json.loads(read_bounded(args.latest_release).decode("utf-8"), object_pairs_hook=unique_object)
        tag, refs, required = audit(args.root, metadata, args.require_asset)
    except (OSError, UnicodeError, ValueError) as error:
        print(f"release link audit: {error}", file=sys.stderr)
        return 1
    print(f"Saved latest {tag}: {len(refs)} distinct referenced assets in "
          f"{sum(len(locations) for locations in refs.values())} literal links; "
          f"{len(required)} explicit asset requirements present.")
    print("Metadata membership only; no live URL response, digest, or compatibility check.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
