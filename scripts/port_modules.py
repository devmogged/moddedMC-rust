"""Refresh reviewed Rust modules in existing ports. The generator owns no other files."""

import hashlib
import json
import re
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
from port_factory_receivers import reuse_class_tables
import port_fluids
import port_goal_bindings
import port_goals
import port_hooks
import port_item_maps
import port_item_profiles
import port_layouts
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
            block_defaults=port_blocks.BLOCK_DEFAULTS, trigger=port_triggers.OUTPUT,
            drink_timing=port_item_profiles.DRINK_TIMING_MODULE,
            item_cooldowns=port_item_profiles.ITEM_COOLDOWN_MODULE,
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


def read_lock(port):
    path = safe_path(port / LOCK)
    if not path.exists():
        return None
    old = decode(path.read_bytes(), path)[0]
    if (not isinstance(old, dict) or old.keys() != {"format", "package", "mods", "sha256", "modules"}
            or type(old["format"]) is not int or old["format"] != 1 or not isinstance(old["modules"], dict)
            or not old["modules"] or not old["modules"].keys() <= OUTPUTS.keys()):
        raise ValueError(f"invalid {path}")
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


INDEPENDENT_FAMILIES = {"admission", "block_defaults", "drink_timing", "scalar_components", "entity_traits", "ground", "machine_owners", "parts", "startup_id_lists", "support"}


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


def initial_modules(port, jar, families, *, expected=None, write=False):
    """Create only missing new reviewed outputs; a later --adopt owns the receipt."""
    port, jar = Path(port), Path(jar)
    if (not isinstance(families, (list, tuple, set, frozenset)) or not families
            or not all(isinstance(name, str) and name in RUST for name in families)
            or len(set(families)) != len(families)):
        raise ValueError("choose distinct reviewed initial module families")
    names = set(families)
    if expected is not None and (not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected)):
        raise ValueError("expected an exact initial release SHA-256")
    record = port / LOCK
    if safe_path(port / port_sync.LOCK).exists():
        raise ValueError(f"{port}: refresh generated projects with --projects")
    old = read_lock(port)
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
    # Check the actual reviewed source and all observed input files before
    # publishing any output. The existing receipt is never part of writes;
    # interrupted runs may resume from the already-matching output bytes.
    with open(jar, "rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != digest:
            raise ValueError("initial module release changed during analysis")
    if read_inputs(inputs) != inputs:
        raise ValueError("initial module inputs changed during analysis")
    if write:
        write_files(pending, missing_only=True)
    return dict(port=str(port), sha256=digest, modules=sorted(names),
                changes=[path.relative_to(port).as_posix() for path in sorted(pending)],
                receipt_written=False)


_UNPLANNED_LOCK = object()


def prepare(port, current, previous, adopt, regenerate=(), bind_factory=(), factory_group=(),
            planned_lock=_UNPLANNED_LOCK):
    record = port / LOCK
    if safe_path(port / port_sync.LOCK).exists():
        raise ValueError(f"{port}: refresh generated projects with --projects")
    old = read_lock(port)
    if planned_lock is not _UNPLANNED_LOCK and old != planned_lock:
        raise ValueError(f"{record} changed during module evidence planning")
    if not (old or adopt):
        raise ValueError(f"{port}: first reproduce reviewed files with --adopt")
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
    lock, products = render(current, names)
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


def _parallel_sources(entries, planned_locks):
    """Return pinned archives and observed policies only for isolated port tasks."""
    roots, shared = [], set()
    alternates, observed, digests = {}, {}, {}
    try:
        for entry in entries:
            port = Path(entry["port"])
            root = port.resolve(strict=True)
            if any(root == other or root in other.parents or other in root.parents for other in roots):
                return None
            roots.append(root)
            old = planned_locks[port]
            if old is None:
                return None  # Preserve the ordinary missing-receipt diagnostic.
            jars = [Path(entry[key]) for key in ("jar", "against") if key in entry]
            paths = set(jars)
            rules = sorted({rule for name in old["modules"] for rule in policies(port, name)})
            observed[port] = read_inputs(rules)
            for name in sorted(old["modules"]):
                # Only the main family policy declares typed sibling readers.
                # Other exact local policy/receipt bytes are still observed.
                rule = port / f"{name}-rules.json"
                if (raw := observed[port].get(rule)) is None:
                    continue
                policy, _ = decode(raw, rule)
                for jar in jars:
                    for source, digest in _policy_archives(jar, name, policy, digests):
                        if source in alternates and alternates[source] != digest:
                            return None
                        alternates[source] = digest
                        paths.add(source)
            assets = set()
            for path in paths:
                actual = path.resolve(strict=True)
                if not actual.is_file():
                    return None
                stat = actual.stat()
                assets.add(("path", actual))
                if stat.st_ino:
                    assets.add(("inode", stat.st_dev, stat.st_ino))
            if assets & shared:
                return None  # One physical archive keeps the shared serial reader/cache.
            shared.update(assets)
    except (OSError, ValueError, RuntimeError):
        # The original ordered analysis owns malformed/missing input diagnostics.
        return None
    return alternates, observed, digests


def _prepare_entry(entry, releases, planned_lock, adopt, regenerate, bind_factory, factory_group):
    port = Path(entry["port"])
    current = next(releases)
    previous = next(releases) if "against" in entry else None
    if read_lock(port) != planned_lock:
        raise ValueError(f"{port / LOCK} changed during module evidence planning")
    inputs, files, lock = prepare(port, current, previous, adopt, regenerate, bind_factory, factory_group,
                                  planned_lock)
    row = dict(port=str(port), sha256=current["sha256"], modules=sorted(lock["modules"]),
               changes=[p.relative_to(port).as_posix() for p in files])
    # Do not retain a full class/behavior report while later ports are rendered.
    sources = [(release["jar"], release["sha256"]) for release in (current, previous) if release is not None]
    return row, inputs, files, sources


def _prepare_worker(task):
    entry, planned_lock, regenerate = task
    port = Path(entry["port"])
    scans = [dict(port=str(port), jar=entry[key]) for key in ("jar", "against") if key in entry]
    # Each process owns one current/against pair and the existing bounded
    # release/class reader scope. The worker never publishes port files.
    with reuse_release_metadata(), reuse_class_tables():
        releases = iter(_module_evidence(scans, {port: planned_lock}, ()))
        result = _prepare_entry(entry, releases, planned_lock, (), regenerate, (), ())
        if next(releases, None) is not None:
            raise ValueError("unexpected release during module evidence planning")
        return result


def _prepared_entries(entries, scans, planned_locks, adopt, regenerate, bind_factory, factory_group, workers):
    if workers > 1:
        tasks = [(entry, planned_locks[Path(entry["port"])], tuple(regenerate)) for entry in entries]
        # Spawn avoids inheriting active Java pipes or caller-owned context caches.
        # Ordered map keeps the established report and error order.
        with ProcessPoolExecutor(max_workers=min(workers, len(tasks)), mp_context=get_context("spawn")) as pool:
            yield from pool.map(_prepare_worker, tasks)
        return
    releases = iter(_module_evidence(scans, planned_locks, adopt))
    for entry in entries:
        yield _prepare_entry(entry, releases, planned_locks[Path(entry["port"])],
                             adopt, regenerate, bind_factory, factory_group)
    if next(releases, None) is not None:
        raise ValueError("unexpected release during module evidence planning")


def refresh(entries, adopt=(), *, regenerate=(), bind_factory=(), factory_group=(), write=False, explicit=False, jobs=1):
    """Check every port before writing; use bounded parallel evidence only for independent ports."""
    with reuse_release_metadata(), reuse_class_tables():
        return _refresh(entries, adopt, regenerate=regenerate, bind_factory=bind_factory,
                        factory_group=factory_group, write=write, explicit=explicit, jobs=jobs)


def _refresh(entries, adopt=(), *, regenerate=(), bind_factory=(), factory_group=(), write=False, explicit=False, jobs=1):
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
    workers = max(1, int(jobs or 1))
    parallel = None
    if workers > 1 and len(entries) > 1 and not (explicit or adopt or bind_factory):
        parallel = _parallel_sources(entries, planned_locks)
    if parallel is None:
        workers = 1
        alternates, observed, digests = {}, {}, {}
    else:
        alternates, observed, digests = parallel
    analyzed = []
    changes, writes, baselines = [], {}, {}
    unused = set(regenerate)
    for row, inputs, files, sources in _prepared_entries(
            entries, scans, planned_locks, adopt, regenerate, bind_factory, factory_group, workers):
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
        # A partial update leaves the old receipt intact until its last file is in place.
        write_files(writes)
    return changes
