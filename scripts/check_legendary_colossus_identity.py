"""Verify the four actual Colossus UUID receipts in the wake scenario stdout."""

import argparse
import re
from pathlib import Path

QUERY = re.compile(
    r"^> await-cmd 8 .+ && data get entity @e\[tag=sleeper,limit=1\] UUID$"
)
VALUE = re.compile(
    r"^  ok: .+ has the following entity data: "
    r"\[I;\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)\]$"
)
MAX_LOG_BYTES = 32 * 1024 * 1024


def verify(text):
    """Require exactly one receipt per actual start/stop and the same signed UUID."""
    receipts = []
    active = pending = False
    identity_seen = False
    for line in text.splitlines():
        if line.startswith("> "):
            if pending:
                raise ValueError("missing UUID receipt before the next command")
            if line == "> start":
                if active:
                    raise ValueError("nested world start")
                active = True
                identity_seen = False
            elif line == "> stop":
                if not active or not identity_seen:
                    raise ValueError("world stopped without one UUID receipt")
                active = False
            elif QUERY.fullmatch(line):
                if not active or identity_seen:
                    raise ValueError("unexpected duplicate or out-of-boot query")
                pending = True
            continue
        match = VALUE.fullmatch(line)
        if match is None:
            continue
        if not active or not pending:
            raise ValueError("UUID receipt is not associated with the exact query")
        identity = tuple(int(value) for value in match.groups())
        if not any(identity) or not all(-(2**31) <= value < 2**31 for value in identity):
            raise ValueError("invalid UUID integer array")
        receipts.append(identity)
        pending = False
        identity_seen = True
    if active or pending or len(receipts) != 4 or len(set(receipts)) != 1:
        raise ValueError("expected the same nonzero UUID in four completed boots")
    return receipts[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scenario_stdout", type=Path)
    args = parser.parse_args()
    if args.scenario_stdout.stat().st_size > MAX_LOG_BYTES:
        parser.error("scenario output exceeds the bounded reader")
    try:
        identity = verify(args.scenario_stdout.read_text(encoding="utf-8"))
    except ValueError as error:
        parser.error(str(error))
    print(f"Colossus UUID {identity} confirmed across four actual boot receipts")


if __name__ == "__main__":
    main()
