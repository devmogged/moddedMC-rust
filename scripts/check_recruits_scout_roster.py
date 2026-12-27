"""Verify the team and both tagged guards in each boot of the Scout scenario."""

import re
import sys
from pathlib import Path
from uuid import UUID

ROSTER = re.compile(r"  ok: Team copper has 3 member\(s\): (.+)")
GUARD = re.compile(r"  ok: Villager has the following entity data: \[I; (.+)\]")


def read_guard(value: str) -> UUID:
    fields = [int(part.strip()) for part in value.split(",")]
    if len(fields) != 4:
        raise ValueError("expected a four-integer Minecraft UUID")
    return UUID(bytes=b"".join(n.to_bytes(4, "big", signed=True) for n in fields))


def check(text: str) -> None:
    observations = []
    for line in text.splitlines():
        if m := ROSTER.fullmatch(line):
            members = {s.strip() for s in m[1].split(",")}
            if len(members) != 3 or "bob" not in members:
                raise ValueError(f"wrong copper roster: {members}")
            observations.append({UUID(s) for s in members - {"bob"}})
        elif m := GUARD.fullmatch(line):
            observations.append(read_guard(m[1]))
    if len(observations) != 6:
        raise ValueError("expected team, north guard, south guard on both boots")
    roster, north, south, next_roster, next_north, next_south = observations
    if not (
        north != south
        and roster == {north, south}
        and (roster, north, south) == (next_roster, next_north, next_south)
    ):
        raise ValueError("the two released guards did not retain their identities and team")


if __name__ == "__main__":
    check(Path(sys.argv[1]).read_text(encoding="utf-8"))
    print("Both released guards are the same two copper-team members after restart.")
