"""Build an exclusive local illustrated Animal Dictionary package."""
import argparse
import json
from pathlib import Path

from alexs_dictionary import book_art, finish

p = argparse.ArgumentParser()
for name in ("input", "output", "citadel", "source", "jar"):
    p.add_argument("--" + name, type=Path, required=True)
p.add_argument("--expect-models", type=int,
               help="fail if the private package's rig inventory changed")
a = p.parse_args()
atlases, extra = book_art(a.citadel)
layout = dict(version=2, title="Animal Dictionary", width=390, height=194,
              color=0x606B26, atlases=atlases, tabs=[], lists=[], labels=[],
              layers=[], controls=[],
              book=dict(links=[], models=[], portraits={}))

print(json.dumps(finish(a, layout, extra), sort_keys=True))
