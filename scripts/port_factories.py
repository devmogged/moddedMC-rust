"""Find named Java factories and bind reviewed constructor references to Rust."""

import argparse
import json
import re
import sys
import zipfile
from collections import Counter
from pathlib import Path

from port_crafting import item
from port_items import Registrations, method_groups
from port_jar import Release, changed_files, decode, safe_path, write_files
from port_native import literal

RULES = "factory-rules.json"
OUTPUT = "src/release_factories.rs"
SUPPLIER = "Ljava/util/function/Supplier;"
SIGNATURE = f"(Ljava/lang/String;{SUPPLIER})V"


def straight(code):
    return all(op[0] not in {"?", "TABLESWITCH", "LOOKUPSWITCH", "ATHROW"}
               and not op[0].startswith(("IF", "GOTO")) for op in code)


def implementation(handle, methods):
    kind, owner, name, desc = handle[3:]
    if kind == "CONSTRUCTOR" and name == "<init>":
        return dict(constructor=owner, descriptor=desc, shape="reference")
    if kind != "STATIC" or not desc.startswith("()"):
        return dict(review="captured or parameterized factory")
    body = methods.get((owner, name, desc))
    if not body:
        return dict(review="factory body unavailable")
    if not straight(body):
        return dict(review="conditional or unknown factory body")
    if (len(body) >= 5 and body[0] == ("STATIC",) and body[1][0] == "NEW" and body[2] == ("DUP",)
            and body[-2][:3] == ("INVOKESPECIAL", body[1][1], "<init>") and body[-1] == ("ARETURN",)):
        return dict(constructor=body[1][1], descriptor=body[-2][3], shape="supplier")
    # A builder can capture an entity or block-entity constructor. Keep the
    # distinction from construction of the registry entry itself.
    nested = [op for op in body if op[0] == "LAMBDA" and op[3] == "CONSTRUCTOR"]
    if len(nested) == 1:
        return dict(constructor=nested[0][4], descriptor=nested[0][6], shape="nested",
                    review="review enclosing builder")
    return dict(review="unresolved factory body")


def discover(methods):
    """Report evidence only. A name/supplier pair alone does not establish a registry or behavior."""
    for caller, code in sorted(methods.items()):
        for i, handle in enumerate(code):
            if handle[0] != "LAMBDA" or i < 2 or i + 1 == len(code) or code[i - 1][0] != "STRING":
                continue
            call = code[i + 1]
            if (call[0] not in {"INVOKESTATIC", "INVOKEVIRTUAL", "INVOKEINTERFACE"}
                    or not handle[2].startswith("()L")
                    or not call[3].startswith(f"(Ljava/lang/String;{handle[2][2:]})")):
                continue
            row = dict(path=code[i - 1][1], caller=caller, register=call[1:], opcode=call[0],
                       factory=handle[4:], **implementation(handle, methods))
            if caller[1:] != ("<clinit>", "()V") or not straight(code):
                row["review"] = "outside an unconditional class initializer"
            yield row


def scan(jar, *, digest=None, owner=None):
    reader = Registrations()
    reader.markers = (owner.encode(),) if owner else (b"(Ljava/lang/String;Ljava/util/function/",
                                                      b"(Ljava/lang/String;Lcom/tterrag/registrate/")
    release = Release(jar, reader, normalize=False)
    if digest and digest != release.sha256:
        raise ValueError("release changed during factory analysis")
    methods = next(method_groups([reader], "--tables"))
    rows = list(discover(methods))
    for row in rows:
        if "constructor" in row:
            row["source"] = release.hashes.get(("class", row["constructor"] + ".class"))
    return dict(jar=str(jar), sha256=release.sha256, factories=rows), reader.labels


def select(jar, port, *, digest=None):
    rule = decode(safe_path(port / RULES).read_bytes(), RULES)[0]
    return resolve(jar, rule, digest=digest)


def resolve(jar, rule, *, digest, additions=()):
    """Validate all bindings, including explicitly requested paths on the locked release."""
    if (not isinstance(rule, dict) or rule.keys() != {"owner", "method", "namespace", "labels", "bindings"}
            or not all(isinstance(rule[key], str) and rule[key] for key in ("owner", "method", "namespace", "labels"))
            or not isinstance(rule["bindings"], dict) or not rule["bindings"]):
        raise ValueError(f"invalid {RULES}")
    owner = rule["owner"].replace(".", "/")
    report, labels = scan(jar, digest=digest, owner=owner)
    namespace = rule["namespace"]
    candidates = [row for row in report["factories"] if row["register"] == (owner, rule["method"], SIGNATURE)
                  and row["caller"][0] == owner]
    found = {}
    for row in candidates:
        key = row["path"]
        if key in found:
            raise ValueError(f"ambiguous factory {key}")
        found[key] = row
    for key in additions:
        if key not in rule["bindings"]:
            row = found.get(key, {})
            if row.get("shape") != "reference":
                raise ValueError(f"review missing or indirect factory {key}")
            rule["bindings"][key] = row["constructor"].replace("/", ".")
    selected, sources = {}, {}
    for key, target in sorted(rule["bindings"].items()):
        row = found.pop(key, None)
        if (not re.fullmatch("[a-z][a-z0-9_]*", key) or not isinstance(target, str)
                or not row or not row.get("source") or row.get("review") or row["opcode"] != "INVOKESTATIC"
                or row["factory"] != (target.replace(".", "/"), "<init>", "()V")
                or row.get("shape") != "reference"):
            raise ValueError(f"review missing, conditional or changed constructor for {key}")
        label = labels.get(namespace, {}).get(f"{rule['labels']}.{key}")
        if not isinstance(label, str) or not label or not label.isprintable():
            raise ValueError(f"missing or ambiguous label for {key}")
        selected[key] = (item(f"{namespace}:{key}"), label)
        sources[key] = row["constructor"] + ".class"
    return selected, sorted(found), sources


def module(selected):
    lines = ["//! Generated by scripts/port_factories.py from reviewed Java constructor references.", ""]
    for key, (identifier, label) in sorted(selected.items()):
        lines.extend(["#[rustfmt::skip]",
                      f"pub(crate) const {key.upper()}: (&str, &str) = ({literal(identifier)}, {literal(label)});"])
    return ("\n".join(lines) + "\n").encode()


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="one JAR or a port_batch manifest")
    parser.add_argument("--port", type=Path, help="bind factories from a single reviewed release")
    parser.add_argument("--write", action="store_true", help="create a new reviewed module")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    try:
        if args.port:
            selected, remaining, _ = select(args.source, args.port)
            files = changed_files({args.port / OUTPUT: module(selected)}, {}, args.write)
            if args.write:
                write_files(files)
            print(f"{len(selected)} bound, {len(remaining)} unbound, {len(files)} changed")
            return int(bool(files) and not args.write)
        if args.write:
            parser.error("--write requires --port")
        entries = ([dict(jar=str(args.source))] if args.source.suffix.lower() == ".jar"
                   else decode(args.source.read_bytes(), args.source)[0])
        if (not isinstance(entries, list) or not entries
                or not all(isinstance(e, dict) and isinstance(e.get("jar"), str) for e in entries)):
            raise ValueError("expected a nonempty manifest of JARs")
        reports = []
        for entry in entries:
            report, _ = scan(entry["jar"])
            report["port"] = entry.get("port")
            if args.json:
                reports.append(report)
            else:
                counts = Counter(row.get("shape", "unresolved") for row in report["factories"])
                print(entry.get("port", entry["jar"]), dict(counts))
        if args.json:
            print(json.dumps(reports, sort_keys=True, indent=2))
        return 0
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        print(error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
