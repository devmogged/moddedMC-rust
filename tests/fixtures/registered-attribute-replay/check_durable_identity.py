"""Compare the actual UUID snapshots printed by the host, not fixture text."""
from pathlib import Path
import re,sys
lines=Path(sys.argv[1]).read_text().splitlines()
uuids=[tuple(map(int,re.findall(r"-?\d+", m[1]))) for l in lines if (m:=re.search(r"^  ok: .*entity data: \[I;\s*((?:-?\d+,\s*){3}-?\d+)\]",l))]
if len(uuids)!=2 or uuids[0]!=uuids[1] or not any(uuids[0]):
    raise SystemExit(f"expected two identical, non-nil live actor UUIDs, saw {uuids}")
print("Same actual hired actor before and after restart:",uuids[0])
