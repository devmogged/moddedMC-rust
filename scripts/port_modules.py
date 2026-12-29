"""Refresh reviewed Rust modules in existing ports. The generator owns no other files."""

import base64
import hashlib
import json
import re
import subprocess
from concurrent.futures import ProcessPoolExecutor
from multiprocessing import get_context
from pathlib import Path

import port_blocks
import port_books
import port_effects
import port_entities
import port_factories
import port_factory_block_entities
import port_factory_components
import port_factory_strength
from port_factory_receivers import reuse_class_tables
import port_fluids
import port_goal_bindings
import port_goals
import port_hooks
import port_item_maps
import port_item_profiles
import port_layouts
import port_menu_slots
import port_mob_sounds
import port_native
import port_probe
import port_recipes
import port_recipe_shapes
import port_settings
import port_state_models
import port_sync
import port_tags
import port_trades
import port_triggers
from port_egg_bindings import COLORS
from port_jar import Release, decode, reuse_release_metadata, safe_path, sibling_release_path, write_files
from port_trial import ROOT

LOCK = "module-lock.json"
RUST = dict(goal="src/release_goals.rs", spawn="src/release_spawns.rs", sound="src/release_sounds.rs",
            motion="src/release_motion.rs", book=port_books.OUTPUT, maps=port_item_maps.OUTPUT,
            settings=port_settings.OUTPUT, startup_id_lists=port_settings.LISTS_OUTPUT,
            layouts=port_layouts.OUTPUT, support=port_blocks.SUPPORT_MODULE,
            block_defaults=port_blocks.BLOCK_DEFAULTS, block_shapes=port_blocks.BLOCK_SHAPES,
            trigger=port_triggers.OUTPUT,
            tool=port_item_profiles.TOOL_PROPERTIES_MODULE,
            drink_timing=port_item_profiles.DRINK_TIMING_MODULE,
            item_cooldowns=port_item_profiles.ITEM_COOLDOWN_MODULE,
            item_stack_limits=port_item_profiles.ITEM_STACK_LIMITS_MODULE,
            effect_applications=port_effects.EFFECT_APPLICATIONS, effect_definitions=port_effects.EFFECT_DEFINITIONS,
            tag_bindings=port_tags.BINDINGS_MODULE, damage_keys=port_tags.DAMAGE_KEYS_MODULE,
            world_tick_gates=port_hooks.WORLD_TICK_GATES, world_cues=port_mob_sounds.WORLD_CUES,
            scalar_components=port_factory_components.SCALAR_COMPONENT_MODULE,
            factory=port_factories.OUTPUT, machine_owners=port_factory_block_entities.MACHINE_OUTPUT,
            trade=port_trades.OUTPUT,
            models=port_state_models.OUTPUT, parts=port_state_models.PARTS_MODULE,
            ground=port_hooks.GROUND_MODULE, admission=port_hooks.OFFER_MODULE,
            fluids=port_fluids.OUTPUT, catalog=port_native.ITEM_CATALOG,
            machine=port_recipes.MACHINE_MODULE, finish=port_recipe_shapes.FINISH_MODULE,
            persisted=port_blocks.SAVED_FIELDS, stress="src/release_stress.rs", material="src/release_materials.rs",
            block_strengths=port_factory_strength.OUTPUT,
            comparator=port_blocks.COMPARATORS,
            full_outline_materials="resources/assets/{namespace}/moddedmc/full_outline_materials.txt",
            entity="src/release_entities.rs", entity_traits=port_entities.TRAITS_OUTPUT, egg="src/release_eggs.rs", diet="src/release_diets.rs")
OUTPUTS = dict(RUST, colors=COLORS)


def output_path(port, name):
    relative = OUTPUTS[name]
    if name == "full_outline_materials":
        rules = safe_path(port / "full_outline_materials-rules.json")
        # Rust crate directory and released Java namespace need not have the
        # same spelling. The exact pinned policy owns the namespace, never a
        # caller-supplied lock path. Without rules this is only a missing-file
        # probe, not permission to generate an output.
        if rules.exists():
            policy = decode(rules.read_bytes(), rules)[0]
            namespace = policy.get("namespace") if isinstance(policy, dict) else None
        else:
            namespace = port.name
        if (not isinstance(namespace, str) or not re.fullmatch("[a-z0-9_.-]+", namespace)
                or namespace in (".", "..")):
            raise ValueError("invalid native outline material namespace")
        return relative.format(namespace=namespace)
    return relative


def policies(port, name):
    if name in RUST:
        yield port / f"{name}-rules.json"
    if name == "settings":
        yield port / port_settings.provider.RECEIPT
    if name == "goal":
        yield port / port_goal_bindings.ADAPTERS
    if name == "trigger":
        yield port / "feature-rules.json"
    if name == "egg":
        # Entity registration can own immunity or the egg itself.
        yield port / "entity-rules.json"


def resource_digest(raw, keys=None):
    if keys is not None:
        raw = port_state_models.partial_projection(raw, keys)
    return port_sync.digest(raw)


def describe(port, name, raw, resources=None, scopes=None):
    rules = {p.name: port_sync.digest(port_sync.read(p)) for p in policies(port, name) if p.exists()}
    record = dict(path=output_path(port, name), sha256=port_sync.digest(raw), rules=rules)
    if resources:
        record["resources"] = {path: resource_digest(data, (scopes or {}).get(path)) for path, data in resources.items()}
    return record


def decode_module_lock(port, raw):
    """Read the existing lock envelope without resolving any output or resource."""
    path = port / LOCK
    old = decode(raw, path)[0]
    if (not isinstance(old, dict) or old.keys() != {"format", "package", "mods", "sha256", "modules"}
            or type(old["format"]) is not int or old["format"] != 1 or not isinstance(old["modules"], dict)
            or not old["modules"] or not old["modules"].keys() <= OUTPUTS.keys()):
        raise ValueError(f"invalid {path}")
    return old


def read_lock(port):
    path = safe_path(port / LOCK)
    if not path.exists():
        return None
    old = decode_module_lock(port, path.read_bytes())
    for name, record in old["modules"].items():
        if not isinstance(record, dict) or record.get("path") != output_path(port, name):
            raise ValueError(f"invalid {name} path in {path}")
        if name == "full_outline_materials":
            if (not (port / "full_outline_materials-rules.json").is_file()
                    or not isinstance(old["mods"], list) or record["path"].split("/")[2] not in old["mods"]):
                raise ValueError(f"outline material namespace is not owned by the locked release in {path}")
    return old


def receipt(entry, outputs, names):
    port = Path(entry["port"])
    records = {o["family"]: o["module"] for o in outputs if "module" in o and o["family"] in names}
    if missing := names - records.keys():
        name = min(missing)
        issue = next((o for o in outputs if o.get("family") == name), {})
        reason = issue.get("reason", "review missing rules or supporting files")
        raise ValueError(f"{port / output_path(port, name)}: {reason}")
    return dict(format=1, package=port_probe.package_name(port), mods=sorted(port_probe.java_ids(entry["jar"])),
                sha256=entry["sha256"], modules=records)


def audit(entry, outputs):
    port = Path(entry["port"])
    row = dict(path=str(port / LOCK), status="matches")
    try:
        if old := read_lock(port):
            expected = receipt(entry, outputs, old["modules"].keys())
            if old != expected:
                row.update(status="review", reason="release, policy or generator changed, check --modules")
            return row
    except (ValueError, OSError) as error:
        return dict(row, status="review", reason=str(error))


def read_inputs(paths):
    return {p: port_sync.read(p) if safe_path(p).exists() else None for p in paths}


def snapshot(port, names):
    paths = {port / "Cargo.toml", port / LOCK}
    for name in names:
        paths.add(port / output_path(port, name))
        paths.update(policies(port, name))
    return read_inputs(paths)


def render(analysis, names):
    import port_plan

    products = {}
    # An egg or entity binding also needs the existing color consistency
    # guard, even when that color module is not part of this receipt.
    families = set(names) | ({"colors"} if names & {"egg", "entity"} else set())
    with reuse_release_metadata(), reuse_class_tables():
        outputs = list(port_plan.generated(analysis, analysis, products=products, families=families))
    if "colors" not in names and names & {"egg", "entity"} and any(
            o.get("family") == "colors" and o["status"] != "matches" for o in outputs):
        raise ValueError("review spawn egg colors before refreshing")
    return receipt(analysis, outputs, names), products


INDEPENDENT_FAMILIES = {"admission", "block_defaults", "block_shapes", "drink_timing", "scalar_components", "entity_traits", "ground", "machine_owners", "parts", "startup_id_lists", "support"}


def pinned_gameplay_adoption(port, current, old, inputs, adopt):
    """Adopt a new explicitly sourced family without migrating the primary release."""
    families = set(adopt)
    if not families or families - INDEPENDENT_FAMILIES or families & old["modules"].keys():
        return False
    for name in sorted(families):
        rule = port / f"{name}-rules.json"
        if (data := inputs.get(rule)) is None:
            return False
        policy = decode(data, rule)[0]
        if not isinstance(policy, dict) or "archive" not in policy:
            return False
        jar, digest = port_hooks.reviewed_gameplay_archive(current["jar"], policy["archive"])
        if jar != Path(current["jar"]) or digest != current["sha256"]:
            return False
    return True


def prior_extension_rules(port, revision, family):
    """Read the exact previously tracked selected rule, never an arbitrary old file."""
    if family not in {"block_defaults", "block_strengths", "layouts", "machine_owners", "settings"}:
        raise ValueError("unsupported additive release extension")
    if not isinstance(revision, str) or not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("extension requires a full prior Git commit")
    root = ROOT.resolve(strict=True)
    actual = safe_path(port, directory=True).resolve(strict=True)
    if actual != port.absolute() or actual.parent != root / "mods":
        raise ValueError("extension requires a direct tracked mods/ port")
    relative = (actual / f"{family}-rules.json").relative_to(root).as_posix()
    cmd = ["git", "--no-replace-objects", "-C", str(root)]
    if subprocess.check_output([*cmd, "rev-parse", "--verify", revision + "^{commit}"]).decode().strip() != revision:
        raise ValueError("not the exact previous block-default commit")
    raw = subprocess.check_output([*cmd, "ls-tree", "-lz", revision, "--", ":(literal)" + relative])
    if raw.count(b"\0") != 1 or not raw.endswith(b"\0"):
        raise ValueError("missing previous tracked block-default rules")
    header, found = raw[:-1].split(b"\t", 1)
    mode, kind, oid, size = header.decode("ascii").split()
    if (found.decode() != relative or mode not in {"100644", "100755"} or kind != "blob"
            or not re.fullmatch(r"[0-9a-f]{40}", oid) or not 0 < int(size) <= 1 << 20):
        raise ValueError("invalid previous tracked block-default rule")
    data = subprocess.check_output([*cmd, "cat-file", "blob", oid])
    if (len(data) != int(size) or hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest() != oid):
        raise ValueError("previous tracked block-default blob changed")
    return data


def extension_policies(port, old, previous_rules, current_rules, family, layout_key=None):
    """Verify additive rule shape before a new policy can select a source."""
    rule = port / f"{family}-rules.json"
    prior = old["modules"].get(family)
    if (not prior or prior.get("rules") != {rule.name: port_sync.digest(previous_rules)}
            or prior.get("resources") or current_rules is None):
        raise ValueError("extension requires the exact locked rules")
    before_policy = decode(previous_rules, rule)[0]
    after_policy = decode(current_rules, rule)[0]
    if family == "layouts":
        check_layout_extension_policies(before_policy, after_policy, layout_key or "constructor_widths")
        return before_policy
    if family == "block_strengths":
        port_factory_strength.extension_bindings(before_policy, after_policy)
        return before_policy
    if family == "machine_owners":
        check_machine_extension_policies(before_policy, after_policy)
        return before_policy
    if family == "settings":
        check_settings_extension_policies(before_policy, after_policy)
        return before_policy
    if family != "block_defaults":
        raise ValueError("unsupported additive release extension")
    groups = {"bindings", "domains", "enums"}
    native = {"native_boolean_variants", "native_domain_fragments"}
    allowed = groups | native
    if (not isinstance(before_policy, dict) or not isinstance(after_policy, dict)
            or before_policy.keys() - allowed or after_policy.keys() - allowed
            or any(before_policy.get(key) != after_policy.get(key)
                   or (key in before_policy) != (key in after_policy) for key in native)):
        raise ValueError("extend only primary block-default bindings and domains")
    added = 0
    for key in groups:
        before = before_policy.get(key, {})
        after = after_policy.get(key, {})
        if (not isinstance(before, dict) or not isinstance(after, dict)
                or any(after.get(name) != value or name not in after for name, value in before.items())):
            raise ValueError("block-default extension cannot edit or retire an existing rule")
        added += len(after.keys() - before.keys())
    if not added:
        raise ValueError("block-default extension needs at least one new exact rule")
    return before_policy


def check_settings_extension_policies(before, after):
    """Append reviewed primary startup scalars, sections, or bindings of old legacy scalars."""
    def exact(value):
        return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)

    if isinstance(before, dict) and isinstance(after, dict) and (
            "json_groups" in before or "json_groups" in after):
        port_settings.check_json_group_extension(before, after)
        # These groups bind existing selected scalar rows, not new release evidence.
        return set()

    def scalar_names(mapping):
        if (not isinstance(mapping, dict) or not mapping
                or any(not isinstance(key, str) or not isinstance(rule, dict)
                       or set(rule) != {"path", "rule"} for key, rule in mapping.items())):
            raise ValueError("settings extension requires explicit scalar paths and rules")
        return set(mapping)

    def section_mode(section):
        return (section["owner"], "catnip_bools" if "catnip_bools" in section else "startup_scalars")

    forbidden = {"blocks", "provider", "startup_template"}
    if (not isinstance(before, dict) or not isinstance(after, dict)
            or before.keys() & forbidden or after.keys() & forbidden):
        raise ValueError("settings extension only supports primary, non-template scalar policies")
    if "sections" in before:
        prior = before["sections"]
        current = after.get("sections")
        if (before.keys() - {"sections", "startup_bindings"}
                or exact({k: v for k, v in before.items() if k != "sections"})
                != exact({k: v for k, v in after.items() if k != "sections"})
                or not isinstance(prior, list) or not isinstance(current, list)
                or not 2 <= len(prior) < len(current) <= 32
                or exact(prior) != exact(current[:len(prior)])
                or any(not isinstance(s, dict) or s.keys() & forbidden
                       or not isinstance(s.get("owner"), str) for s in prior)):
            raise ValueError("settings extension cannot change or retire an existing section")
        modes = {section_mode(s) for s in prior}
        names = set()
        for section in current[len(prior):]:
            if (not isinstance(section, dict) or not isinstance(section.get("owner"), str)
                    or section_mode(section) in modes):
                raise ValueError("settings extension needs a new independent section")
            if (set(section) != {"owner", "startup_reader", "startup_scalars"}
                    or section["startup_reader"] != "toml"):
                raise ValueError("settings extension only appends scalar sections")
            added = scalar_names(section["startup_scalars"])
            if names & added:
                raise ValueError("settings extension has ambiguous new names")
            names.update(added)
            modes.add(section_mode(section))
        return names

    if ("sections" in after or before.get("startup_reader") != "toml"
            or exact({k: v for k, v in before.items() if k != "startup_scalars"})
            != exact({k: v for k, v in after.items() if k != "startup_scalars"})):
        raise ValueError("settings extension cannot change the existing owner, reader or other rule")
    prior = before.get("startup_scalars")
    current = after.get("startup_scalars")
    if (not isinstance(prior, dict) or not isinstance(current, dict)
            or any(name not in current or exact(current[name]) != exact(rule)
                   for name, rule in prior.items())):
        raise ValueError("settings extension cannot edit or retire an existing scalar")
    return scalar_names({name: rule for name, rule in current.items() if name not in prior})


def protected_binding_revision(revision):
    """An explicit trusted prior protected-main ancestor, not arbitrary local evidence."""
    if not isinstance(revision, str) or not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("locked settings rendering requires the full prior protected commit")
    cmd = ["git", "--no-replace-objects", "-C", str(ROOT.resolve(strict=True))]
    resolved = subprocess.check_output([*cmd, "rev-parse", "--verify", revision + "^{commit}"]).decode().strip()
    protected = subprocess.check_output(
        [*cmd, "rev-parse", "--verify", "refs/remotes/origin/main^{commit}"]
    ).decode().strip()
    head = subprocess.check_output([*cmd, "rev-parse", "--verify", "HEAD^{commit}"]).decode().strip()
    if (resolved != revision or any(not re.fullmatch(r"[0-9a-f]{40}", oid) for oid in (protected, head))
            or any(subprocess.run([*cmd, "merge-base", "--is-ancestor", revision, tip],
                                  check=False).returncode != 0 for tip in (protected, head))):
        raise ValueError("locked settings rendering needs prior evidence on protected main and current HEAD")
    return protected, head


def prior_binding_root_input(path, revision, *, allow_missing=False):
    """Exact bounded regular root-relative Git blob, optionally an observed absence."""
    if (not isinstance(path, str) or not re.fullmatch(r"[A-Za-z0-9_.\-/]+", path)
            or any(part in ("", ".", "..") for part in path.split("/"))):
        raise ValueError("invalid locked settings input path")
    root = ROOT.resolve(strict=True)
    cmd = ["git", "--no-replace-objects", "-C", str(root)]
    tree = subprocess.check_output([*cmd, "ls-tree", "-lz", revision, "--", ":(literal)" + path])
    if not tree and allow_missing:
        return None
    if tree.count(b"\0") != 1 or not tree.endswith(b"\0"):
        raise ValueError(f"{path}: missing prior tracked settings input")
    header, found = tree[:-1].split(b"\t", 1)
    mode, kind, oid, size = header.decode("ascii").split()
    if (found.decode() != path or mode != "100644" or kind != "blob"
            or not re.fullmatch(r"[0-9a-f]{40}", oid) or not 0 <= int(size) <= 4 << 20):
        raise ValueError(f"{path}: expected a bounded non-executable regular tracked Git blob")
    raw = subprocess.check_output([*cmd, "cat-file", "blob", oid])
    if len(raw) != int(size) or hashlib.sha1(f"blob {len(raw)}\0".encode() + raw).hexdigest() != oid:
        raise ValueError(f"{path}: previous tracked blob changed")
    return raw



def prior_binding_input(port, relative, revision, *, allow_missing=False):
    """Exact regular prior Git blob within the direct tracked port."""
    if (not isinstance(relative, str) or not re.fullmatch(r"[A-Za-z0-9_.\-/]+", relative)
            or any(part in ("", ".", "..") for part in relative.split("/"))):
        raise ValueError("invalid locked settings input path")
    root = ROOT.resolve(strict=True)
    actual = safe_path(port, directory=True).resolve(strict=True)
    if actual != port.absolute() or actual.parent != root / "mods":
        raise ValueError("locked settings rendering requires a direct tracked mods/ port")
    path = (actual / relative).relative_to(root).as_posix()
    return prior_binding_root_input(path, revision, allow_missing=allow_missing)

def retained_binding_resource(family, relative, raw, expected, rules, *, allow_locked_collar=False):
    # Most sibling resources have full digests. Parts use a deterministic projection
    # of already reviewed alias names, not a whole-descriptor digest.
    if family != "parts":
        if hashlib.sha256(raw).hexdigest() != expected:
            raise ValueError(f"{relative}: retained whole sibling resource digest differs")
        return
    if "parts-rules.json" not in rules:
        raise ValueError(f"{relative}: unsupported sibling resource projection")
    policy = decode(rules["parts-rules.json"], "parts-rules.json")[0]
    groups = policy.get("groups") if isinstance(policy, dict) else None
    namespace = policy.get("namespace") if isinstance(policy, dict) else None
    fields = {"namespace", "owner", "groups"}
    if (not isinstance(policy, dict) or not fields <= policy.keys()
            <= (fields | {"collar"} if allow_locked_collar else fields)
            or not isinstance(namespace, str) or not re.fullmatch(r"[a-z0-9_.-]+", namespace)
            or namespace in {".", ".."} or not isinstance(policy.get("owner"), str)
            or relative != f"resources/assets/{namespace}/moddedmc/display_parts.json"
            or not isinstance(groups, dict) or not 1 <= len(groups) <= 32):
        raise ValueError(f"{relative}: unsupported retained display projection")
    if "collar" in policy:
        # The same-family machine render needs to retain prior portable
        # display siblings. Motion authority is not selected or regenerated;
        # only re-derive the already locked alias projection from these groups.
        source = policy["collar"]
        owners = {"controller", "renderer", "movement"}
        if (not isinstance(source, dict) or not owners <= source.keys() <= owners | {"groups"}
                or any(not isinstance(source[key], str)
                       or not re.fullmatch(r"[\w$/]+", source[key], re.ASCII) for key in owners)):
            raise ValueError(f"{relative}: unsupported retained portable collar source")
        if "groups" in source:
            selected = source["groups"]
            if (not isinstance(selected, list) or not 1 <= len(selected) <= len(groups)
                    or any(not isinstance(group, str) or group not in groups for group in selected)
                    or len(set(selected)) != len(selected)):
                raise ValueError(f"{relative}: unsupported retained portable collar groups")
    chosen = {}
    for group, spec in groups.items():
        if (not isinstance(group, str) or not re.fullmatch(r"[a-z][a-z0-9_]{0,79}", group)
                or not isinstance(spec, dict) or not {"mode", "fields"} <= spec.keys() <= {"mode", "fields", "aliases"}
                or not isinstance(spec["mode"], str)
                or spec["mode"] not in {"renderer", "provider", "attachments", "client_attachments"}
                or not isinstance(spec["fields"], dict) or not 1 <= len(spec["fields"]) <= 32
                or any(not isinstance(value, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]+", value)
                       for value in spec["fields"].values())):
            raise ValueError("unsupported retained display group")
        if (any(not port_state_models.client_attachment_key(key) or key == "block"
                or (spec["mode"] != "client_attachments" and "/" in key) for key in spec["fields"])
                or (spec["mode"] == "provider" and spec["fields"].keys() != {"middle", "middle_powered", "top"})):
            raise ValueError("invalid retained display role")
        binding = {"mode": spec["mode"], "parts": dict.fromkeys(spec["fields"])}
        if "aliases" in spec:
            aliases = spec["aliases"]
            if (spec["mode"] != "attachments" or not isinstance(aliases, dict)
                    or aliases.keys() != spec["fields"].keys()
                    or any(not port_state_models.client_attachment_key(value) for value in aliases.values())):
                raise ValueError("invalid retained display aliases")
            binding["aliases"] = aliases
        chosen[f"{namespace}:{group}"] = binding
    keys = set(port_state_models.partial_aliases(chosen))
    descriptor = decode(raw, relative)[0]
    if (not isinstance(descriptor, dict) or not keys <= descriptor.keys()
            or any(not isinstance(descriptor[key], str) for key in keys)
            or resource_digest(raw, keys) != expected):
        raise ValueError(f"{relative}: retained display projection differs")


def binding_current(path):
    target = safe_path(path)
    if not target.exists():
        return None
    if target.stat().st_mode & 0o111:
        raise ValueError(f"{path}: render-only input must be non-executable")
    with target.open("rb") as file:
        raw = file.read((4 << 20) + 1)
    if len(raw) > 4 << 20:
        raise ValueError(f"{path}: current input exceeds the retained proof bound")
    return raw


LOCKED_BINDINGS = {
    "settings": "settings",
    "maps": "native item fuel defaults",
    "machine": "machine results",
    "machine_envelopes": "native machine envelopes",
    "models": "native pose rows",
    "layouts": "fixed saved banks",
    "native_screen_slots": "native screen slots",
    "block_defaults": "native boolean variants",
    "block_domain_fragments": "native domain property fragments",
    "item_stack_limits": "native stack limits",
    "machine_owners": "native machine owner unions",
    "tool": "native armor components",
    "scalar_components": "native scalar stack bindings",
}


# The original compiled archive proof for this first standalone adoption is
# #4662. Future ordinary tool-module refreshes require their exact archives.
# Do not let an arbitrary older standalone file self-authorize a lock row.
RETAINED_ARMOR_PROOF = "d34b9156f066ca5f715cf00b2a32a2e18e9b398e"
RETAINED_ARMOR_PORTS = {
    "create": ("create", "logical_item", None),
    "alexscaves": ("alexscaves", "logical_attribute", None),
    "epic-knights": ("magistuarmory", "vanilla_slot",
                     "reference-client-testkit/neo-26.1/epic-knights.json"),
}


def retained_armor_adoption(port, revision, head, old, observe, observe_root):
    """Adopt only the exact protected standalone artifacts proven in #4662."""
    if port.name not in RETAINED_ARMOR_PORTS:
        raise ValueError("no reviewed standalone armor proof for this port")
    namespace, mode, kit = RETAINED_ARMOR_PORTS[port.name]
    rule, output = port_item_profiles.TOOL_PROPERTIES_RULES, port_item_profiles.TOOL_PROPERTIES_MODULE
    prior_rule = observe(rule, mutable=True)
    prior_output = observe(output, mutable=True)
    current_rule = binding_current(port / rule)
    if current_rule != prior_binding_input(port, rule, head):
        raise ValueError("retained native armor requires the exact current HEAD tracked policy")
    before = decode(prior_rule, port / rule)[0]
    after = decode(current_rule, port / rule)[0]
    binding = port_item_profiles.native_armor_policy(after)
    proof = binding["prior_compiled"] if binding is not None else {}
    if (not isinstance(before, dict) or before.get("namespace") != namespace
            or binding is None or binding["modifier_identity"] != mode
            or proof.get("commit") != RETAINED_ARMOR_PROOF
            or hashlib.sha256(prior_rule).hexdigest() != proof.get("rule_sha256")
            or hashlib.sha256(prior_output).hexdigest() != proof.get("rust_sha256")):
        raise ValueError("retained armor policy differs from the exact prior compiled proof")
    protected_binding_revision(RETAINED_ARMOR_PROOF)
    root = ROOT.resolve(strict=True)
    if (subprocess.run(["git", "--no-replace-objects", "-C", str(root), "merge-base", "--is-ancestor",
                        RETAINED_ARMOR_PROOF, revision], check=False).returncode != 0
            or prior_binding_input(port, rule, RETAINED_ARMOR_PROOF) != prior_rule
            or prior_binding_input(port, output, RETAINED_ARMOR_PROOF) != prior_output
            or prior_binding_input(port, port_sync.LOCK, RETAINED_ARMOR_PROOF, allow_missing=True) is not None):
        raise ValueError("retained armor standalone artifacts differ from protected compiled revision")
    if old is None:
        if kit is None or prior_binding_input(port, LOCK, RETAINED_ARMOR_PROOF, allow_missing=True) is not None:
            raise ValueError("retained armor requires the reviewed initial or existing primary module lock")
        raw_kit = observe_root(kit)
        if raw_kit != prior_binding_root_input(kit, RETAINED_ARMOR_PROOF):
            raise ValueError("retained armor primary stock pin changed from compiled proof")
        package_kit = decode(raw_kit, root / kit)[0]
        primary = package_kit.get(namespace) if isinstance(package_kit, dict) else None
        if (not isinstance(primary, dict) or not isinstance(primary.get("file"), str)
                or not primary["file"].endswith(".jar") or primary.get("sha256") != before.get("sha256")
                or prior_binding_input(port, "Cargo.toml", RETAINED_ARMOR_PROOF)
                   != binding_current(port / "Cargo.toml")):
            raise ValueError("retained armor initial receipt requires the exact primary kit and package")
        old = dict(format=1, package=port_probe.package_name(port), mods=[namespace],
                   sha256=primary["sha256"], modules={})
    else:
        if (kit is not None or not isinstance(old, dict) or old.get("mods") != [namespace]
                or old.get("sha256") != before.get("sha256") or not isinstance(old.get("modules"), dict)
                or not old["modules"] or "tool" in old["modules"]):
            raise ValueError("retained armor requires the exact existing primary and an unadopted tool module")
        historical = decode(prior_binding_input(port, LOCK, RETAINED_ARMOR_PROOF), port / LOCK)[0]
        if (not isinstance(historical, dict) or historical.get("mods") != old["mods"]
                or historical.get("sha256") != old["sha256"] or historical.get("package") != old.get("package")
                or not isinstance(historical.get("modules"), dict) or "tool" in historical["modules"]):
            raise ValueError("retained armor primary differs from the actual compiled proof release")
    record = dict(path=output, sha256=proof["rust_sha256"], rules={rule: proof["rule_sha256"]})
    return old, record


def prepare_locked_binding(port, revision, head, target_family):
    """Render a narrow native binding while preserving every protected source receipt."""
    binding_family = target_family
    if binding_family not in LOCKED_BINDINGS:
        raise ValueError("unsupported retained native binding family")
    target_family = {"machine_envelopes": "machine", "native_screen_slots": "layouts",
                     "block_domain_fragments": "block_defaults"}.get(binding_family, binding_family)
    settings = target_family == "settings"
    machine = target_family == "machine"
    poses = target_family == "models"
    armor = target_family == "tool"
    label = LOCKED_BINDINGS[binding_family]
    prior, inputs = {}, {}

    def observe_path(path, raw, digest=None, *, mutable=False):
        if path in prior and prior[path] != raw:
            raise ValueError(f"{path}: prior Git bytes changed during rendering")
        prior[path] = raw
        if len(prior) > 256 or sum(len(value) for value in prior.values() if value is not None) > 64 << 20:
            raise ValueError(f"locked {label} input set exceeds the retained proof bound")
        if digest is not None and (raw is None or hashlib.sha256(raw).hexdigest() != digest):
            raise ValueError(f"{path}: prior raw blob differs from the locked digest")
        value = binding_current(path)
        if path in inputs and inputs[path] != value:
            raise ValueError(f"{path}: current inputs changed during rendering")
        inputs[path] = value
        if not mutable and value != raw:
            raise ValueError(f"{path}: retained sibling or manifest raw bytes changed")
        return raw

    def observe(relative, digest=None, *, mutable=False):
        return observe_path(port / relative, prior_binding_input(
            port, relative, revision, allow_missing=armor and relative in {LOCK, port_sync.LOCK}),
            digest, mutable=mutable)

    def observe_root(relative):
        # Only retained_armor_adoption calls this with the fixed reviewed kit path.
        return observe_path(ROOT.resolve(strict=True) / relative, prior_binding_root_input(relative, revision))

    def digest(value):
        return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value)

    rule = f"{target_family}-rules.json"
    output = output_path(port, target_family)
    mutable = {LOCK, rule, output}
    old_lock = observe(LOCK, mutable=True)
    observe("Cargo.toml")
    old = decode(old_lock, port / LOCK)[0] if old_lock is not None else None
    adopted = None
    if armor:
        if observe(port_sync.LOCK) is not None:
            raise ValueError("retained armor requires a handwritten port, not a generated project receipt")
        old, adopted = retained_armor_adoption(port, revision, head, old, observe, observe_root)
    if (not isinstance(old, dict) or old.keys() != {"format", "package", "mods", "sha256", "modules"}
            or type(old["format"]) is not int or old["format"] != 1
            or old["package"] != port_probe.package_name(port) or not digest(old["sha256"])
            or not isinstance(old["mods"], list) or not old["mods"]
            or any(not isinstance(name, str) or not name for name in old["mods"])
            or len(set(old["mods"])) != len(old["mods"])
            or not isinstance(old["modules"], dict) or (not armor and target_family not in old["modules"])
            or old["modules"].keys() - OUTPUTS.keys()):
        raise ValueError(f"{port}: invalid prior retained module lock")
    for family, record in old["modules"].items():
        if (not isinstance(record, dict) or not {"path", "sha256", "rules"} <= record.keys()
                <= {"path", "sha256", "rules", "resources"}
                or record["path"] != output_path(port, family) or not digest(record["sha256"])
                or not isinstance(record["rules"], dict)
                or not all(digest(value) for value in record["rules"].values())
                or not isinstance(record.get("resources", {}), dict)
                or not all(digest(value) for value in record.get("resources", {}).values())):
            raise ValueError(f"{port}: invalid retained {family} module record")
        # An unrecorded optional policy appearing now is not an unchanged sibling.
        available = {}
        for path in policies(port, family):
            value = binding_current(path)
            if path in inputs and inputs[path] != value:
                raise ValueError(f"{path}: current inputs changed during rendering")
            inputs[path] = value
            if value is not None:
                available[path.name] = value
        if available.keys() != record["rules"].keys():
            raise ValueError(f"{port}: retained {family} policy set changed")
        if family == target_family:
            if settings:
                provider_name = port_settings.provider.RECEIPT
                if (record["rules"].keys() not in ({rule}, {rule, provider_name})
                        or record.get("resources")):
                    raise ValueError("render-only settings require a primary legacy scalar record")
                if provider_name in record["rules"]:
                    # This is retained protected proof for the *existing* settings
                    # module only. Never extract it, rewrite it, or select a provider tuple.
                    observe(provider_name, record["rules"][provider_name])
            elif machine:
                if record["rules"].keys() != {rule}:
                    raise ValueError("render-only machine results require the primary machine policy")
                # The machine family owns generated datapack members as well as
                # its Rust module. These remain exact raw, immutable prior bytes.
                previous = observe(rule, record["rules"][rule], mutable=True)
                for relative, sha in record.get("resources", {}).items():
                    if relative in mutable or not relative.startswith("resources/data/"):
                        raise ValueError("retained machine resource overlaps or escapes its data path")
                    retained_binding_resource(family, relative, observe(relative), sha, {rule: previous})
            elif poses:
                if record["rules"].keys() != {rule}:
                    raise ValueError("render-only native pose rows require the primary model policy")
                previous = observe(rule, record["rules"][rule], mutable=True)
                for relative, sha in record.get("resources", {}).items():
                    if relative in mutable or not re.fullmatch(
                            r"resources/assets/[a-z0-9_.-]+/moddedmc/(?:block_model_fallbacks\.json|multipart_native\.json|item_definitions/[a-z0-9_.-]+\.json)",
                            relative):
                        raise ValueError("unsupported retained model resource path")
                    retained_binding_resource(family, relative, observe(relative), sha, {rule: previous})
            elif record["rules"].keys() != {rule} or record.get("resources"):
                raise ValueError({
                    "maps": "render-only native fuel defaults require the prior item map policy",
                    "layouts": "render-only fixed saved banks require the prior layout policy",
                    "block_defaults": "render-only native boolean variants require the prior primary block-default policy",
                    "block_domain_fragments": "render-only native fragments require the prior block-default policy",
                    "item_stack_limits": "render-only native stack limits require the prior item stack profile",
                    "machine_owners": "render-only native machine unions require the prior primary owner policy",
                    "native_screen_slots": "render-only native screen slots require the prior layout policy",
                    "scalar_components": "render-only native scalar stack bindings require the prior scalar policy",
                }[binding_family])
            continue
        if mutable & ({record["path"]} | record["rules"].keys() | record.get("resources", {}).keys()):
            raise ValueError(f"retained sibling overlaps the mutable {label} paths")
        observe(record["path"], record["sha256"])
        rules = {name: observe(name, sha) for name, sha in record["rules"].items()}
        for relative, sha in record.get("resources", {}).items():
            retained_binding_resource(family, relative, observe(relative), sha, rules,
                                      allow_locked_collar=not settings and target_family != "item_stack_limits")

    record = adopted if armor else old["modules"][target_family]
    previous_rules = observe(rule, record["rules"][rule], mutable=True)
    before = decode(previous_rules, port / rule)[0]
    provider_name = port_settings.provider.RECEIPT
    if target_family == "maps" and (not isinstance(before, dict)
            or before.get("namespace") not in old["mods"] or "archive" in before):
        raise ValueError("retained item map policy differs from the protected primary")
    if settings:
        if not isinstance(before, dict) or (("provider" in before) != (provider_name in record["rules"])):
            raise ValueError("retained settings provider policy and locked sibling must agree")
        if provider_name in record["rules"]:
            raw_provider = inputs[port / provider_name]
            receipt = decode(raw_provider, port / provider_name)[0]
            policy_provider = before["provider"]
            if (not isinstance(policy_provider, dict) or policy_provider.keys() != {"sha256", "groups"}
                    or not isinstance(receipt, dict) or receipt.keys() != {"sha256", "groups"}
                    or not digest(policy_provider["sha256"])
                    or receipt["sha256"] != policy_provider["sha256"]
                    or not isinstance(policy_provider["groups"], dict)
                    or not isinstance(receipt["groups"], dict)
                    or receipt["groups"].keys() != policy_provider["groups"].keys()):
                raise ValueError("retained immutable settings provider receipt differs from prior policy")
    if target_family == "item_stack_limits" and (not isinstance(before, dict)
            or before.get("sha256") != old["sha256"] or before.get("namespace") not in old["mods"]):
        raise ValueError("retained item stack profile differs from the protected primary")
    if target_family == "machine_owners" and (not isinstance(before, dict)
            or old["mods"] != [before.get("namespace")] or "archive" in before):
        raise ValueError("retained machine owner policy differs from the protected primary")
    if target_family == "scalar_components" and (not isinstance(before, dict)
            or old["mods"] != [before.get("namespace")]
            or ("sha256" in before and before["sha256"] != old["sha256"])):
        raise ValueError("retained scalar component policy differs from the protected primary")
    reviewed_rules = inputs[port / rule]
    if reviewed_rules != prior_binding_input(port, rule, head):
        raise ValueError(f"render-only {label} need the exact current HEAD tracked rule")
    if reviewed_rules is None or hashlib.sha256(reviewed_rules).hexdigest() != port_sync.digest(reviewed_rules):
        raise ValueError(f"render-only {label} require exact raw current rule bytes")
    after = decode(reviewed_rules, port / rule)[0]
    old_output = observe(output, record["sha256"], mutable=True)
    render = {
        "settings": port_settings.render_locked_json_groups,
        "maps": port_item_maps.render_locked_native_item_fuel_defaults,
        "machine": port_recipes.render_locked_machine_result_binding,
        "machine_envelopes": port_recipes.render_locked_native_machine_envelope_binding,
        "models": port_state_models.render_locked_native_pose_rows,
        "layouts": port_layouts.render_locked_fixed_saved_banks,
        "native_screen_slots": port_layouts.render_locked_native_screen_slots,
        "block_defaults": port_blocks.render_locked_boolean_variants,
        "block_domain_fragments": port_blocks.render_locked_domain_fragments,
        "item_stack_limits": port_item_profiles.render_locked_native_stack_limit_binding,
        "machine_owners": port_factory_block_entities.render_locked_native_machine_owner_unions,
        "tool": port_item_profiles.render_retained_native_armor,
        "scalar_components": port_factory_components.render_locked_native_scalar_stack_bindings,
    }[binding_family]
    expected = render(old_output, before, after)
    current_record = dict(record, sha256=port_sync.digest(expected),
                          rules={**record["rules"], rule: port_sync.digest(reviewed_rules)})
    updated = dict(old, modules={**old["modules"], target_family: current_record})
    new_lock = (json.dumps(updated, sort_keys=True, indent=2) + "\n").encode()
    if len(expected) > 4 << 20 or len(new_lock) > 4 << 20:
        raise ValueError("rendered binding pair exceeds the retained proof bound")
    pair = (inputs[port / output], inputs[port / LOCK])
    if pair == (old_output, old_lock):
        files = {port / output: expected, port / LOCK: new_lock}
    elif pair == (expected, new_lock):
        files = {}
    else:
        raise ValueError(f"{port}: {label} output and lock are not the exact old or complete rendered pair")
    evidence = {
        "settings": "retained protected settings literals; binding render only",
        "maps": "retained protected standalone item fuel operands; native defaults render only",
        "machine": "retained protected machine codec; native result binding render only",
        "machine_envelopes": "retained protected machine family and compiled defaults; native envelope render only",
        "models": "retained protected model pose selectors; native registration rows render only",
        "layouts": "retained protected physical width and saved bank wire; binding render only",
        "native_screen_slots": "retained protected physical device and player geometry; native screen binding render only",
        "block_defaults": "retained protected complete boolean defaults; native state order binding render only",
        "block_domain_fragments": "retained protected enum or integer domains; native property fragment render only",
        "item_stack_limits": "retained protected item stack operands; native ID binding render only",
        "machine_owners": "retained protected machine owner arrays and capability aliases; native registration union render only",
        "tool": "retained protected standalone compiled armor facts; guarded native encoder adoption only",
        "scalar_components": "retained protected scalar registration and codec; native stack path render only",
    }[binding_family]
    row = dict(port=str(port), modules=[target_family], changes=[p.relative_to(port).as_posix() for p in files],
               evidence=evidence, fresh_archive_verified=False,
               prior_commit=revision, primary_sha256=old["sha256"],
               prior_rule_sha256=record["rules"][rule], prior_output_sha256=record["sha256"],
               prior_lock_sha256=hashlib.sha256(old_lock).hexdigest() if old_lock is not None else None,
               rendered_rule_sha256=current_record["rules"][rule], rendered_output_sha256=current_record["sha256"],
               retained_siblings=sorted(old["modules"].keys() - {target_family}))
    if settings and provider_name in record["rules"]:
        row["retained_settings_provider_receipt_sha256"] = record["rules"][provider_name]
    if binding_family == "block_domain_fragments" and "archive" in before:
        row["retained_domain_archive"] = before["archive"]
    if machine:
        row["retained_machine_resources"] = dict(record.get("resources", {}))
    if poses:
        row["retained_model_resources"] = dict(record.get("resources", {}))
    if target_family == "scalar_components" and "archive" in before:
        row["retained_scalar_archive"] = dict(before["archive"])
    if armor:
        row["retained_compiled_proof"] = RETAINED_ARMOR_PROOF
        row["initial_lock"] = old_lock is None
    return row, inputs, prior, files


def prepare_locked_json_settings(port, revision, head):
    return prepare_locked_binding(port, revision, head, "settings")


# Only the actual generated pair may be included in this opt-in receipt.
LOCKED_PATCH_RECEIPT_MAX = 64 << 10


def _locked_patch_splice(relative, before, after, budget):
    """Canonical reversible byte splice, never a normalized text diff."""
    if not isinstance(before, bytes) or not isinstance(after, bytes) or before == after:
        raise ValueError("expected one changed exact retained binding file")
    limit = min(len(before), len(after))
    offset = limit if before[:limit] == after[:limit] else next(
        i for i in range(limit) if before[i] != after[i])
    remaining = limit - offset
    tail = next((i for i in range(remaining)
                 if before[len(before) - 1 - i] != after[len(after) - 1 - i]), remaining)
    remove_count = len(before) - offset - tail
    insert_count = len(after) - offset - tail
    used = remove_count + insert_count
    if used > budget:
        raise ValueError("locked binding patch receipt exceeds the aggregate changed byte bound")
    removed = before[offset:offset + remove_count]
    inserted = after[offset:offset + insert_count]
    if (before[:offset] + inserted + before[offset + remove_count:] != after
            or after[:offset] + removed + after[offset + insert_count:] != before):
        raise ValueError("locked binding patch receipt is not exactly reversible")
    return dict(
        path=relative, format="byte-splice-v1", offset=offset,
        before_bytes=len(before), before_sha256=hashlib.sha256(before).hexdigest(),
        after_bytes=len(after), after_sha256=hashlib.sha256(after).hexdigest(),
        removed_b64=base64.b64encode(removed).decode("ascii"),
        inserted_b64=base64.b64encode(inserted).decode("ascii"),
    ), used


def _locked_patch_receipts(rows, prepared):
    remaining = LOCKED_PATCH_RECEIPT_MAX
    for row, (port, inputs, _, planned) in zip(rows, prepared, strict=True):
        row["patch_receipt"] = []
        if not planned:
            continue
        output = output_path(port, row["modules"][0])
        owned = {port / output, port / LOCK}
        if (not output.startswith("src/") or not output.endswith(".rs")
                or set(planned) != owned or len(row["changes"]) != 2
                or {port / name for name in row["changes"]} != owned):
            raise ValueError("patch receipt requires the exact selected generated Rust and lock pair")
        for relative in row["changes"]:
            path = port / relative
            before, after = inputs.get(path), planned[path]
            if not isinstance(before, bytes) or not isinstance(after, bytes):
                raise ValueError("patch receipt requires exact generated pair bytes")
            if relative == LOCK:
                old, new = json.loads(before), json.loads(after)
                family = row["modules"][0]
                canonical_old = (json.dumps(old, sort_keys=True, indent=2) + "\n").encode()
                canonical_new = (json.dumps(new, sort_keys=True, indent=2) + "\n").encode()
                if (before != canonical_old or after != canonical_new
                        or new != {**old, "modules": {**old["modules"], family: new["modules"][family]}}):
                    raise ValueError("patch receipt requires canonical lock bytes and only the selected lock row")
            elif not after.startswith(before):
                raise ValueError("patch receipt requires the exact prior generated Rust prefix")
            record, used = _locked_patch_splice(relative, before, after, remaining)
            remaining -= used
            row["patch_receipt"].append(record)


def render_locked_binding(entries, revision, target_family, *, write=False, receipt_patch=False):
    """Separate explicit parent-only batch, not a fallback for normal archive qualification."""
    if type(receipt_patch) is not bool:
        raise ValueError("expected explicit Boolean patch receipt selection")
    if target_family not in LOCKED_BINDINGS:
        raise ValueError("unsupported retained native binding family")
    label = LOCKED_BINDINGS[target_family]
    refs = protected_binding_revision(revision)
    if (not isinstance(entries, list) or not 1 <= len(entries) <= 32
            or any(not isinstance(entry, dict) or entry.keys() != {"port"}
                   or not isinstance(entry["port"], str) for entry in entries)):
        raise ValueError("expected an exact nonempty port-only render manifest")
    rows, prepared, ports = [], [], set()
    for entry in entries:
        port = Path(entry["port"])
        if port.absolute().parent != ROOT.resolve(strict=True) / "mods" or port.absolute() in ports:
            raise ValueError(f"render-only {label} require distinct direct mods/ ports")
        port = safe_path(port.absolute(), directory=True).resolve(strict=True)
        ports.add(port)
        row, inputs, prior, files = prepare_locked_binding(port, revision, refs[1], target_family)
        rows.append(row)
        prepared.append((port, inputs, prior, files))
    if receipt_patch:
        _locked_patch_receipts(rows, prepared)
    if protected_binding_revision(revision) != refs:
        raise ValueError("protected or current revision changed during binding rendering")
    for port, inputs, prior, _ in prepared:
        if (any(binding_current(path) != raw for path, raw in inputs.items())
                or any(prior_binding_root_input(path.relative_to(ROOT.resolve(strict=True)).as_posix(), revision,
                                                allow_missing=raw is None) != raw for path, raw in prior.items())):
            raise ValueError(f"{port}: tracked or current inputs changed during binding rendering")
    if protected_binding_revision(revision) != refs:
        raise ValueError("protected or current revision changed before binding publication")
    if write:
        # Every port must have completed preflight. Publish all output files before
        # replacing their old lock receipts; a partial pair is never accepted.
        files = {path: raw for _, _, _, planned in prepared for path, raw in planned.items() if path.name != LOCK}
        files.update({path: raw for _, _, _, planned in prepared for path, raw in planned.items() if path.name == LOCK})
        write_files(files)
        if any(binding_current(path) != files.get(path, raw)
               for _, inputs, _, _ in prepared for path, raw in inputs.items()):
            raise ValueError("locked binding output or unchanged sibling failed the publication readback")
    return rows


def render_locked_json_settings(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "settings", write=write)


def render_locked_native_item_fuel_defaults(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "maps", write=write)


def render_locked_machine_results(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "machine", write=write)


def render_locked_native_machine_envelopes(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "machine_envelopes", write=write)


def render_locked_native_pose_rows(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "models", write=write)


def render_locked_saved_banks(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "layouts", write=write)


def render_locked_native_screen_slots(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "native_screen_slots", write=write)


def render_locked_boolean_variants(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "block_defaults", write=write)


def render_locked_domain_fragments(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "block_domain_fragments", write=write)


def render_locked_native_stack_limits(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "item_stack_limits", write=write)


def render_locked_native_machine_owner_unions(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "machine_owners", write=write)


def render_locked_native_armor_components(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "tool", write=write)


def render_locked_native_scalar_stack_bindings(entries, revision, *, write=False):
    return render_locked_binding(entries, revision, "scalar_components", write=write)


def check_machine_extension_policies(before, after):
    """Append exact new primary-release owner groups without changing old authority."""
    def other(policy):
        return json.dumps({k: v for k, v in policy.items() if k != "groups"},
                          sort_keys=True, separators=(",", ":"))

    if (not isinstance(before, dict) or not isinstance(after, dict)
            or "archive" in before or "archive" in after or other(before) != other(after)):
        raise ValueError("machine-owner extension requires unchanged primary registration rules")
    prior, selected = before.get("groups"), after.get("groups")
    if (not isinstance(prior, list) or not isinstance(selected, list)
            or not 1 <= len(prior) < len(selected) <= 16
            or not all(isinstance(group, str) and re.fullmatch(r"[A-Z][A-Z0-9_]{0,39}", group)
                       for group in selected)
            or len(set(selected)) != len(selected) or selected[:len(prior)] != prior):
        raise ValueError("machine-owner extension must append distinct groups")


def layout_extension_spec(key):
    if key == "constructor_widths":
        return port_layouts.width_rules, port_layouts.width_sources, "constructor-width", "width", "usize"
    if key == "inventory_limits":
        return port_layouts.inventory_limit_rules, port_layouts.inventory_limit_sources, "inventory-limit", "limit", "u8"
    raise ValueError("unsupported additive layout extension")


def check_layout_extension_policies(before, after, key):
    """Only add a single reviewed layout scalar family and newly selected watches."""
    parse, sources, label, noun, _ = layout_extension_spec(key)

    def other(policy):
        return json.dumps({k: v for k, v in policy.items() if k not in {key, "watch"}},
                          sort_keys=True, separators=(",", ":"))

    if not isinstance(before, dict) or not isinstance(after, dict) or other(before) != other(after):
        raise ValueError(f"{label} extension cannot change another layout rule")
    prior = parse(before.get(key, {}))
    selected = parse(after.get(key, {}))
    added = selected.keys() - prior.keys()
    if not added or any(name not in selected
                        or json.dumps(selected[name], sort_keys=True) != json.dumps(rule, sort_keys=True)
                        for name, rule in prior.items()):
        raise ValueError(f"{label} extension cannot edit or retire an existing {noun}")
    old_watch = before.get("watch", [])
    new_watch = after.get("watch", [])
    allowed = {cls for name in added for cls in sources(selected[name])}
    if (not isinstance(old_watch, list) or not isinstance(new_watch, list)
            or not all(isinstance(cls, str) for cls in old_watch + new_watch)
            or len(set(new_watch)) != len(new_watch) or new_watch[:len(old_watch)] != old_watch
            or set(new_watch[len(old_watch):]) - allowed):
        raise ValueError(f"{label} extension may only append newly selected class watches")


def layout_screen_inputs(port, policy):
    """Capture the exact local catalog files consulted by the existing geometry guard."""
    panels = port_menu_slots.rules(policy.get("menus", {}))
    return {port / "resources/assets" / key.partition(":")[0] / "moddedmc/screens.json" for key in panels}


def extension_before(port, current, old, inputs, extension_rules):
    family, previous_rules, reviewed_rules, layout_key = extension_rules
    rule = port / f"{family}-rules.json"
    output = port / output_path(port, family)
    if inputs.get(rule) != reviewed_rules or old["sha256"] != current["sha256"]:
        raise ValueError("extension requires unchanged reviewed rules and primary release")
    before_policy = extension_policies(port, old, previous_rules, reviewed_rules, family, layout_key)
    if family == "block_defaults":
        before, proof = port_blocks.block_defaults_module(current["jar"], before_policy, current["sha256"])
    elif family == "block_strengths":
        before, proof = port_factory_strength.released_strength_module(
            current["jar"], before_policy, current["sha256"])
    elif family == "machine_owners":
        proof = port_factory_block_entities.machine_owners(current["jar"], before_policy, expected=current["sha256"])
        before = port_factory_block_entities.machine_module(proof, before_policy)
    elif family == "settings":
        evidence = port_settings.scan(current["jar"], expected=current["sha256"])
        proof = port_settings.select(evidence, before_policy)
        before = port_settings.module_for_policy(proof, before_policy)
    else:
        # The selected actual layout families use only their unchanged primary
        # release for value-box proof. A separate library needs its own review.
        if (library := before_policy.get("value_box_library")) is not None and (
                not isinstance(library, dict) or library.get("sha256") != current["sha256"]
                or library.get("jar") != Path(current["jar"]).name):
            raise ValueError(f"{layout_extension_spec(layout_key)[2]} extension requires the unchanged primary layout library")
        project_record = port / port_sync.LOCK
        inputs.update(read_inputs([project_record, *layout_screen_inputs(port, before_policy)]))
        if inputs[project_record] is not None:
            raise ValueError(f"{port}: refresh generated projects with --projects")
        proof = port_layouts.select(current["jar"], before_policy, expected=current["sha256"])
        port_menu_slots.check(port, proof.get("menus", {}))
        before = port_layouts.module(proof)
    if port_sync.digest(before) != old["modules"][family]["sha256"] or inputs.get(output) != before:
        raise ValueError(f"cannot reproduce exact previous {family} output")
    return proof, before


def check_extension(port, new, products, inputs, extension_rules, original):
    family, previous_rules, reviewed_rules, layout_key = extension_rules
    proof, before = original
    rule = port / f"{family}-rules.json"
    if new["modules"][family]["rules"] != {rule.name: port_sync.digest(inputs[rule])}:
        raise ValueError("rules changed during extension rendering")
    if family == "settings":
        before_policy = decode(previous_rules, rule)[0]
        after_policy = decode(reviewed_rules, rule)[0]
        names = check_settings_extension_policies(before_policy, after_policy)
        selected = products["settings_fields"]
        if (set(selected) != set(proof) | names or set(proof) & names
                or any(json.dumps(selected[key], sort_keys=True) != json.dumps(value, sort_keys=True)
                       for key, value in proof.items())):
            raise ValueError("settings extension changed an existing released scalar proof")
        retained = port_settings.module_for_policy({key: selected[key] for key in proof}, before_policy)
        expected = port_settings.module_for_policy(selected, after_policy)
        if (retained != before or products["settings"] != expected
                or ("json_groups" in after_policy and not expected.startswith(before))):
            raise ValueError("settings extension changed existing generated defaults")
        return
    selected = products[family + "_source"]
    if family == "block_defaults":
        if (any(selected.get(name) != value for name, value in proof.items())
                or set(selected) <= set(proof)):
            raise ValueError("block-default extension changed existing released proof")
        return

    if family == "block_strengths":
        before_policy = decode(previous_rules, rule)[0]
        after_policy = decode(reviewed_rules, rule)[0]
        added = port_factory_strength.extension_bindings(before_policy, after_policy)
        if (set(selected) != set(proof) | added or set(proof) & added
                or any(selected.get(name) != row for name, row in proof.items())
                or port_factory_strength.strength_module({name: selected[name] for name in proof}) != before
                or port_factory_strength.strength_module(selected) != products[family]):
            raise ValueError("strength extension changed existing released argument proof")
        return

    if family == "machine_owners":
        before_policy = decode(previous_rules, rule)[0]
        after_policy = decode(reviewed_rules, rule)[0]
        previous = {name: selected.get(name) for name in proof}
        if (set(selected) != set(after_policy["groups"]) or set(proof) >= set(selected)
                or json.dumps(previous, sort_keys=True) != json.dumps(proof, sort_keys=True)
                or port_factory_block_entities.machine_module(previous, before_policy) != before
                or port_factory_block_entities.machine_module(selected, after_policy) != products[family]):
            raise ValueError("machine-owner extension changed existing released proof")
        occupied = {ident for row in proof.values() for ident in row.get("native_blocks", row["blocks"])}
        for name in sorted(selected.keys() - proof.keys()):
            row = selected[name]
            added = set(row.get("native_blocks", row["blocks"]))
            if not added or occupied & added:
                raise ValueError("machine-owner extension overlaps an existing physical block")
            occupied.update(added)
        return

    # Require exact old layout proof and generated bytes apart from the new
    # scalar constants and their reviewed class watches.
    before_policy = decode(previous_rules, rule)[0]
    after_policy = decode(reviewed_rules, rule)[0]
    _, sources, label, _, rust_type = layout_extension_spec(layout_key)
    old_values = proof.get(layout_key, {})
    new_values = selected.get(layout_key, {})
    new_names = set(after_policy[layout_key]) - set(old_values)
    old_watch = proof["watched"]
    new_watch = selected["watched"]
    added_watch = {cls + ".class" for cls in after_policy.get("watch", [])
                   if cls not in before_policy.get("watch", [])}
    if layout_key == "inventory_limits":
        # Physical limit proofs automatically watch all of their real source classes.
        added_watch.update(cls + ".class" for name in new_names for cls in sources(after_policy[layout_key][name]))
    if (set(new_values) != set(after_policy[layout_key])
            or not new_names or any(new_values.get(name) != value for name, value in old_values.items())
            or json.dumps({k: v for k, v in selected.items() if k not in {layout_key, "watched"}},
                          sort_keys=True)
            != json.dumps({k: v for k, v in proof.items() if k not in {layout_key, "watched"}},
                          sort_keys=True)
            or any(new_watch.get(name) != value for name, value in old_watch.items())
            or set(new_watch) != set(old_watch) | added_watch):
        raise ValueError(f"{label} extension changed existing released layout proof")
    remaining = products[family]
    for name in sorted(new_names):
        raw = f"pub(crate) const {name}: {rust_type} = {new_values[name]};\n".encode()
        if remaining.count(raw) != 1:
            raise ValueError(f"{label} extension did not generate the exact new constant")
        remaining = remaining.replace(raw, b"", 1)
    if remaining != before:
        raise ValueError(f"{label} extension changed existing generated layout bytes")
    screen_inputs = layout_screen_inputs(port, before_policy)
    if read_inputs(screen_inputs) != {path: inputs[path] for path in screen_inputs}:
        raise ValueError("layout screen catalog changed during extension rendering")


_UNPLANNED_LOCK = object()


def _initial_families(families):
    if (not isinstance(families, (list, tuple, set, frozenset)) or not families
            or not all(isinstance(name, str) and name in RUST for name in families)
            or len(set(families)) != len(families)):
        raise ValueError("choose distinct reviewed initial module families")
    return set(families)


def _prepare_initial(port, jar, families, expected, planned_lock=_UNPLANNED_LOCK):
    """Read/render one port without publishing any file, even in a worker."""
    port, jar = Path(port), Path(jar)
    names = _initial_families(families)
    if expected is not None and (not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected)):
        raise ValueError("expected an exact initial release SHA-256")
    record = port / LOCK
    if safe_path(port / port_sync.LOCK).exists():
        raise ValueError(f"{port}: refresh generated projects with --projects")
    old = read_lock(port)
    if planned_lock is not _UNPLANNED_LOCK and old != planned_lock:
        raise ValueError(f"{record} changed during initial module evidence planning")
    if old and names & old["modules"].keys():
        raise ValueError(f"{port}: already adopted modules must use normal --modules")
    if old is None and expected is None:
        raise ValueError("initial modules require an explicit release SHA-256 without an existing receipt")
    inputs = snapshot(port, names)
    project_record = port / port_sync.LOCK
    inputs.update(read_inputs([project_record]))
    if inputs[project_record] is not None:
        raise ValueError(f"{port}: refresh generated projects with --projects")
    if old != (decode(inputs[record], record)[0] if inputs[record] is not None else None):
        raise ValueError(f"{record} changed during initial module planning")
    if inputs[port / "Cargo.toml"] is None:
        raise ValueError(f"{port}: expected an existing Rust port")

    with reuse_release_metadata(), reuse_class_tables():
        current = dict(port=str(port), jar=str(jar), sha256=Release(jar, normalize=False).sha256)
        digest = current["sha256"]
        if expected is not None and digest != expected:
            raise ValueError("initial module release differs from the explicit pin")
        if old and digest != old["sha256"] and not pinned_gameplay_adoption(port, current, old, inputs, names):
            raise ValueError("initial module release is not the primary or reviewed alternate receipt source")
        # A new selected independent family may explicitly use another
        # gameplay archive. Make that exact archive the input, not a primary
        # JAR with an implicit sibling selection and different receipt SHA.
        for family in sorted(names):
            rule = port / f"{family}-rules.json"
            if (data := inputs.get(rule)) is not None:
                policy = decode(data, rule)[0]
                if isinstance(policy, dict) and "archive" in policy:
                    source, pin = port_hooks.reviewed_gameplay_archive(jar, policy["archive"])
                    if source != jar or pin != digest:
                        raise ValueError(f"{family}: supply the exact reviewed alternate archive")
        # Survey only the new selected modules, not every previously adopted
        # family. A selected behavior module still uses the full prior survey.
        rows = iter(_module_evidence([dict(port=str(port), jar=str(jar))], {port: None}, names))
        analysis = next(rows)
        if analysis["sha256"] != digest or next(rows, None) is not None:
            raise ValueError("initial module release changed during evidence planning")
        lock, products = render(analysis, names)
        if old and (old["package"] != lock["package"] or old["mods"] != lock["mods"]):
            raise ValueError("initial module release changed upstream or package identity")

    outputs = {}
    fixed = {port / output_path(port, name) for name in names}
    reserved = set(inputs) - fixed
    for name in sorted(names):
        resources = products.get(f"{name}_resources", {})
        relative_output = output_path(port, name)
        if relative_output in resources:
            raise ValueError(f"{name}: resource cannot replace its initial module output")
        files = {relative_output: products[name], **resources}
        for relative, raw in files.items():
            relative = Path(relative)
            if relative.is_absolute() or not relative.parts or ".." in relative.parts:
                raise ValueError("invalid initial module output path")
            path = safe_path(port / relative)
            if path in reserved:
                raise ValueError(f"{path}: cannot write a receipt, policy or port input during initial generation")
            if path in outputs and outputs[path] != raw:
                raise ValueError(f"{path}: conflicting initial module outputs")
            outputs[path] = raw
    inputs.update(read_inputs(path for path in outputs if path not in inputs))
    pending = {}
    for path, raw in outputs.items():
        if inputs[path] is None:
            pending[path] = raw
        elif port_sync.digest(inputs[path]) != port_sync.digest(raw):
            raise ValueError(f"{path}: initial generation refuses local edits")
    row = dict(port=str(port), sha256=digest, modules=sorted(names),
               changes=[path.relative_to(port).as_posix() for path in sorted(pending)],
               receipt_written=False)
    generated = {path.relative_to(port).as_posix(): hashlib.sha256(raw).hexdigest()
                 for path, raw in sorted(outputs.items())}
    return row, inputs, pending, generated


def _verify_initial(sources, baselines, *, detailed=False):
    # The existing receipt is never part of writes. All observed inputs and
    # exact release pins must still match before any missing-only publication.
    for jar, digest in dict.fromkeys(sources):
        with open(jar, "rb") as source:
            if hashlib.file_digest(source, "sha256").hexdigest() != digest:
                prefix = f"{jar}: " if detailed else ""
                raise ValueError(prefix + "initial module release changed during analysis")
    for port, inputs in baselines:
        if read_inputs(inputs) != inputs:
            prefix = f"{port}: " if detailed else ""
            raise ValueError(prefix + "initial module inputs changed during analysis")


def initial_modules(port, jar, families, *, expected=None, write=False):
    """Create only missing new reviewed outputs; a later --adopt owns the receipt."""
    row, inputs, pending, _ = _prepare_initial(port, jar, families, expected)
    _verify_initial([(Path(jar), row["sha256"])], [(Path(port), inputs)])
    if write:
        write_files(pending, missing_only=True)
    return row


def prepare(port, current, previous, adopt, regenerate=(), bind_factory=(), factory_group=(),
            planned_lock=_UNPLANNED_LOCK, *, extension_rules=None):
    record = port / LOCK
    if safe_path(port / port_sync.LOCK).exists():
        raise ValueError(f"{port}: refresh generated projects with --projects")
    old = read_lock(port)
    if planned_lock is not _UNPLANNED_LOCK and old != planned_lock:
        raise ValueError(f"{record} changed during module evidence planning")
    if not (old or adopt):
        raise ValueError(f"{port}: first reproduce reviewed files with --adopt")
    extension_family = extension_rules[0] if extension_rules is not None else None
    if extension_rules is not None and (not old or previous is not None or adopt or regenerate or bind_factory
                                        or extension_family not in old["modules"]
                                        or current["sha256"] != old["sha256"]):
        raise ValueError("extension needs the unchanged primary release and existing receipt")
    names = set(old["modules"] if old else ()) | set(adopt)
    inputs = snapshot(port, names)
    if old != (decode(inputs[record], record)[0] if inputs[record] is not None else None):
        raise ValueError(f"{record} changed during module analysis")
    if inputs[port / "Cargo.toml"] is None:
        raise ValueError(f"{port}: expected an existing Rust port")
    separate = (old and old["sha256"] != current["sha256"] and previous is None
                and not regenerate and not bind_factory and pinned_gameplay_adoption(port, current, old, inputs, adopt))
    if separate:
        names = set(adopt)
    extension_proof = (extension_before(port, current, old, inputs, extension_rules)
                       if extension_rules is not None else None)
    lock, products = render(current, names)
    if extension_proof is not None:
        check_extension(port, lock, products, inputs, extension_rules, extension_proof)
    pending = {}
    if separate:
        if old["mods"] != lock["mods"] or old["package"] != lock["package"]:
            raise ValueError(f"{port}: upstream or package identity changed")
        lock = {**old, "modules": {**old["modules"], **lock["modules"]}}
    elif old:
        if old["mods"] != lock["mods"] or old["package"] != lock["package"]:
            raise ValueError(f"{port}: upstream or package identity changed")
        if old["sha256"] != current["sha256"]:
            if regenerate:
                raise ValueError(f"{port}: regenerate only on the recorded release")
            if adopt or not previous or previous["sha256"] != old["sha256"]:
                raise ValueError(f"{port}: provide the recorded release as against ({old['sha256']})")
            baseline, before = render(previous, names)
            if baseline != old:
                raise ValueError(f"{port}: cannot reproduce the recorded policy and generator outputs")
            if "spawn" in names and (retired := before["pools"] - products["pools"]):
                raise ValueError(f"{port}: review retired spawn {min(retired)}")
            if "maps" in names and (retired := before["map_keys"] - products["map_keys"]):
                raise ValueError(f"{port}: review retired or reclassified data map entry {min(retired)}")
            if "settings" in names:
                port_settings.check_update(before["settings_fields"], products["settings_fields"])
            if "layouts" in names:
                port_layouts.check_update(before["layouts_source"], products["layouts_source"])
            if "models" in names:
                port_state_models.check_update(before["models_source"], products["models_source"])
            if "fluids" in names:
                port_fluids.check_update(before["fluids_source"], products["fluids_source"])
            if "entity_traits" in names:
                updated = products["entity_trait_memberships"]
                for trait, rows in before["entity_trait_memberships"].items():
                    for ident, flag in rows.items():
                        if flag is not None and updated.get(trait, {}).get(ident) is None:
                            raise ValueError(f"{ident}: review unresolved entity trait {trait}")
            if "item_cooldowns" in names and before["item_cooldowns_source"] != products["item_cooldowns_source"]:
                raise ValueError(f"{port}: review changed actual item cooldown operands")
            if "damage_keys" in names and before["damage_keys_source"] != products["damage_keys_source"]:
                raise ValueError(f"{port}: review changed released damage type identities")
            if "world_cues" in names and before["world_cues_source"] != products["world_cues_source"]:
                raise ValueError(f"{port}: review changed released world cue operands")
            if "persisted" in names and before["persisted_source"] != products["persisted_source"]:
                raise ValueError(f"{port}: review changed saved-field keys or types before migrating worlds")
            if "block_defaults" in names and before["block_defaults_source"] != products["block_defaults_source"]:
                raise ValueError(f"{port}: review changed released block defaults before migrating worlds")
            if "machine_owners" in names and before["machine_owners_source"] != products["machine_owners_source"]:
                raise ValueError(f"{port}: review changed released machine owners before migrating worlds")
            if "block_shapes" in names and before["block_shapes_source"] != products["block_shapes_source"]:
                raise ValueError(f"{port}: review changed released block shapes before migrating worlds")
            if "scalar_components" in names and before["scalar_components_source"] != products["scalar_components_source"]:
                raise ValueError(f"{port}: review changed released scalar component IDs or codecs before migrating stacks")
            if "book" in names:
                for key, gate in before["book_gates"].items():
                    if products["book_gates"].get(key) != gate:
                        raise ValueError(f"{port}: review retired page or changed access for {key}")
            if names & {"egg", "entity", "colors"}:
                eggs = current["entities"]["eggs"]
                for key, row in previous["entities"]["eggs"].items():
                    if eggs.get(key, {}).get("entity") != row["entity"]:
                        raise ValueError(f"{port}: review renamed or retargeted egg {key}")
        else:
            for name, prior in old["modules"].items():
                expected = lock["modules"][name]
                if name in regenerate:
                    if prior.get("rules") != expected["rules"]:
                        raise ValueError(f"{port}: {name} policy changed, review before adoption")
                    # Only the generator output may change. Check the on-disk bytes below.
                    continue
                if extension_rules is not None and name == extension_family:
                    continue  # Exact old and new selected authority was verified above.
                if name not in adopt and prior != expected:
                    raise ValueError(f"{port}: {name} policy or generator changed, review before adoption")

    for name in sorted(names):
        prior = old["modules"].get(name, {}) if old else {}
        # Only regenerated, validated paths can name resources. Never open a path from the old lock.
        resources = products.get(f"{name}_resources", {})
        scopes = products.get(f"{name}_resource_scopes", {})
        recorded = prior.get("resources", {})
        if not isinstance(recorded, dict) or (name not in adopt and recorded.keys() != resources.keys()):
            raise ValueError(f"{port}: review changed {name} resource membership")
        inputs.update(read_inputs(port / relative for relative in resources))
        outputs = {output_path(port, name): products[name], **resources}
        for relative, raw in outputs.items():
            path = port / relative
            if inputs[path] is None:
                raise ValueError(f"missing reviewed file {path}")
            found = port_sync.digest(inputs[path])
            if found == port_sync.digest(raw):
                continue  # Also permits a retry interrupted before the receipt was written.
            if name in adopt:
                raise ValueError(f"{path}: adoption requires an exact generated match")
            previous_digest = prior.get("sha256") if relative == output_path(port, name) else recorded[relative]
            prior_content = resource_digest(inputs[path], scopes[relative]) if relative in scopes else found
            if prior_content != previous_digest:
                raise ValueError(f"locally edited {path}")
            pending[path] = raw
    if bind_factory:
        # The existing policy and every generated byte must reproduce before extending it.
        if "factory" not in names or lock != old or pending:
            raise ValueError(f"{port}: bind factories only on the unchanged recorded release")
        policy = port / port_factories.RULES
        rule = decode(inputs[policy], policy)[0]
        family = port_factories.group(rule, factory_group)
        if set(bind_factory) - family["bindings"].keys():
            selected, _, _ = port_factories.resolve(current["jar"], rule, digest=current["sha256"],
                                                     additions=bind_factory, factory_group=factory_group)
            family["bindings"] = dict(sorted(family["bindings"].items()))
            pending[policy] = (json.dumps(rule, indent=2) + "\n").encode()
            output = port / port_factories.OUTPUT
            pending[output] = port_factories.module(selected)
            receipt = lock["modules"]["factory"]
            receipt["rules"][policy.name] = port_sync.digest(pending[policy])
            receipt["sha256"] = port_sync.digest(pending[output])
    if lock != old:
        pending[record] = (json.dumps(lock, sort_keys=True, indent=2) + "\n").encode()
    return inputs, pending, lock


# Machine, layout, settings, etc. use their own exact class/resource
# readers. Behavioral module generation needs only the declared derived
# analyses; the complete behavior visitor still establishes member evidence.
BEHAVIOR_FAMILIES = port_goals.MODULE_EVIDENCE.keys()


def _module_evidence(scans, planned_locks, adopt):
    """Stream the exact release evidence required by each reviewed module.

    Current and against entries share the same frozen policy demand. The
    grouped behavior reader preserves the full class/data selection, but
    only constructs the derived family representations consumed by rendering.
    Full --plan, --goals and other standalone surveys are unaffected.
    """
    requirements = []
    for row in scans:
        lock = planned_locks[Path(row["port"])]
        names = set(lock["modules"] if lock else ()) | set(adopt)
        requirements.append(names & BEHAVIOR_FAMILIES)
    selected = [(row, names) for row, names in zip(scans, requirements, strict=True) if names]
    surveyed = iter(port_goals.module_rows(selected) if selected else ())
    for row, needed in zip(scans, requirements, strict=True):
        if needed:
            current = next(surveyed, None)
            if current is None:
                raise ValueError("missing behavior survey during module refresh")
        else:
            # Verify this machine-only release immediately before its prepare.
            # Do not evict its bounded raw/source cache by inflating every
            # unrelated release in the batch before any generator starts.
            current = dict(row, sha256=Release(row["jar"], normalize=False).sha256)
        if current["port"] != row["port"] or Path(current["jar"]) != Path(row["jar"]):
            raise ValueError("module evidence release order differs")
        yield current
    if next(surveyed, None) is not None:
        raise ValueError("unexpected behavior survey during module refresh")


def _policy_archives(jar, name, policy, digests):
    """Identify only the sibling paths consumed by the existing reviewed families."""
    if not isinstance(policy, dict):
        return
    if "archive" in policy:
        source, digest = port_hooks.reviewed_gameplay_archive(jar, policy["archive"])
        yield source, digest
        if name == "parts":
            jar = source  # The primary partial policy can select an alternate first.
    if name == "parts":
        groups = policy.get("groups", {})
        if not isinstance(groups, dict):
            raise ValueError("invalid partial groups")
        for group in groups.values():
            if isinstance(group, dict) and "dependency" in group:
                dep = port_state_models.dependency_partial_policy(group["dependency"], policy.get("namespace"))
                yield sibling_release_path(jar, dep["file"], dep["sha256"]), dep["sha256"]
    elif name == "fluids":
        rule = policy.get("bucket_items", {})
        if isinstance(rule, dict) and "provider" in rule:
            if set(rule) != {"member", "sha256", "provider", "provider_sha256"}:
                raise ValueError("invalid bucket item provider")
            yield sibling_release_path(jar, rule["provider"], rule["provider_sha256"]), rule["provider_sha256"]
    elif name == "layouts" and (library := policy.get("value_box_library")) is not None:
        if (not isinstance(library, dict) or set(library) != {"jar", "sha256"}
                or not isinstance(library["jar"], str) or not re.fullmatch(r"[a-zA-Z0-9.+_-]{1,110}\.jar", library["jar"])
                or not isinstance(library["sha256"], str) or not re.fullmatch(r"[a-f0-9]{64}", library["sha256"])):
            raise ValueError("invalid pinned value-box library")
        # Match the real layout reader's primary-vs-sibling selection, even
        # when the caller's primary has a different filename from the pin.
        if jar not in digests:
            with jar.open("rb") as source:
                digests[jar] = hashlib.file_digest(source, "sha256").hexdigest()
        path = jar if digests[jar] == library["sha256"] else sibling_release_path(
            jar, library["jar"], library["sha256"])
        yield path, library["sha256"]
    elif name in {"material", "stress"} and "dependency" in policy:
        dep = policy["dependency"]
        if not isinstance(dep, dict) or set(dep) != {"jar", "sha256", "classes"}:
            raise ValueError("invalid material dependency pin")
        yield sibling_release_path(jar, dep["jar"], dep["sha256"]), dep["sha256"]


def _source_plan(entries, planned_locks, *, initial=None, required_rules=None):
    """Find exact typed source dependencies and physical archive independence."""
    roots, shared = [], set()
    alternates, observed, digests = {}, {}, {}
    isolated = True
    for entry in entries:
        port = Path(entry["port"])
        root = port.resolve(strict=True)
        if any(root == other or root in other.parents or other in root.parents for other in roots):
            raise ValueError("overlapping module destinations")
        roots.append(root)
        old = planned_locks[port]
        if initial is None and old is None:
            raise ValueError("missing module receipt")
        names = old["modules"] if initial is None else initial
        jars = [Path(entry[key]) for key in ("jar", "against") if key in entry]
        paths = set(jars)
        rules = sorted({rule for name in names for rule in policies(port, name)})
        observed[port] = read_inputs(rules)
        if required_rules is not None:
            rule, reviewed = required_rules[port]
            if observed[port].get(rule) != reviewed:
                raise ValueError("extension rules changed before dependency planning")
            if rule.name == "layouts-rules.json":
                policy = decode(reviewed, rule)[0]
                observed[port].update(read_inputs([port / port_sync.LOCK, *layout_screen_inputs(port, policy)]))
        for name in sorted(names):
            # Only the main family policy declares typed sibling readers.
            # Other exact local policy/receipt bytes are still observed.
            rule = port / f"{name}-rules.json"
            if (raw := observed[port].get(rule)) is None:
                continue
            policy, _ = decode(raw, rule)
            for jar in jars:
                for source, digest in _policy_archives(jar, name, policy, digests):
                    if source in alternates and alternates[source] != digest:
                        raise ValueError("conflicting module dependency pins")
                    alternates[source] = digest
                    paths.add(source)
        assets = set()
        for path in paths:
            actual = path.resolve(strict=True)
            if not actual.is_file():
                raise ValueError("missing module input archive")
            stat = actual.stat()
            assets.add(("path", actual))
            if stat.st_ino:
                assets.add(("inode", stat.st_dev, stat.st_ino))
        if assets & shared:
            isolated = False  # One physical archive keeps the shared serial reader/cache.
            if initial is None and required_rules is None:
                break  # Ordinary refresh keeps its existing early serial fallback.
        shared.update(assets)
    return alternates, observed, digests, isolated


def _parallel_sources(entries, planned_locks, *, required_rules=None):
    """Return pinned archives and observed policies only for isolated port tasks."""
    try:
        alternates, observed, digests, isolated = _source_plan(
            entries, planned_locks, required_rules=required_rules)
        if isolated:
            return alternates, observed, digests
    except (OSError, ValueError, RuntimeError):
        # The original ordered analysis owns malformed/missing input diagnostics.
        pass
    return None


def _initial_worker(task):
    entry, names, planned_lock = task
    # Existing bounded release/class scopes are created inside _prepare_initial.
    return _prepare_initial(entry["port"], entry["jar"], names, entry["sha256"], planned_lock)


def _initial_prepared(tasks, workers):
    if workers > 1:
        with ProcessPoolExecutor(max_workers=min(workers, len(tasks)), mp_context=get_context("spawn")) as pool:
            yield from pool.map(_initial_worker, tasks)
    else:
        with reuse_release_metadata(), reuse_class_tables():
            for task in tasks:
                yield _initial_worker(task)


# Only these initial families have a complete, reviewed local input
# closure in the batch planner. Other generators may consult implicit
# color, screen, sound or related port resources; use the ordinary
# single-port writer until their exact input closure is separately added.
_INITIAL_BATCH_FAMILIES = {"block_defaults", "block_shapes", "block_strengths", "item_stack_limits", "machine"}


def initial_batch(entries, families, *, write=False, jobs=1):
    """Generate new selected families for exact pinned ports, with one parent write."""
    names = _initial_families(families)
    if unsupported := names - _INITIAL_BATCH_FAMILIES:
        raise ValueError("initial batch needs complete reviewed input closure for "
                         + ", ".join(sorted(unsupported)) + "; use one explicit port")
    if not isinstance(entries, list) or not entries:
        raise ValueError("expected a nonempty JSON list of pinned initial releases")
    locks, initial_inputs, roots = {}, {}, set()
    for entry in entries:
        if (not isinstance(entry, dict) or entry.keys() != {"port", "jar", "sha256"}
                or any(not isinstance(entry[k], str) or not entry[k] for k in ("port", "jar"))
                or not isinstance(entry["sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", entry["sha256"])
                or Path(entry["jar"]).suffix.lower() != ".jar"):
            raise ValueError("initial batch entries require exact port, jar and SHA-256")
        port = safe_path(Path(entry["port"]), directory=True)
        root = port.resolve(strict=True)
        if write and (port.absolute() != ROOT / "mods" / port.name or not port.name):
            raise ValueError("an initial batch may only write directly under mods/")
        if any(root == other or root in other.parents or other in root.parents for other in roots):
            raise ValueError(f"duplicate or overlapping initial destination {port}")
        roots.add(root)
        locks[port] = read_lock(port)
        # Observe local input bytes before task admission (including a missing
        # receipt/output), not merely when each worker happens to start.
        initial_inputs[port] = snapshot(port, names)
        project = port / port_sync.LOCK
        initial_inputs[port].update(read_inputs([project]))
    alternates, observed, digests, isolated = _source_plan(entries, locks, initial=names)
    tasks = [(entry, tuple(sorted(names)), locks[Path(entry["port"])]) for entry in entries]
    workers = max(1, int(jobs or 1)) if isolated else 1
    if len(tasks) < 2:
        workers = 1
    rows, baselines, pending, sources = [], [], {}, []
    for entry, (row, inputs, files, generated) in zip(entries, _initial_prepared(tasks, workers), strict=True):
        port, jar = Path(entry["port"]), Path(entry["jar"])
        if row["port"] != str(port) or row["sha256"] != entry["sha256"]:
            raise ValueError("initial batch worker returned a different source")
        if any(inputs.get(path) != raw or path not in inputs
               for path, raw in initial_inputs[port].items()) or any(
               inputs.get(path) != raw or path not in inputs for path, raw in observed[port].items()):
            raise ValueError(f"{port}: initial module inputs changed during admission")
        if jar in digests and digests[jar] != row["sha256"]:
            raise ValueError(f"{jar}: initial module release changed during dependency planning")
        if any(path in pending for path in files):
            raise ValueError("overlapping initial generated outputs")
        # Report exact generated bytes, not just filenames. An existing local
        # CRLF/normalized match remains available to the ordinary single-port
        # mode, but cannot masquerade as byte-identical batch output.
        for relative, digest in generated.items():
            path = port / relative
            raw = files.get(path, inputs.get(path))
            if raw is None or hashlib.sha256(raw).hexdigest() != digest:
                raise ValueError(f"{path}: initial batch requires byte-identical generated output")
        row["generated_sha256"] = generated
        rows.append(row)
        baselines.append((port, inputs))
        pending.update(files)
        sources.append((jar, row["sha256"]))
    # Both serial and parallel modes complete every ordered analysis and
    # recheck every reviewed sibling and local input before the sole writer.
    _verify_initial([*sources, *alternates.items()], baselines, detailed=True)
    if write:
        write_files(pending, missing_only=True)
    return rows

def _prepare_entry(entry, releases, planned_lock, adopt, regenerate, bind_factory, factory_group,
                   extension_rules=None):
    port = Path(entry["port"])
    current = next(releases)
    previous = next(releases) if "against" in entry else None
    if read_lock(port) != planned_lock:
        raise ValueError(f"{port / LOCK} changed during module evidence planning")
    if extension_rules is None:
        inputs, files, lock = prepare(port, current, previous, adopt, regenerate, bind_factory, factory_group,
                                      planned_lock)
    else:
        inputs, files, lock = prepare(port, current, previous, adopt, regenerate, bind_factory, factory_group,
                                      planned_lock, extension_rules=extension_rules)
    row = dict(port=str(port), sha256=current["sha256"], modules=sorted(lock["modules"]),
               changes=[p.relative_to(port).as_posix() for p in files])
    # Do not retain a full class/behavior report while later ports are rendered.
    sources = [(release["jar"], release["sha256"]) for release in (current, previous) if release is not None]
    return row, inputs, files, sources


def _prepare_worker(task):
    entry, planned_lock, regenerate = task[:3]
    extension_rules = task[3] if len(task) == 4 else None
    port = Path(entry["port"])
    scans = [dict(port=str(port), jar=entry[key]) for key in ("jar", "against") if key in entry]
    # Each process owns one current/against pair and the existing bounded
    # release/class reader scope. The worker never publishes port files.
    with reuse_release_metadata(), reuse_class_tables():
        releases = iter(_module_evidence(scans, {port: planned_lock}, ()))
        result = _prepare_entry(entry, releases, planned_lock, (), regenerate, (), (), extension_rules)
        if next(releases, None) is not None:
            raise ValueError("unexpected release during module evidence planning")
        return result


def _prepared_entries(entries, scans, planned_locks, adopt, regenerate, bind_factory, factory_group, workers,
                      extensions=None):
    if workers > 1:
        tasks = [(entry, planned_locks[Path(entry["port"])], tuple(regenerate)) for entry in entries]
        if extensions is not None:
            tasks = [(*task, extensions[Path(task[0]["port"])]) for task in tasks]
        # Spawn avoids inheriting active Java pipes or caller-owned context caches.
        # Ordered map keeps the established report and error order.
        with ProcessPoolExecutor(max_workers=min(workers, len(tasks)), mp_context=get_context("spawn")) as pool:
            yield from pool.map(_prepare_worker, tasks)
        return
    releases = iter(_module_evidence(scans, planned_locks, adopt))
    for entry in entries:
        yield _prepare_entry(entry, releases, planned_locks[Path(entry["port"])],
                             adopt, regenerate, bind_factory, factory_group,
                             None if extensions is None else extensions[Path(entry["port"])])
    if next(releases, None) is not None:
        raise ValueError("unexpected release during module evidence planning")


def refresh(entries, adopt=(), *, regenerate=(), bind_factory=(), factory_group=(), write=False, explicit=False,
            jobs=1, extend_block_defaults=None, extend_constructor_widths=None, extend_inventory_limits=None,
            extend_settings=None, extend_machine_owners=None, extend_block_strengths=None):
    """Check every port before writing; use bounded parallel evidence only for independent ports."""
    with reuse_release_metadata(), reuse_class_tables():
        return _refresh(entries, adopt, regenerate=regenerate, bind_factory=bind_factory,
                        factory_group=factory_group, write=write, explicit=explicit, jobs=jobs,
                        extend_block_defaults=extend_block_defaults, extend_constructor_widths=extend_constructor_widths,
                        extend_inventory_limits=extend_inventory_limits, extend_settings=extend_settings,
                        extend_machine_owners=extend_machine_owners, extend_block_strengths=extend_block_strengths)


def _refresh(entries, adopt=(), *, regenerate=(), bind_factory=(), factory_group=(), write=False, explicit=False,
             jobs=1, extend_block_defaults=None, extend_constructor_widths=None, extend_inventory_limits=None,
             extend_settings=None, extend_machine_owners=None, extend_block_strengths=None):
    scans = []
    ports = set()
    for entry in entries:
        port = Path(entry["port"])
        if write and not explicit and (port.absolute() != ROOT / "mods" / port.name or not port.name):
            raise ValueError("a batch may only write directly under mods/")
        if port.absolute() in ports:
            raise ValueError(f"duplicate destination {port}")
        ports.add(port.absolute())
        scans.extend(dict(port=str(port), jar=entry[key]) for key in ("jar", "against") if key in entry)
    if (set(adopt) | set(regenerate)) - OUTPUTS.keys():
        raise ValueError("choose reviewed families from " + ", ".join(OUTPUTS))
    if regenerate and (adopt or len(scans) != len(entries)):
        raise ValueError("regenerate separately from adoption and release comparisons")
    if factory_group and not bind_factory:
        raise ValueError("choose paths with --bind-factory for the factory group")
    if bind_factory and (not explicit or len(scans) != 1 or adopt or regenerate):
        raise ValueError("bind factories separately on one explicit port and its reviewed release")
    if adopt and (not explicit or len(scans) != 1):
        raise ValueError("adoption needs one explicit port and its reviewed release")
    planned_locks = {Path(entry["port"]): read_lock(Path(entry["port"])) for entry in entries}
    extensions = None
    choices = [(family, revision, key) for family, revision, key in (
        ("block_defaults", extend_block_defaults, None),
        ("block_strengths", extend_block_strengths, None),
        ("layouts", extend_constructor_widths, "constructor_widths"),
        ("layouts", extend_inventory_limits, "inventory_limits"),
        ("machine_owners", extend_machine_owners, None),
        ("settings", extend_settings, None),
    ) if revision is not None]
    if len(choices) > 1:
        raise ValueError("choose one additive extension family")
    extension = choices[0] if choices else None
    required_rules = None
    if extension is not None:
        family, revision, layout_key = extension
        if adopt or regenerate or bind_factory or factory_group or len(scans) != len(entries):
            raise ValueError("extend separately on unchanged primary releases")
        extensions = {}
        for port, lock in planned_locks.items():
            if not lock or family not in lock["modules"]:
                raise ValueError(f"{port}: extension needs an existing {family} receipt")
            prior_rules = prior_extension_rules(port, revision, family)
            rule = port / f"{family}-rules.json"
            reviewed_rules = read_inputs([rule])[rule]
            extension_policies(port, lock, prior_rules, reviewed_rules, family, layout_key)
            extensions[port] = (family, prior_rules, reviewed_rules, layout_key)
        required_rules = {port: (port / f"{family}-rules.json", reviewed)
                          for port, (family, _, reviewed, _) in extensions.items()}
    workers = max(1, int(jobs or 1))
    parallel = None
    if extension is not None and extension[0] in {"block_strengths", "layouts", "machine_owners", "settings"}:
        # These additive extensions pin every observed sibling archive even
        # in the serial write path. Shared archives only affect worker width.
        alternates, observed, digests, isolated = _source_plan(
            entries, planned_locks, required_rules=required_rules)
        if not isolated or explicit or len(entries) < 2:
            workers = 1
    else:
        if workers > 1 and len(entries) > 1 and not (explicit or adopt or bind_factory):
            parallel = (_parallel_sources(entries, planned_locks) if extensions is None
                        else _parallel_sources(entries, planned_locks, required_rules=required_rules))
        if parallel is None:
            workers = 1
            alternates, observed, digests = {}, {}, {}
        else:
            alternates, observed, digests = parallel
    analyzed = []
    changes, writes, baselines = [], {}, {}
    unused = set(regenerate)
    arguments = (entries, scans, planned_locks, adopt, regenerate, bind_factory, factory_group, workers)
    prepared = (_prepared_entries(*arguments) if extensions is None
                else _prepared_entries(*arguments, extensions=extensions))
    for row, inputs, files, sources in prepared:
        port = Path(row["port"])
        if any(path not in inputs or inputs[path] != raw for path, raw in observed.get(port, {}).items()):
            raise ValueError(f"{port}: policies changed during parallel evidence planning")
        if any(Path(path) in digests and digests[Path(path)] != digest for path, digest in sources):
            raise ValueError(f"{port}: release changed during parallel dependency planning")
        unused.difference_update(row["modules"])
        changes.append(row)
        baselines[port] = inputs
        writes.update(files)
        analyzed.extend(sources)
    # All ordered worker results and the complete evidence generator must
    # succeed before the sole parent process may publish any file.
    if unused:
        raise ValueError("no reviewed output for " + ", ".join(sorted(unused)))
    if write and writes:
        # Revalidate any independently pinned sibling archive as well as every
        # current/against input and observed local byte before publication.
        sources = [(Path(path), digest) for path, digest in [*analyzed, *(alternates or {}).items()]]
        for path, digest in dict.fromkeys(sources):
            with open(path, "rb") as jar:
                if hashlib.file_digest(jar, "sha256").hexdigest() != digest:
                    raise ValueError(f"{path} changed during module analysis")
        for port, inputs in baselines.items():
            if read_inputs(inputs) != inputs:
                raise ValueError(f"{port}: inputs changed during module analysis")
        if extensions is not None:
            for port, (family, prior_rules, _, _) in extensions.items():
                if prior_extension_rules(port, extension[1], family) != prior_rules:
                    raise ValueError(f"{port}: previous rules changed before extension publication")
        # A partial update leaves the old receipt intact until its last file is in place.
        write_files(writes)
    return changes
