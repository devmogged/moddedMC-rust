"""Flatten the released heat-pipe multipart model into vanilla state models.

Usage: py -3 mods/create-new-age/generate_thermal_models.py exact-release.jar
The released New Age art is BSD-3-Clause; preserve its license and credits.
"""
import copy
import json
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).parent / "resources"
DIR = "assets/create_new_age/models/block/heat_pipe"
FACES = ["down", "up", "north", "south", "west", "east"]
NORMALS = [(0,-1,0),(0,1,0),(0,0,-1),(0,0,1),(-1,0,0),(1,0,0)]
# Local face texture axes, before rotation.
U = [(1,0,0),(1,0,0),(-1,0,0),(1,0,0),(0,0,1),(0,0,-1)]
V = [(0,0,-1),(0,0,1),(0,-1,0),(0,-1,0),(0,-1,0),(0,-1,0)]
ROTATIONS = [(2,0),(0,0),(1,0),(1,2),(1,3),(1,1)]


def rotate(vec, rx, ry):
    x,y,z=vec
    for _ in range(rx):
        y,z=z,-y
    for _ in range(ry):
        x,z=-z,x
    return x,y,z


def point(p, rx, ry):
    return [v+8 for v in rotate([v-8 for v in p],rx,ry)]


def neg(v):
    return tuple(-x for x in v)


def arm(elements, rx, ry):
    result=copy.deepcopy(elements)
    for e in result:
        a,b=point(e["from"],rx,ry),point(e["to"],rx,ry)
        e["from"],e["to"]=list(map(min,zip(a,b))),list(map(max,zip(a,b)))
        # The release's three side elements use only zero element rotation.
        rotation=e.pop("rotation",None)
        assert rotation is None or rotation["angle"]==0
        faces={}
        for name,face in e["faces"].items():
            i=FACES.index(name)
            j=NORMALS.index(rotate(NORMALS[i],rx,ry))
            u=rotate(U[i],rx,ry)
            quarter=(U[j],V[j],neg(U[j]),neg(V[j])).index(u)
            r=(face.get("rotation",0)+quarter*90)%360
            if r: face["rotation"]=r
            else: face.pop("rotation",None)
            faces[FACES[j]]=face
        e["faces"]=faces
    return result


def write(path,data):
    dest=ROOT/path
    dest.parent.mkdir(parents=True,exist_ok=True)
    dest.write_bytes(data)


with zipfile.ZipFile(sys.argv[1]) as jar:
    center=json.loads(jar.read(f"{DIR}/center.json"))
    side=json.loads(jar.read(f"{DIR}/side.json"))
    for mask in range(64):
        model=copy.deepcopy(center)
        model.pop("groups",None)
        model["credit"]=side.get("credit","")
        for face,(rx,ry) in enumerate(ROTATIONS):
            if mask&(1<<face):
                model["elements"]+=arm(side["elements"],rx,ry)
        write(f"{DIR}/native_{mask}.json",(json.dumps(model,separators=(",",":"))+"\n").encode())
    # Preserve the original multipart rule order and independent arm flags.
    # The pump and pipe use different texture aliases, despite both using #0.
    pump_dir = "assets/create_new_age/models/block/heat_pump"
    rules = json.loads(jar.read("assets/create_new_age/blockstates/heat_pump.json"))["multipart"]
    for facing in FACES:
        for mask in range(64):
            state = {face: str(bool(mask & (1 << i))).lower() for i, face in enumerate(FACES)}
            state["facing"] = facing
            model = {"credit": "Made by AndromedaGalaxy29; Made with Blockbench", "textures": {"pump": "create_new_age:block/heat_pump", "pipe": "create_new_age:block/heat_pipe", "particle": "create_new_age:block/heat_pump"}, "elements": []}
            for rule in rules:
                if not all(state[k] == v for k, v in rule["when"].items()):
                    continue
                part = rule["apply"]
                assert not part.get("uvlock", False)
                path = part["model"].replace(":", "/models/", 1)
                source = json.loads(jar.read(f"assets/{path}.json"))
                elements = arm(source["elements"], (part.get("x", 0) // 90) % 4, (part.get("y", 0) // 90) % 4)
                for element in elements:
                    for face in element["faces"].values():
                        texture = source["textures"][face["texture"][1:]]
                        assert texture in (model["textures"]["pump"], model["textures"]["pipe"])
                        face["texture"] = "#pump" if texture == model["textures"]["pump"] else "#pipe"
                model["elements"].extend(elements)
            assert len(model["elements"]) == 2 + 3 * mask.bit_count()
            index = FACES.index(facing) * 64 + mask
            write(f"{pump_dir}/native_{index}.json", (json.dumps(model, separators=(",", ":")) + "\n").encode())
    for name in ["heat_pipe","heat_pipe_mirrored","heater","stirling_engine"]:
        write(f"data/create_new_age/recipe/shaped/{name}.json",jar.read(f"data/create_new_age/recipe/shaped/{name}.json"))
    for name in ["heat_pipe","heater","stirling_engine"]:
        path=f"data/create_new_age/loot_table/blocks/{name}.json"
        write(path,jar.read(path))
    path="data/minecraft/tags/block/mineable/pickaxe.json"
    tag=json.loads((ROOT/path).read_text())
    tag["values"]=list(dict.fromkeys(tag["values"]+[f"create_new_age:{n}" for n in ["heat_pipe","heater","stirling_engine"]]))
    write(path,(json.dumps(tag,separators=(",",":"))+"\n").encode())
