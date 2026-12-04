"""Writes the interface index in docs/MOD-ABI.md and README.md from api/src/abi.rs: every named interface, its
versions and the calls in its newest table. Run from the repo root after changing the ABI:
    python scripts/abi-index.py          rewrite the index
    python scripts/abi-index.py --check  fail if either index is stale (CI)
"""
import re
import sys
from pathlib import Path

ABI, DOC, README = Path("api/src/abi.rs"), Path("docs/MOD-ABI.md"), Path("README.md")
START, END = "<!-- interface-index:start -->", "<!-- interface-index:end -->"


def slug(heading):
    """GitHub's anchor for a heading."""
    return re.sub(r"[^\w\- ]", "", heading.strip().lower()).replace(" ", "-")


def index(abi, doc, page=""):
    """The index block; page is the path to MOD-ABI.md from the file it goes in."""
    structs = {m[1]: m[2] for m in re.finditer(r"pub struct (\w+)\s*\{(.*?)\n\}", abi, re.S)}
    fn_aliases = set(re.findall(r"pub type (\w+)\s*=\s*(?:Option<\s*)?unsafe extern \"C\" fn", abi))
    is_fn = lambda ty: "fn(" in ty or "fn (" in ty or re.sub(r"^Option<\s*|\s*>$", "", ty.strip()) in fn_aliases
    headings = re.findall(r"^#{2,4} (.+)$", doc, re.M)
    rows = []
    for const, name in re.findall(r'pub const ([A-Z_0-9]+): &str = "(moddedmc:[a-z_0-9]+)"', abi):
        camel = "".join(w.capitalize() for w in const.lower().split("_"))
        versions = sorted(int(m[1]) for k in structs if (m := re.fullmatch(camel + r"V(\d+)", k)))
        assert versions, f"no {camel}V<n> table for {name}"
        body = structs[f"{camel}V{versions[-1]}"]
        calls = [f for f, ty in re.findall(r"pub (\w+):\s*(.*?)(?=,\s*\n\s*(?:///|#|pub |//)|,?\s*$)", body, re.S) if is_fn(ty)]
        heading = next((h for h in headings if f"`{name}`" in h), None)
        link = f"[{name}]({page}#{slug(heading)})" if heading else f"`{name}`"
        rows.append(f"| {link} | {', '.join(f'v{v}' for v in versions)} | {', '.join(f'`{c}`' for c in calls)} |")
    rows.sort(key=lambda r: re.search(r"moddedmc:[a-z_0-9]+", r)[0])
    return "\n".join([
        START,
        f"{len(rows)} interfaces. Generated from `api/src/abi.rs` by `python scripts/abi-index.py`; do not edit by hand.",
        "Calls are the functions in the newest version's table.",
        "",
        "| Interface | Versions | Calls |",
        "| --- | --- | --- |",
        *rows,
        END,
    ])


if __name__ == "__main__":
    abi, doc = ABI.read_text(encoding="utf-8"), DOC.read_text(encoding="utf-8")
    for path, page in ((DOC, ""), (README, "docs/MOD-ABI.md")):
        text = path.read_text(encoding="utf-8")
        assert START in text, f"{path} has no {START} marker"
        new = re.sub(re.escape(START) + ".*?" + re.escape(END), lambda _: index(abi, doc, page), text, flags=re.S)
        if "--check" in sys.argv:
            if new != text:
                sys.exit(f"{path} interface index is stale: run python scripts/abi-index.py")
        else:
            path.write_text(new, encoding="utf-8", newline="\n")
