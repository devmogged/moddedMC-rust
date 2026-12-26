"""Read only the future isolated runner's normalized log; no game or world access."""
import argparse
import hashlib
import re
from pathlib import Path

MAX_BYTES = 16 * 1024 * 1024
PREFIX = "PORTAL615_"
JOIN = re.compile(r"^\[bot\] joined as ([A-Za-z0-9_]+) at .+$")
CHAT = re.compile(r"^\[bot\] chat: (PORTAL615_[A-Z0-9_]+)$")
ERROR = re.compile(r"panicked|\[bot\] error:|failed to load datapack|unknown dimension", re.I)
SESSIONS = (
    ("portal_a", ("A_GEOMETRY", "A_SOURCE", "A_ARRIVAL", "A_CUSTODY")),
    ("portal_b", ("B_GEOMETRY", "B_SOURCE", "B_ARRIVAL", "B_CUSTODY")),
    ("portal_c", ("C_GEOMETRY", "C_SOURCE", "C_ARRIVAL", "C_CUSTODY")),
    ("portal_a", ("A_COLD",)),
    ("portal_b", ("B_COLD",)),
    ("portal_c", ("C_COLD",)),
    ("portal_reuse", ("R_SOURCE", "R_ARRIVAL", "R_CUSTODY")),
)
EXPECTED = tuple(
    event
    for name, markers in SESSIONS
    for event in (("join", name), *(("chat", PREFIX + marker) for marker in markers))
)


def verify(data):
    if not 0 < len(data) <= MAX_BYTES:
        raise ValueError("empty or oversized portal receipt")
    text = data.decode("utf-8")
    if "\x00" in text:
        raise ValueError("NUL in normalized portal log")
    observed = []
    for line in text.splitlines():
        if ERROR.search(line):
            raise ValueError("runner or bot error in portal log")
        join = JOIN.fullmatch(line)
        chat = CHAT.fullmatch(line)
        if join:
            observed.append(("join", join.group(1)))
        elif chat:
            observed.append(("chat", chat.group(1)))
        elif line.startswith("[bot] joined as ") or (line.startswith("[bot] chat: ") and PREFIX in line):
            raise ValueError("malformed portal receipt line")
        if len(observed) > len(EXPECTED):
            raise ValueError("unexpected extra portal receipt")
    if tuple(observed) != EXPECTED:
        raise ValueError("missing, reordered, stale or incorrect portal receipt")
    return {"sessions": len(SESSIONS), "markers": len(EXPECTED) - len(SESSIONS),
            "sha256": hashlib.sha256(data).hexdigest()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("raw_log", type=Path)
    args = parser.parse_args()
    try:
        if not args.raw_log.is_file() or args.raw_log.is_symlink():
            raise ValueError("expected owned regular normalized scenario log")
        with args.raw_log.open("rb") as stream:
            data = stream.read(MAX_BYTES + 1)
        result = verify(data)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
    print(f"portal receipt: {result['sessions']} sessions, {result['markers']} ordered conditional markers, SHA256={result['sha256']}")
    print("Requires the exact successful scenario and artifact receipts; not a world scan or performance proof.")


if __name__ == "__main__":
    main()
