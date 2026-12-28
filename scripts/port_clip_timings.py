"""Verify explicitly selected one-shot animation lengths (declared seconds, 20 Hz).

Use only an explicitly provided, local release with a reviewed SHA-256 pin.
The TOML profile contains sha256, namespace and [clips] mapping a safe
Rust key to [relative animation resource, literal clip ID].
Example profile entry: owl_idle = ["entity/owl", "rest"]

Example: python scripts/port_clip_timings.py LOCAL.jar reviewed-clips.toml --check timings.rs
Use --rust instead of --check to print the numeric lookup for review.
No assets are exported and no loader, client, media or animation is executed.
This verifies declared one-shot lengths, not actual trigger behavior or speed.
"""

import argparse
import json
import re
import tomllib
import zipfile
from decimal import Decimal, DecimalException, ROUND_CEILING, localcontext
from pathlib import Path

from port_jar import Release, identifier, safe_path, unique


def invalid_number(text):
    raise ValueError(f"invalid animation number {text}")


def duration(clip):
    """Declared length at 20 Hz, rounded up. Reject unknown timing and looping behavior."""
    allowed = {"animation_length", "loop", "bones", "sound_effects", "particle_effects", "timeline"}
    if not isinstance(clip, dict) or clip.get("loop", False) is not False or set(clip) - allowed:
        raise ValueError("not a supported one-shot clip")
    seconds = clip.get("animation_length")
    if not isinstance(seconds, Decimal) or not seconds.is_finite() or seconds <= 0:
        raise ValueError("expected positive animation_length in seconds")
    # Avoid rounding a fractional final tick down or exponent overflow.
    if len(seconds.as_tuple().digits) > 24 or not -24 <= seconds.as_tuple().exponent <= 9:
        raise ValueError("unsupported animation_length precision")
    with localcontext() as context:
        context.prec = 28
        ticks = int((seconds * 20).to_integral_value(rounding=ROUND_CEILING))
    if not 1 <= ticks <= 2**31 - 1:
        raise ValueError("unsupported clip duration")
    return ticks


def selections(profile):
    if set(profile) != {"sha256", "namespace", "clips"}:
        raise ValueError("expected sha256, namespace and clips only")
    digest, namespace, clips = (profile[k] for k in ("sha256", "namespace", "clips"))
    if not isinstance(digest, str) or not re.fullmatch("[a-f0-9]{64}", digest):
        raise ValueError("pin the exact release SHA-256")
    if not isinstance(namespace, str) or not identifier(namespace) or not isinstance(clips, dict) or not clips:
        raise ValueError("expected a resource namespace and named clips")
    result = {}
    for key, pair in clips.items():
        if (not re.fullmatch("[a-z][a-z0-9_]{0,63}", key) or not isinstance(pair, list) or len(pair) != 2
                or not all(isinstance(part, str) for part in pair)):
            raise ValueError(f"invalid clip selection {key!r}")
        resource, clip = pair
        if (not all(identifier(part) for part in resource.split("/"))
                or not re.fullmatch("[A-Za-z0-9_.-]+", clip)):
            raise ValueError(f"expected a relative animation resource and literal clip ID for {key}")
        for folder in ("animations", "geckolib/animations"):
            path = f"assets/{namespace}/{folder}/{resource}.animation.json"
            result.setdefault(path, []).append((key, clip))
    return result


class _Object(list):
    """Keep JSON object pairs distinct from arrays until the clip IDs are selected."""


def _selected_document(raw, selected):
    # A release can have repeated names for animations outside this profile.
    # Never choose between multiple definitions for a requested clip.
    pairs = json.loads(raw.decode("utf-8-sig"), object_pairs_hook=_Object, parse_float=Decimal,
                       parse_int=Decimal, parse_constant=invalid_number)
    if not isinstance(pairs, _Object):
        raise ValueError("expected an animation document")
    root = unique(pairs)
    animations = root.get("animations")
    if not isinstance(animations, _Object):
        raise ValueError("expected an animation map")

    def checked(value):
        if isinstance(value, _Object):
            return unique((k, checked(v)) for k, v in value)
        if isinstance(value, list):
            return [checked(v) for v in value]
        return value

    root["animations"] = unique((key, checked(value)) for key, value in animations if key in selected)
    return root


class ClipVisitor:
    def __init__(self, paths):
        self.paths = paths
        self.found = {}

    def wants_release_member(self, kind, name):
        # Current Release can replay only selected members from its exact
        # verified metadata cache. Cold admission still hashes the release.
        return name in self.paths

    def __call__(self, kind, name, raw):
        if not self.wants_release_member(kind, name):
            return
        data = _selected_document(raw, {clip for _, clip in self.paths[name]})
        if (not isinstance(data, dict) or data.get("format_version") != "1.8.0"
                or not isinstance(data.get("animations"), dict)):
            raise ValueError(f"unsupported animation file {name}")
        for key, clip in self.paths[name]:
            if key in self.found:
                raise ValueError(f"ambiguous legacy and geckolib paths for {key}")
            if clip not in data["animations"]:
                raise ValueError(f"missing {clip} in {name}")
            self.found[key] = duration(data["animations"][clip])


def read(jar, profile):
    visit = ClipVisitor(selections(profile))
    release = Release(jar, visit, normalize=False)
    if release.sha256 != profile["sha256"]:
        raise ValueError("wrong release SHA-256")
    if missing := sorted(profile["clips"].keys() - visit.found.keys()):
        raise ValueError("missing animation resources for: " + ", ".join(missing))
    return dict(sorted(visit.found.items()))

def render(ticks, digest):
    arms = "".join(f'        "{key}" => Some({count}),\n' for key, count in sorted(ticks.items()))
    return (f"// Generated by scripts/port_clip_timings.py from release SHA-256:\n// {digest}\n"
            "pub(super) fn ticks(key: &str) -> Option<u64> {\n    match key {\n"
            + arms + "        _ => None,\n    }\n}\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("fixture", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--rust", action="store_true")
    mode.add_argument("--check", type=Path)
    args = parser.parse_args()
    try:
        profile = tomllib.loads(safe_path(args.fixture).read_text(encoding="utf-8-sig"))
        ticks = read(args.jar, profile)
        source = render(ticks, profile["sha256"])
        if args.rust:
            print(source, end="")
            return
        if args.check and safe_path(args.check).read_text(encoding="utf-8") != source:
            raise ValueError(f"generated clip timings differ from {args.check}")
        print(json.dumps(dict(sha256=profile["sha256"], ticks=ticks, checked=args.check is not None)))
    except (ValueError, OSError, RecursionError, RuntimeError, DecimalException, zipfile.BadZipFile) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
