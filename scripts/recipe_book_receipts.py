"""Validate the three actual mixed recipe display receipt lines.

scenario.ps1 writes raw process lines to scenario.log. Its "  ok:" summaries
are printed separately to stdout; the caller must choose the matching format.
This validates reported inbound display IDs and ordering, not full entry bytes,
menu payment, restart, or graphical proof.
"""
import argparse
from pathlib import Path
import re

MAX_LOG_BYTES = 32 * 1024 * 1024
PREFIX = b"[bot] observed incremental recipe display "
RECEIPT = re.compile(rb"\[bot\] observed incremental recipe display ([0-9]{1,10}) type ([0-9]{1,2})")
HOSTED_TIMESTAMP = re.compile(rb"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z ")
ANSI_COLOR = re.compile(rb"\x1b\[[0-9;]*m")


def verify_mixed_selection(log, *, runner_stdout=False):
    if len(log) > MAX_LOG_BYTES:
        raise ValueError("recipe receipt log exceeds 32 MiB")
    observed = []
    for line in log.removeprefix(b"\xef\xbb\xbf").splitlines():
        if runner_stdout:
            # Match only actual runner acknowledgement lines, not its commands,
            # echoed script, or arbitrary raw process text in the hosted log.
            line = HOSTED_TIMESTAMP.sub(b"", ANSI_COLOR.sub(b"", line), count=1)
            if not line.startswith(b"  ok: "):
                continue
            line = line[len(b"  ok: "):]
        if not line.startswith(PREFIX):
            continue
        match = RECEIPT.fullmatch(line)
        if match is None:
            raise ValueError("malformed observed recipe display receipt")
        display, kind = map(int, match.groups())
        if display > 0x7fffffff:
            raise ValueError("recipe display ID exceeds signed VarInt range")
        observed.append((display, kind))
        if len(observed) > 3:
            raise ValueError("unexpected extra observed recipe display receipt")
    if [kind for _, kind in observed] != [3, 0, 2]:
        raise ValueError(f"expected exactly the stonecutter/craft/furnace receipts, got {observed}")
    stone, craft, smelt = [display for display, _ in observed]
    if not stone < smelt < craft:
        raise ValueError(f"expected earlier stonecutting/cooking display order, got {observed}")
    return stone, smelt, craft


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path,
                        help="raw scenario.log, or captured runner stdout with --runner-stdout")
    parser.add_argument("--runner-stdout", action="store_true",
                        help="choose actual runner '  ok:' acknowledgement lines instead of raw bot lines")
    args = parser.parse_args()
    try:
        with args.log.open("rb") as stream:
            stone, smelt, craft = verify_mixed_selection(
                stream.read(MAX_LOG_BYTES + 1), runner_stdout=args.runner_stdout)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(f"Actual received display IDs: earlier stonecutter={stone}, furnace={smelt}, later shapeless={craft}")


if __name__ == "__main__":
    main()
