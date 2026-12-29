"""Read a stopped Wraith scenario's transcript. Does not launch a game or render audio."""
import argparse
import hashlib
import re
from pathlib import Path

EXPECTED = {
    "IdleSound": "minecraft:entity.sheep.ambient",
    "HurtSound": "minecraft:entity.pig.hurt",
    "DeathSound": "minecraft:entity.cow.death",
}
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9a-fA-F]{64}) quark\.mmc")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])")
DATA = re.compile(r"(?:[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?\s+INFO\s+)?(.+?) has the following entity data: (.+)")
FENCE = re.compile(r"(?:[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?\s+INFO\s+)?(?:\[Not Secure\]\s+)?\[Server\] (WW_[A-Z]+)")
HEALTH = re.compile(r"(?:0|[1-9][0-9]*)(?:\.[0-9]+)?f")
CHEST_LOG = re.compile(r"[0-9]{2}:[0-9]{2}:[0-9]{2}  INFO moddedmc: registered content block quark:trapped_[a-z0-9_]+_chest \(24 states\)")
FAIL = re.compile(r"panicked|failed to register|\[bot\] error|moddedmc: (?:using local |cannot read local asset JAR)", re.I)
STORAGE_FAILURES = (
    "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
    "Failed to join map save task:", "Failed to join map save task during shutdown:",
    "Failed flushing chunk data:", "Failed flushing entity data:", "Failed flushing due regions:",
    "Failed syncing idle regions:", "Failed writing Chunk to disk ", "Failed writing region file:",
)


def require(value, why):
    if not value:
        raise ValueError(why)


def saved_voice(value):
    """Read this specific fastnbt named-root compound of three strings, not general NBT."""
    token = re.fullmatch(r"\[B; (-?[0-9]+b(?:, -?[0-9]+b){0,255})\]", value)
    require(token, "missing or oversized saved voice")
    numbers = [int(part[:-1]) for part in token[1].split(", ")]
    require(all(-128 <= n <= 127 for n in numbers), "invalid signed byte")
    raw = bytes(n & 255 for n in numbers)
    off = 0

    def take(n):
        nonlocal off
        require(n <= len(raw) - off, "truncated saved voice")
        result = raw[off:off + n]
        off += n
        return result

    def name():
        return take(int.from_bytes(take(2), "big")).decode("ascii")

    require(take(1) == b"\x0a" and name() == "", "wrong saved voice root")
    fields = {}
    while True:
        tag = take(1)
        if tag == b"\x00":
            break
        require(tag == b"\x08", "expected voice string tag")
        key = name()
        require(key in EXPECTED and key not in fields, "unexpected or duplicate voice key")
        fields[key] = name()
    require(off == len(raw) and fields == EXPECTED, "wrong saved voice fields or trailing data")
    return fields


def verify(raw):
    lines = raw.removeprefix("\ufeff").splitlines()
    for line in lines:
        require(not FAIL.search(line) and not any(s in line for s in STORAGE_FAILURES)
                and ("trapped" not in line.lower() or CHEST_LOG.fullmatch(line)),
                "native, packaging or bot failure")
        if line.startswith("[mods] SHA256"):
            require(PACKAGE.fullmatch(line), "unexpected package or malformed package line")
        if line.startswith("[scenario] packaged-assets-only="):
            require(BOOT.fullmatch(line), "malformed pack-only boot")
    packages = [(i, m[1].lower()) for i, line in enumerate(lines)
                if (m := PACKAGE.fullmatch(line))]
    boots = [(i, m[1]) for i, line in enumerate(lines) if (m := BOOT.fullmatch(line))]
    stops = [(i, line) for i, line in enumerate(lines) if line.startswith("[scenario] normal-stop exit-code=")]
    require(len(packages) == len(boots) == len(stops) == 2
            and packages[0][1] == packages[1][1]
            and [m for _, m in boots] == ["1", "2"]
            and all(m == "[scenario] normal-stop exit-code=0" for _, m in stops),
            "missing two clean matching package boots")
    require(packages[0][0] < boots[0][0] < stops[0][0] < packages[1][0]
            < boots[1][0] < stops[1][0], "overlapping or reordered boots")
    uuids = []
    for arm, ((start, _), (end, _)) in enumerate(zip(boots, stops)):
        entries = [(i, m[1], m[2]) for i in range(start + 1, end)
                   if (m := DATA.fullmatch(lines[i])) and m[2].startswith(("[I;", "[B;"))]
        require(len(entries) == 2 and entries[0][1] == entries[1][1], "missing paired UUID and state")
        uuid = re.fullmatch(r"\[I; (-?[0-9]+(?:, -?[0-9]+){3})\]", entries[0][2])
        require(uuid, "missing complete UUID")
        parts = tuple(map(int, uuid[1].split(", ")))
        require(all(-2**31 <= n < 2**31 for n in parts), "UUID word outside i32")
        uuids.append(parts)
        saved_voice(entries[1][2])
        actor = entries[1][1]
        state = entries[1][0]
        fences = [(i, m[1]) for i in range(state + 1, end) if (m := FENCE.fullmatch(lines[i]))]
        expected = ["WW_LETHAL", "WW_GONE"] if arm else ["WW_MAGIC", "WW_DIRECT"]
        require([name for _, name in fences] == expected, "missing or repeated action fences")
        first, second = [i for i, _ in fences]
        event = "[bot] sound: entity.cow.death" if arm else "[bot] sound: entity.pig.hurt"
        sounds = [i for i in range(state + 1, end) if lines[i] == event]
        wrong = {"[bot] sound: entity.cow.hurt", "[bot] sound: entity.pig.death"}
        require(not any(line in wrong for line in lines[first + 1:end]), "alternate voice observed")
        if arm:
            require(len(sounds) == 1 and first < sounds[0] < second, "missing distinct lethal event")
        else:
            hp = [(i, float(m[2][:-1])) for i in range(state + 1, end)
                  if (m := DATA.fullmatch(lines[i])) and m[1] == actor and HEALTH.fullmatch(m[2])]
            # The fire-immunity probe may poll, but must finish at exactly 20 before either measured hit.
            initial = [(i, value) for i, value in hp if i < first]
            later = [(i, value) for i, value in hp if i > first]
            require(initial and initial[-1][1] == 20 and len(later) == len(sounds) == 2,
                    "missing individual health or event observations")
            (m_i, m_hp), (p_i, p_hp) = later
            require(first < sounds[0] < m_i < second < sounds[1] < p_i
                    and 20 > m_hp > p_hp > 0, "events not bracketed by distinct accepted hits")
    require(uuids[0] == uuids[1], "Wraith UUID changed after restart")
    return packages[0][1]


def verify_run(run):
    config = Path(__file__).with_name("config.json").read_bytes()
    require((run / "config/quark/wraiths.json").read_bytes() == config, "wrong staged configuration")
    digest = verify((run / "scenario.log").read_text(encoding="utf-8-sig"))
    h = hashlib.sha256()
    with (run / "mods/quark.mmc").open("rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            h.update(chunk)
    require(h.hexdigest() == digest, "wrong staged Quark package")
    return digest


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path)
    try:
        print("Wraith saved voice and packet receipt:", verify_run(parser.parse_args().run))
    except (ValueError, OSError) as error:
        parser.exit(1, f"Wraith receipt refused: {error}\n")
