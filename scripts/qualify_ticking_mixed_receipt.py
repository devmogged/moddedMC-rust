"""Check the actual command-owned native furnace clock observations in the ticking transfer scenario."""
import argparse
from pathlib import Path
import re

MAX_RECEIPT_BYTES = 16 << 20
COOK = "data get block 1027 300 1025 cooking_time_spent"
FUEL = "data get block 1027 300 1025 lit_time_remaining"
SHORT = re.compile(r"^  ok: .*block data: (-?\d+)s$")
SGR = re.compile(r"\x1b\[[0-9;]*m")


def observations(text, command):
    values, pending = [], False
    for raw in text.splitlines():
        line = SGR.sub("", raw)
        if line.startswith("> "):
            if pending:
                raise ValueError("Missing native timer acknowledgement")
            prompt, separator, actual = line.partition(" && ")
            pending = bool(separator and prompt.startswith("> await-cmd ") and actual == command)
        elif pending and line.startswith("  ok:"):
            match = SHORT.fullmatch(line)
            if not match:
                raise ValueError("Native timer did not return an exact short")
            values.append(int(match[1]))
            if len(values) > 2:
                raise ValueError("Unexpected extra timer observation")
            pending = False
    if pending or len(values) != 2:
        raise ValueError("Expected exactly two command-owned native timer readings")
    return values


def check(text):
    cook = observations(text, COOK)
    fuel = observations(text, FUEL)
    if not (cook[0] > 0 and cook[1] == cook[0] + 1 and fuel[0] > 1 and fuel[1] == fuel[0] - 1):
        raise ValueError("The real native clocks did not advance exactly one tick through the transfer")
    return cook, fuel


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("receipt", type=Path)
    args = parser.parse_args()
    try:
        with args.receipt.open("rb") as source:
            data = source.read(MAX_RECEIPT_BYTES + 1)
        if len(data) > MAX_RECEIPT_BYTES:
            raise ValueError("Native timer receipt exceeds bounds")
        cook, fuel = check(data.decode("utf-8"))
        print(f"Exact active furnace clocks, one tick through mixed transfer: cook {cook}; fuel {fuel}")
    except (OSError, UnicodeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
