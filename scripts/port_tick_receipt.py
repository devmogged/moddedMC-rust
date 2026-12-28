"""Verify actual integer countdown observations in a captured scenario runner receipt.

The scenario still owns the real setup, actions, entity identity, and server assertions.
This helper pairs each exact requested data-get command with its own acknowledgement
so tolerance windows cannot be mistaken for a measured tick delta or saved value.
"""
import argparse
import re
from pathlib import Path

MAX_RECEIPT_BYTES = 16 << 20
MAX_OBSERVATIONS = 128
INT_DATA = re.compile(r"^  ok: .*following entity data: (-?\d+)$")
SGR = re.compile(r"\x1b\[[0-9;]*m")


def observations(text, command):
    if (not isinstance(command, str) or len(command) > 512 or not command.startswith("data get entity ")
            or "\n" in command or "\r" in command):
        raise ValueError("expected an exact single entity data-get command")
    values, pending = [], False
    for raw in text.splitlines():
        line = SGR.sub("", raw)
        if line.startswith("> "):
            if pending:
                raise ValueError("requested observation has no associated acknowledgement")
            prompt, separator, actual = line.partition(" && ")
            pending = bool(separator and prompt.startswith("> await-cmd ") and actual == command)
        elif pending and line.startswith("  ok:"):
            match = INT_DATA.fullmatch(line)
            if match is None:
                raise ValueError("requested observation did not return an integer")
            values.append(int(match[1]))
            if len(values) > MAX_OBSERVATIONS:
                raise ValueError("too many observations")
            pending = False
    if pending:
        raise ValueError("last requested observation has no associated acknowledgement")
    return values


def check_countdown(values, ticks, *, unchanged=False):
    if (len(values) != 4 or any(type(value) is not int for value in values)
            or type(ticks) is not int or ticks <= 0):
        raise ValueError("expected four readings and a positive tick interval")
    before, after, restored, expired = values
    if unchanged:
        if before <= 0 or values != [before] * 4:
            raise ValueError("expected unchanged positive legacy timer")
    elif not (before - after == ticks and 0 < restored <= after and expired == 0):
        raise ValueError("incorrect measured tick delta, persisted timer, or expiry")
    return values


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("receipt", type=Path)
    parser.add_argument("--command", required=True)
    parser.add_argument("--ticks", type=int, required=True)
    parser.add_argument("--unchanged", action="store_true")
    args = parser.parse_args()
    try:
        with args.receipt.open("rb") as source:
            data = source.read(MAX_RECEIPT_BYTES + 1)
        if len(data) > MAX_RECEIPT_BYTES:
            raise ValueError("receipt exceeds the fixed input bound")
        values = check_countdown(observations(data.decode("utf-8"), args.command),
                                 args.ticks, unchanged=args.unchanged)
        print(f"{args.command}: {values}")
    except (OSError, UnicodeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
