"""Verify block defaults and larger saved values across a server restart."""

import re

from port_jar import identifier


def bind(fields, policy, blockstates):
    """Bind only labels that map to a unique blockstate in the inspected JAR."""
    spec = policy["blocks"]
    if (not isinstance(spec, dict) or spec.keys() != {"namespace", "tokens", "groups"}
            or not isinstance(spec["namespace"], str) or not identifier(spec["namespace"])
            or not isinstance(spec["tokens"], dict) or not isinstance(spec["groups"], dict)
            or not spec["groups"] or not spec["groups"].keys() <= policy.get("groups", {}).keys()
            or not all(isinstance(v, str) and (not v or identifier(v)) for v in spec["tokens"].values())):
        raise ValueError("expected block namespace, label token substitutions and groups")
    seen = set()
    for row in fields.values():
        group = row["group"]
        if group not in spec["groups"]:
            continue
        parts = [spec["tokens"].get(s, s.lower()) for s in row["label"].split()]
        path = "_".join(s for s in parts if s)
        block = f"{spec['namespace']}:{path}"
        if not identifier(path) or block not in blockstates or block in seen:
            raise ValueError(f"{row['label']}: missing or ambiguous release block {block}")
        seen.add(block)
        targets = spec["groups"][group]
        if not isinstance(targets, dict) or not targets or not targets.keys() <= set(row["keys"]):
            raise ValueError(f"{group}: select known settings for saved fields")
        saved = {}
        for key, target in targets.items():
            if not isinstance(target, str) or not (m := re.fullmatch(r"([a-zA-Z_]\w*):(byte|int)", target, re.ASCII)):
                raise ValueError(f"{key}: expected NBT field and byte or int type")
            index = row["keys"].index(key)
            high = policy["groups"][group][index][3]
            if m[1] in saved or (m[2] == "byte" and high > 127):
                raise ValueError(f"{key}: duplicate or out-of-range saved field {target}")
            value = row["defaults"][index]
            suffix = "b" if m[2] == "byte" else ""
            saved[m[1]] = (f"{value}{suffix}", f"{min(value + 1, high)}{suffix}")
        row.update(block=block, saved=saved)


def query(label, predicates):
    # A late reply to the previous query must not satisfy this assert.
    marker = f"moddedmc:settings-{label}"
    return (f"await-cmd 15 ^Storage {marker} has the following contents: && "
            f"execute {predicates} run data get storage {marker}")


def snbt(saved, stage):
    return "{" + ",".join(f"{key}:{values[stage]}" for key, values in saved.items()) + "}"


def scenario(fields, package):
    blocks = sorted((row["block"], row["saved"]) for row in fields.values() if "block" in row)
    if not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", package) or not identifier(package):
        raise ValueError("invalid package")
    if not 1 <= len(blocks) <= 256:
        raise ValueError("select 1 to 256 block profiles")
    lines = [f"mods target/mods/{package}.mmc"]
    for stage in (0, 1):
        lines += ["start", "cmd forceload add 1024 1024 1055 1055",
                  query(f"chunks-{stage}", " ".join(f"if loaded {x} 150 {z}"
                        for x in (1024, 1055) for z in (1024, 1055)))]
        if stage == 0:
            lines += ["cmd fill 1024 149 1024 1055 149 1055 minecraft:stone",
                      "cmd fill 1024 150 1024 1055 152 1055 minecraft:air"]
        for i, (block, saved) in enumerate(blocks):
            pos = f"{1024 + 2 * (i % 16)} 150 {1024 + 2 * (i // 16)}"
            if stage == 0:
                lines.append(f"cmd setblock {pos} {block}")
            check = f"if block {pos} {block} if data block {pos} {snbt(saved, stage)}"
            lines.append(query(f"{stage}-{i}", check))
            if stage == 0 and snbt(saved, 0) != snbt(saved, 1):
                lines.append(f"cmd data merge block {pos} {snbt(saved, 1)}")
        lines.append("stop")
    lines.append("reject-log (?i)panicked|failed to save|failed flushing|failed to register")
    return ("\n".join(lines) + "\n").encode()
