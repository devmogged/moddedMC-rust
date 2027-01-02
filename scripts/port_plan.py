"""Join static release evidence and reviewed native outputs without building or writing a port."""

from collections import Counter, defaultdict
from fnmatch import fnmatchcase
from pathlib import Path

import port_actions
import port_blocks
import port_books
import port_breeding
import port_classfile
import port_diets
import port_egg_bindings
import port_effects
import port_entity_bindings
import port_entities
import port_factories
import port_factory_block_entities
import port_factory_components
from port_factory_receivers import reuse_class_tables
import port_features
import port_filters
import port_fluids
import port_goal_bindings
import port_goals
import port_hooks
import port_item_maps
import port_item_profiles
import port_native
import port_landings
import port_layouts
import port_menu_slots
import port_mob_sounds
import port_modules
import port_motion
import port_recipes
import port_recipe_shapes
import port_probe
import port_registry
import port_settings
import port_spawns
import port_state_models
import port_tags
import port_trades
import port_triggers
from port_jar import Release, changed_files, decode, reuse_release_metadata, safe_path


def generated(entry, goals, *, products=None, peers=None, settings_plan=None, families=None):
    """Survey all policies, or render exactly the families requested by a module receipt."""
    port = Path(entry["port"])
    colors = port / port_egg_bindings.COLORS
    if (families is None or "colors" in families) and colors.exists():
        row = dict(path=str(colors), family="colors")
        try:
            release = Release(entry["jar"], normalize=False)
            if release.sha256 != entry["sha256"]:
                raise ValueError("release changed during egg analysis")
            expected = port_egg_bindings.colors(release, goals["entities"])
            changes = changed_files({colors: expected}, {}, False)
            row.update(status="differs" if changes else "matches", eggs=len(goals["entities"]["eggs"]),
                       module=port_modules.describe(port, "colors", expected))
            if products is not None:
                products["colors"] = expected
        except (ValueError, OSError) as error:
            row.update(status="review", reason=str(error))
        yield row
    filters = port / port_filters.OUTPUT
    if families is None and filters.exists() and not (port / "release-lock.json").exists():
        row = dict(path=str(filters))
        try:
            release = Release(entry["jar"], normalize=False)
            if release.sha256 != entry["sha256"]:
                raise ValueError("release changed during filter analysis")
            selected, missing = port_filters.staged(release, port, peers=peers)
            changes = changed_files({filters: port_filters.module(selected)}, {}, False)
            row.update(status="differs" if changes else "matches", recipes=len(selected), absent=missing)
        except (ValueError, OSError) as error:
            row.update(status="review", reason=str(error))
        yield row
    for name in port_modules.RUST:
        if families is not None and name not in families:
            continue
        rules = port / f"{name}-rules.json"
        try:
            output = port / port_modules.output_path(port, name)
        except (ValueError, OSError) as error:
            yield dict(rules=str(rules), family=name, status="review", reason=str(error))
            continue
        if not rules.exists():
            if output.exists() and (name != "tool" or families is not None):
                yield dict(path=str(output), status="missing rules", rules=str(rules))
            continue
        row = dict(path=str(output), rules=str(rules), family=name)
        extra = {}
        resources = {}
        scopes = {}
        try:
            safe_path(rules)
            if name == "factory":
                selected, remaining, sources = port_factories.select(entry["jar"], port, digest=entry["sha256"])
                expected = port_factories.module(selected)
                changed = {k: entry["methods"][path] for k, path in sources.items()
                           if entry.get("methods", {}).get(path, {}).get("status") not in (None, "normalized")}
                row.update(bindings=len(selected), unbound=remaining, sources=sources, changed=changed)
            elif name == "machine_owners":
                policy, _ = decode(rules.read_bytes(), rules)
                owners = port_factory_block_entities.machine_owners(entry["jar"], policy, expected=entry["sha256"])
                expected = port_factory_block_entities.machine_module(owners, policy)
                row.update(machine_owners=owners)
                if products is not None:
                    products["machine_owners_source"] = owners
            elif name == "tool":
                policy, _ = decode(rules.read_bytes(), rules)
                if not isinstance(policy, dict) or "native_armor_components" not in policy:
                    if families is None:
                        # Existing unadopted standalone tool rules keep their independent workflow.
                        continue
                    raise ValueError("tool module receipt requires explicit native armor encoding")
                if policy.get("sha256") != entry["sha256"]:
                    raise ValueError("native armor tool module requires the reviewed primary archive")
                expected = port_item_profiles.released_tool_module(entry["jar"], policy)
            elif name == "drink_timing":
                policy, _ = decode(rules.read_bytes(), rules)
                expected = port_item_profiles.released_drink_module(entry["jar"], policy, entry["sha256"])
                row.update(profiles=len(policy["profiles"]))
            elif name == "item_stack_limits":
                policy, _ = decode(rules.read_bytes(), rules)
                expected = port_item_profiles.released_stack_limits_module(entry["jar"], policy, entry["sha256"])
                row.update(stack_profiles=len(policy["profiles"]))
            elif name == "item_cooldowns":
                policy, _ = decode(rules.read_bytes(), rules)
                expected = port_item_profiles.released_cooldown_module(entry["jar"], policy, entry["sha256"])
                row.update(cooldown_profiles=len(policy["profiles"]), wear_profiles=len(policy.get("wear_profiles", {})))
                if products is not None:
                    products["item_cooldowns_source"] = expected
            elif name == "effect_applications":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_effects.released_effect_applications(entry["jar"], policy, expected=entry["sha256"])
                expected = port_effects.effect_applications_module(chosen)
                row.update(effect_applications=chosen)
            elif name == "effect_definitions":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_effects.released_effect_definitions(entry["jar"], policy, expected=entry["sha256"])
                expected = port_effects.effect_definitions_module(chosen)
                row.update(effect_definitions=chosen)
            elif name == "tag_bindings":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_tags.released_tag_bindings(entry["jar"], policy, expected=entry["sha256"])
                expected = port_tags.tag_bindings_module(chosen)
                row.update(tag_bindings=chosen)
            elif name == "damage_keys":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_tags.released_damage_keys(entry["jar"], policy, entry["sha256"])
                expected = port_tags.damage_keys_module(chosen)
                row.update(damage_keys=chosen)
                if products is not None:
                    products["damage_keys_source"] = chosen
            elif name == "world_cues":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_mob_sounds.released_world_cues(entry["jar"], policy, entry["sha256"])
                expected = port_mob_sounds.world_cues_module(chosen)
                row.update(world_cues=chosen)
                if products is not None:
                    products["world_cues_source"] = chosen
            elif name == "world_tick_gates":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_hooks.released_world_tick_gates(entry["jar"], policy, expected=entry["sha256"])
                expected = port_hooks.world_tick_gates_module(chosen)
                row.update(world_tick_gates=chosen)
            elif name == "entity_traits":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_entities.select_traits(entry["jar"], policy, goals["entities"], expected=entry["sha256"])
                expected = port_entities.traits_module(chosen)
                if products is not None:
                    products["entity_trait_memberships"] = chosen
                row.update(entity_traits={
                    key: {"members": [ident for ident, flag in values.items() if flag is True],
                          "unresolved": [ident for ident, flag in values.items() if flag is None]}
                    for key, values in chosen.items()
                })
            elif name == "full_outline_materials":
                policy, _ = decode(rules.read_bytes(), rules)
                expected = port_blocks.full_outline_materials(entry["jar"], policy, entry["sha256"])
                row.update(materials=len(policy["ids"]))
            elif name == "support":
                policy, _ = decode(rules.read_bytes(), rules)
                expected, supports = port_blocks.support_module(entry["jar"], policy, entry["sha256"])
                row.update(block_support=supports)
            elif name == "block_defaults":
                policy, _ = decode(rules.read_bytes(), rules)
                expected, chosen = port_blocks.block_defaults_module(entry["jar"], policy, entry["sha256"])
                row.update(block_defaults=chosen)
                if products is not None:
                    products["block_defaults_source"] = chosen
            elif name == "block_shapes":
                policy, _ = decode(rules.read_bytes(), rules)
                expected, chosen = port_blocks.block_shapes_module(entry["jar"], policy, entry["sha256"])
                row.update(block_shapes=chosen)
                if products is not None:
                    products["block_shapes_source"] = chosen
            elif name == "scalar_components":
                policy, _ = decode(rules.read_bytes(), rules)
                expected, chosen = port_factory_components.released_scalar_components_module(entry["jar"], policy, entry["sha256"])
                row.update(scalar_components=chosen)
                if products is not None:
                    products["scalar_components_source"] = chosen
            elif name == "block_strengths":
                from port_factory_strength import released_strength_module
                policy, _ = decode(rules.read_bytes(), rules)
                expected, chosen = released_strength_module(entry["jar"], policy, entry["sha256"])
                row.update(block_strengths=chosen)
                if products is not None:
                    products["block_strengths_source"] = chosen
            elif name == "material":
                from port_registrate import material_module
                policy, _ = decode(rules.read_bytes(), rules)
                expected = material_module(entry["jar"], policy, entry["sha256"])
                row.update(registrations=len(policy["blocks"]))
            elif name == "stress":
                from port_registrate import stress_module
                policy, _ = decode(rules.read_bytes(), rules)
                expected = stress_module(entry["jar"], policy, entry["sha256"])
                row.update(registrations=len(policy["blocks"]))
            elif name == "persisted":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_blocks.select_saved_fields(entry["jar"], policy, expected=entry["sha256"])
                expected = port_blocks.saved_module(chosen, policy)
                row.update(fields=len(chosen["primary"]) + sum(map(len, chosen["profiles"].values()))
                           if "profiles" in policy else len(chosen), owner=policy["owner"])
                if products is not None:
                    products["persisted_source"] = chosen
            elif name == "comparator":
                policy, _ = decode(rules.read_bytes(), rules)
                expected = port_blocks.comparator_module(entry["jar"], policy, entry["sha256"])
                row.update(block=policy["block"], owner=policy["entity"])
            elif name == "catalog":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_native.reviewed_item_catalog(entry["jar"], policy, expected=entry["sha256"])
                expected = port_native.catalog_module(chosen)
                row.update(registrations=len(chosen))
            elif name == "finish":
                policy, _ = decode(rules.read_bytes(), rules)
                release = Release(entry["jar"], normalize=False)
                if release.sha256 != entry["sha256"]:
                    raise ValueError("release changed during crafting finisher extraction")
                chosen = port_recipe_shapes.finisher_rows(release, policy)
                expected = port_recipe_shapes.finisher_module(chosen)
                row.update(recipes=len(chosen))
            elif name == "machine":
                policy, _ = decode(rules.read_bytes(), rules)
                release = Release(entry["jar"], normalize=False)
                if release.sha256 != entry["sha256"]:
                    raise ValueError("release changed during machine recipe analysis")
                chosen = port_recipes.machine_recipe_policy(release, policy)
                expected = port_recipes.machine_recipe_module(chosen)
                resources = port_recipes.machine_fluid_resources(release, chosen)
                row.update(families=chosen["types"])
                if "profiles" in chosen or "registration" in chosen:
                    row["books"] = [
                        dict(name=key, types=book["types"], loader=book["loader"],
                             source="registered serializer" if "registration" in book else "packaged data",
                             **book.get("evidence", {}))
                        for key, book in [("primary", chosen), *chosen.get("profiles", {}).items()]
                    ]
                if resources:
                    row["fluid_recipes"] = len(resources)
                if codec := chosen.get("codec"):
                    _, _, ingredient, result = port_recipes.selected_machine_codec(chosen)
                    row["profiles"] = dict(codec=codec, ingredient=ingredient, result=result)
                elif profiles := {key: chosen[key] for key in ("ingredient", "result") if key in chosen}:
                    row["profiles"] = profiles
            elif name == "trade":
                policy, _ = decode(rules.read_bytes(), rules)
                report, methods = port_trades.scan(entry["jar"], expected=entry["sha256"])
                chosen = port_trades.select(report, methods, policy)
                expected = port_trades.module(chosen)
                row.update(registrations=len(chosen), handlers=sorted(v["handler"] for v in policy.values()))
            elif name == "trigger":
                files = port_triggers.generate(entry["jar"], port, digest=entry["sha256"], peers=peers)
                expected = files.pop(output)
                resources = {path.relative_to(port).as_posix(): data for path, data in files.items()}
                row.update(advancements=len(resources))
            elif name == "fluids":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_fluids.select(entry["jar"], policy, expected=entry["sha256"])
                expected = port_fluids.module(chosen)
                resources = chosen["resources"]
                row.update(port_fluids.summary(chosen))
                if products is not None:
                    products["fluids_source"] = chosen
            elif name == "models":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_state_models.select(entry["jar"], policy, expected=entry["sha256"])
                expected = port_state_models.module(chosen)
                resources = chosen.get("definitions", {}) | chosen.get("model_fallbacks", {})
                row.update(port_state_models.summary(chosen))
                if products is not None:
                    products["models_source"] = chosen
            elif name == "parts":
                policy, _ = decode(rules.read_bytes(), rules)
                jar, digest = entry["jar"], entry["sha256"]
                if source := policy.get("archive"):
                    jar, digest = port_hooks.reviewed_gameplay_archive(jar, source)
                chosen, resources = port_state_models.partial_products(jar, policy, port, expected=digest)
                expected = port_state_models.partial_models_module(chosen)
                scopes = {path: set(port_state_models.partial_aliases(chosen)) for path in resources}
                row.update(groups=len(chosen), partials=sum(len(binding["parts"]) for binding in chosen.values()))
                if motion := {key: value["motion"] for key, value in chosen.items() if "motion" in value}:
                    row["animated_collars"] = motion
            elif name == "ground":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_hooks.ground_routes(entry["jar"], policy, expected=entry["sha256"])
                expected = port_hooks.ground_module(chosen)
                row.update(groups=chosen, items=sum(map(len, chosen.values())),
                           operation="moddedmc:ground_entities.on_item_tick")
            elif name == "admission":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_hooks.release_admission(entry["jar"], policy, expected=entry["sha256"])
                expected = port_hooks.offer_module(chosen)
                row.update(offers=chosen, operation="OfferAdmission.plan (pure provider quote before settlement)")
            elif name == "layouts":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_layouts.select(entry["jar"], policy, expected=entry["sha256"])
                port_menu_slots.check(port, chosen.get("menus", {}))
                expected = port_layouts.module(chosen)
                row.update(chosen)
                if products is not None:
                    products["layouts_source"] = chosen
            elif name == "startup_id_lists":
                policy, _ = decode(rules.read_bytes(), rules)
                if not isinstance(policy, dict) or policy.keys() != {"archive", "owner", "startup_id_lists"}:
                    raise ValueError("expected a pinned release and reviewed ID list fields")
                source, digest = port_hooks.reviewed_gameplay_archive(entry["jar"], policy["archive"])
                if port_probe.java_ids(source) != port_probe.java_ids(entry["jar"]):
                    raise ValueError("startup ID list archive changed the owning mod")
                evidence = port_settings.scan(source, expected=digest)
                chosen = port_settings.select(evidence, {k: policy[k] for k in ("owner", "startup_id_lists")})
                expected = port_settings.module(chosen)
                row.update(owner=policy["owner"], fields=len(chosen),
                           defaults=sum(len(s["defaults"][0]) for s in chosen.values()))
            elif name == "settings":
                policy, _ = decode(rules.read_bytes(), rules)
                evidence = port_settings.scan(entry["jar"], expected=entry["sha256"])
                proof = port_settings.provider.load(port) if isinstance(policy, dict) and "provider" in policy else None
                chosen = port_settings.select(evidence, policy, proof=proof)
                expected = port_settings.module_for_policy(chosen, policy)
                if "sections" in policy:
                    owners = sorted({section["owner"] for section in policy["sections"]})
                    row.update(owners=owners, source={k: evidence["owners"][k] for k in owners})
                else:
                    source = evidence["owners"][policy["owner"]]
                    if proof:
                        pending = source["review"]
                        names = [k for g in policy["provider"]["groups"].values() for k in g["fields"]]
                        source = dict(source, provider_sha256=proof["sha256"],
                                      provider={k: chosen[k] for k in names},
                                      review={k: v for k, v in pending.items() if k not in chosen})
                    row.update(owner=policy["owner"], source=source)
                row.update(fields=len(chosen), defaults=sum(len(s["defaults"]) for s in chosen.values()))
                if products is not None:
                    products["settings_fields"] = chosen
            elif name == "maps":
                policy, _ = decode(rules.read_bytes(), rules)
                release = Release(entry["jar"])
                if release.sha256 != entry["sha256"]:
                    raise ValueError("release changed during item map analysis")
                maps = port_item_maps.reviewed(release, policy)
                expected = port_item_maps.module(maps, standalone=True, native_item_fuel_defaults=(
                    isinstance(policy, dict) and policy.get("native_item_fuel_defaults") is True))
                row.update(registrations=sum(len(maps[k]) for k in ("compost", "block_fuels", "item_fuels")))
                if products is not None:
                    products["map_keys"] = {(kind, key) for kind, values in maps.items() for key in values}
            elif name == "book":
                policy, _ = decode(rules.read_bytes(), rules)
                book = port_books.select(entry["jar"], policy, expected=entry["sha256"])
                expected = port_books.module(book)
                row.update(port_books.summary(book))
                if products is not None:
                    products["book_gates"] = {key: (page["parent"], page["requires"])
                                              for key, page in book["entries"].items()}
            elif name in {"egg", "entity"}:
                policy, _ = decode(rules.read_bytes(), rules)
                release = Release(entry["jar"], normalize=False)
                if release.sha256 != entry["sha256"]:
                    raise ValueError("release changed during entity analysis")
                if name == "egg":
                    chosen = port_egg_bindings.select(entry["jar"], release, goals["entities"], policy)
                    expected = port_egg_bindings.module(chosen, port)
                else:
                    chosen = port_entity_bindings.select(entry["jar"], release, goals["entities"]["supported"], policy,
                                                         goals["entities"]["eggs"])
                    expected = port_entity_bindings.module(chosen)
                row.update(species=sorted(chosen), registrations=len(chosen), eggs=sum("egg" in v for v in chosen.values()))
            elif name == "goal":
                policy, _ = decode(rules.read_bytes(), rules)
                adapters = port_goal_bindings.adapters(rules, policy)
                chosen = port_goals.select(goals["classes"], policy, goals.get("controllers"), adapters=adapters)
                if adapters:
                    owners = goals.get("entities", {}).get("supported", {})
                    for k in adapters:
                        if k in owners and owners[k]["class"] != policy[k]["class"].replace(".", "/"):
                            raise ValueError(f"{k}: adapter targets a different registered class")
                    row["adapters"] = {k: sorted(v) for k, v in adapters.items()}
                if breeding := goals.get("breeding"):
                    known = {k: v for k, v in policy.items() if k in breeding["species"]}
                    row["births"] = port_breeding.select(breeding, known)
                expected = port_goals.module(chosen, policy)
                row.update(species=sorted(chosen), registrations=sum(map(len, chosen.values())))
            elif name == "motion":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_motion.select(goals["motion"], policy)
                expected = port_motion.module(chosen)
                row.update(species=sorted(chosen), profiles=len(chosen))
            elif name == "diet":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_diets.select(goals["diets"], policy)
                expected = port_diets.module(chosen)
                row.update(species=sorted(chosen), roles={key: sorted(v) for key, v in chosen.items()},
                           predicates=sum(map(len, chosen.values())))
            elif name == "sound":
                policy, _ = decode(rules.read_bytes(), rules)
                chosen = port_mob_sounds.select(goals["sounds"]["classes"], policy)
                expected = port_mob_sounds.module(chosen, policy)
                extra = port_mob_sounds.catalogs(port, chosen)
                row["missing_catalog_entries"] = sorted(map(str, extra))
                if expected is None:
                    if output.exists():
                        raise ValueError(f"{output}: review obsolete Rust module")
                    row.update(path=str(rules), status="differs" if extra else "matches", species=sorted(chosen))
                    yield row
                    continue
                row.update(species=sorted(chosen), registrations=sum(map(len, chosen.values())))
            else:
                policy = port_spawns.resolve(port_spawns.rules(rules), goals["spawns"])
                release = Release(entry["jar"])
                if release.sha256 != entry["sha256"]:
                    raise ValueError("release changed during spawn analysis")
                pools, _ = port_spawns.extract(release, policy, goals["spawns"]["categories"])
                expected = port_spawns.module(pools, policy)
                row.update(species=sorted(policy), registrations=len(pools))
                if products is not None:
                    products["pools"] = set(pools)
            files = {output: expected}
            files.update((port / path, raw) for path, raw in resources.items())
            changes = changed_files(files, {}, False) | extra
            row["status"] = "matches" if not changes else "differs" if output.exists() else "missing"
            if not extra:
                row["module"] = port_modules.describe(port, name, expected, resources, scopes)
                if products is not None:
                    products[name] = expected
                    if resources:
                        products[f"{name}_resources"] = resources
                    if scopes:
                        products[f"{name}_resource_scopes"] = scopes
                if name == "settings" and settings_plan is not None:
                    settings_plan.update(evidence=evidence, policy=policy)
                    if not changes:
                        settings_plan["bindings"] = chosen
        except (ValueError, OSError) as error:
            row.update(status="review", reason=str(error))
        yield row


def body_effect_plan(events):
    """A candidate path and existing hook evidence are independent facts."""
    for site, triage in sorted(events.get("triage", {}).items()):
        if not any(triage.get(key) for key in ("effect_candidates", "effect_helper_review", "listener_effects")):
            continue
        entry = dict(activity=triage["activity"], hook_evidence=triage["evidence"],
                     evidence="candidate_only", sdk=triage.get("effect_candidates", []))
        if paths := triage.get("effect_helper_paths"):
            entry["helper_paths"] = paths
        if review := triage.get("effect_helper_review"):
            entry["helper_review"] = review
        if listeners := triage.get("listener_effects"):
            entry["listener_callbacks"] = listeners
        # These are linked to the hook, never evidence that the candidate effect
        # was observed in the linked scenario.
        if triage["evidence"] != "stale":
            action = events.get("actions", {}).get(site, {})
            if mechanic := action.get("mechanic"):
                entry["hook_mechanic"] = mechanic
            if scenarios := action.get("scenarios"):
                entry["hook_scenarios"] = scenarios
        yield site, entry


def item_ray_plan(events):
    """A review queue, not a list of verified vanilla behaviour."""
    for site, entry in events.get("triage", {}).items():
        if "item_ray" not in entry:
            continue
        action = events.get("actions", {}).get(site, {})
        if entry["evidence"] == "stale":
            action = {}
        owner = site.partition(".")[0]
        yield site, dict(**entry, settings=sorted(events["config"].get(owner, {})),
                         gap=action.get("mechanic"), checks=action.get("scenarios", []))


def setting_read_plan(events, chosen):
    """Relate inspected field reads to generated values. Never credit a sibling hook."""
    selected = {f"{row['declaring']}.{row['keys'][0]}:{row['descriptor'].partition(':')[2]}": name
                for name, row in chosen.items() if "declaring" in row and "descriptor" in row}
    for site, entry in events.get("triage", {}).items():
        if "settings_reads" not in entry and "settings_review" not in entry:
            continue
        action = events.get("actions", {}).get(site, {}) if entry["evidence"] != "stale" else {}
        reads = {field: dict(data, generated=field in selected)
                 for field, data in entry.get("settings_reads", {}).items()}
        native = {field: selected[field] for field in reads if field in selected}
        paths = {field: chosen[name]["config_path"] for field, name in native.items() if "config_path" in chosen[name]}
        checks = action.get("scenarios", []) if "settings_review" not in entry else []
        yield site, dict(entry, settings_reads=reads, native_fields=native, gap=action.get("mechanic"),
                         config_paths=paths, checks=checks, review=action.get("review"))


def merchant_trade_plan(events, report, setting_reads, settings):
    """Tie proven guards and fixed sales to exact subscribers, not runtime coverage."""
    surveyed = {row["handler"]: row for row in report["offers"]}
    subscribers = Counter(port_actions.key(hook) for hook in events["hooks"] if hook["kind"] == "subscriber")
    for site, hook in events.get("triage", {}).items():
        targets = port_trades.GUARDED_EVENTS.keys() & set(hook["targets"])
        if not targets:
            continue
        plan = {key: hook[key] for key in ("activity", "evidence", "operations")}
        if hook["activity"] in ("client_only", "disabled", "ambiguous"):
            yield site, dict(plan, status="not_selected")
            continue
        if (len(targets) != 1 or subscribers[site] != 1 or hook["kinds"] != ["subscriber"]
                or hook.get("sdk_review") or hook["operations"] != [port_trades.GUARDED_EVENTS[next(iter(targets))]]):
            yield site, dict(plan, status="review", reason="expected one exact merchant subscriber")
            continue
        body = surveyed.get(site, {})
        gate = body.get("config_guard")
        if gate is None:
            yield site, dict(plan, status="review", reason=body.get("guard_review", "no proven trade guard"))
            continue
        field = gate["field"]
        linked = setting_reads.get(site, {})
        path = linked.get("config_paths", {}).get(field)
        setting = settings.get(linked.get("native_fields", {}).get(field), {})
        value = setting.get("defaults", [])
        config = dict(gate)
        if path and len(value) == 1 and type(value[0]) is bool:
            config.update(path=path, default=value[0])
        action = events.get("actions", {}).get(site, {}) if hook["evidence"] != "stale" else {}
        candidate = dict(plan, status="static_only", config=config, method_sha256=body["method_sha256"],
                         gap=action.get("mechanic"), checks=action.get("scenarios", []))
        if sales := body.get("fixed_sales"):
            candidate.update(pool=sales["pool"], offers=sales["offers"], offer_status="fixed_sales")
        else:
            candidate.update(offer_status="review", offer_review=body.get("sales_review", "guard only"))
        yield site, candidate


def goal_report(row, port, gaps, outputs):
    supported = 0
    review = {}
    bound = {kind: names for output in outputs if output.get("status") == "matches"
             for kind, names in output.get("adapters", {}).items()}
    owners = defaultdict(set)
    for kind, entry in row.get("entities", {}).get("supported", {}).items():
        owners[entry["class"]].add(kind)
    adapted = 0
    for owner, declarations in row["classes"].items():
        for goal in declarations:
            if "sdk" in goal:
                supported += 1
                continue
            if owners[owner] and all(goal.get("constructor") in bound.get(k, ()) for k in owners[owner]):
                adapted += 1
                continue
            review.setdefault(owner, []).append(goal)
            if name := goal.get("constructor"):
                gaps[name][port].add(owner)
    selected = {kind for output in outputs if output["path"].endswith("release_goals.rs")
                for kind in output.get("species", [])}
    draft = {kind: rule for kind, rule in row["suggestions"].items() if kind not in selected}
    controllers = row.get("controllers", {})
    adapters = port_goal_bindings.drafts(review, owners)
    navigators = defaultdict(list)
    for owner, control in sorted(controllers.items()):
        if (binding := control.get("navigation_binding")) and len(owners[owner]) == 1:
            kind, = owners[owner]
            if binding["bind"] not in bound.get(kind, ()):
                navigators[binding["bind"], binding["sha256"]].append(dict(owner=owner, species=kind))
    for (name, digest), calls in navigators.items():
        if len(calls) >= 2:
            adapters.append(dict(selector="navigator", calls=calls,
                                 draft=dict(bind=name, sha256=digest, species=sorted(c["species"] for c in calls))))
    result = dict(methods=len(row["classes"]), supported=supported, adapted=adapted, suggestions=draft, review=review,
                  families=port_goal_bindings.families(review), adapters=adapters, controllers=controllers)
    result["targets"] = port_goals.target_plans(row)
    if "changes" in row:
        result["changes"] = row["changes"]
    return result


def factory_checks(outputs, events):
    """Use shared triage for each exact factory override. Links are not test runs."""
    by_owner = defaultdict(list)
    for hook in events["hooks"]:
        if hook["kind"] == "override":
            by_owner[hook["owner"] + ".class"].append(hook)
    for output in outputs:
        if output.get("family") != "factory" or "sources" not in output:
            continue
        checks = {}
        for key, path in output["sources"].items():
            sites = by_owner[path]
            if len(sites) != 1:
                checks[key] = dict(status="ambiguous" if sites else "unobserved",
                                   handlers=sorted(port_actions.key(h) for h in sites))
                continue
            hook, = sites
            handler = port_actions.key(hook)
            triage = events.get("triage", {}).get(handler)
            if not triage:
                checks[key] = dict(status="unobserved", handler=handler, sdk=[])
                continue
            activity = "client_only" if hook["client_only"] else triage["activity"]
            evidence = triage["evidence"]
            sdk = triage["operations"]
            sdk_review = triage.get("sdk_review")
            if triage["kinds"] != ["override"] or len(sdk) > 1:
                sdk_review = "ambiguous"
            elif not sdk:
                sdk_review = sdk_review or "unmapped"
            if activity in {"client_only", "disabled", "ambiguous", "load"}:
                status = activity
            elif sdk_review == "ambiguous":
                status = "ambiguous"
            elif evidence == "stale":
                status = "stale"
            elif sdk_review:
                status = "unmapped"
            else:
                # --link-check expects an exact candidate without a current scenario
                # to be unlinked. Its independent evidence may still be unobserved.
                status = "linked" if evidence == "linked" else "unlinked"
            action = (events.get("actions", {}).get(handler, {})
                      if evidence != "stale" and status != "ambiguous" and not sdk_review else {})
            module = events.get("modules", {}).get(hook["owner"])
            default = port_hooks.module_default(module)
            native = triage.get("native_operation")
            if native or "native_operation" in action:
                # A named source assertion may refine a positive exact link,
                # but must not bypass the shared activity/evidence/SDK gates.
                if (status == "linked" and evidence == "linked"
                        and activity in {"default_on", "unknown"}
                        and default in {"default_on", "unknown"}
                        and triage["kinds"] == ["override"] and not sdk_review
                        and native and native == action.get("native_operation")
                        and action.get("scenarios")):
                    sdk = [native]
                else:
                    # Do not attach checks for an unproven named operation to a generic alias.
                    action = {}
                    if status == "linked":
                        status = "unlinked"
            checks[key] = dict(status=status, handler=handler, sdk=[] if sdk_review else sdk,
                               activity=activity, evidence=evidence, module_default=default, **action)
            if sdk_review:
                checks[key]["sdk_review"] = sdk_review
        output["checks"] = checks


def prescan(entries, comparisons):
    """Visit each release archive once across native, behavior, hooks and settings visitors."""
    import os
    trace = {i for i, entry in enumerate(comparisons or [])
             if any(diff["status"] != "normalized" for diff in entry.get("methods", {}).values())}
    contracts = sorted(target for target, group in port_hooks.aliases().items() if group.get("kind") == "override")
    jobs = []
    for index, entry in enumerate(entries):
        is_traced = index in trace
        port = os.path.normpath(entry["port"].replace("\\", "/")).replace("\\", "/")
        need_settings = not (Path(port) / "settings-rules.json").exists()
        jobs.append((index, False, entry, entry["jar"], is_traced, need_settings))
        if "against" in entry:
            prev_entry = dict(port=port, jar=entry["against"])
            jobs.append((index, True, prev_entry, entry["against"], is_traced, False))

    def scan_one(job):
        index, is_against, entry, path, is_traced, need_settings = job
        block_reg = port_blocks.BlockRegistrations()
        voice_reg = port_mob_sounds.VoiceMethods(goals=True)
        local_batch = port_hooks.Batch(is_traced, contracts)
        row = port_hooks._init_row(entry)
        row_visitor = port_hooks._RowVisitor(local_batch, row)
        visitors = [block_reg, voice_reg, row_visitor]
        guarded = port_settings._SurveyVisitor(None, port_settings.SettingsSources()) if need_settings else None
        if guarded is not None:
            visitors.append(guarded)
        release = Release.visit_many(path, visitors, normalize=True)
        port_hooks._populate_row_metadata(row, release)
        return (index, is_against, path, is_traced, release, block_reg, voice_reg, local_batch, row, guarded)

    scanned = [scan_one(job) for job in jobs]

    native_preloaded = []
    goals_preloaded = []
    current_rows = []
    previous_rows = []
    before = []
    settings_pending = []
    current_batches = (port_hooks.Batch(False, contracts), port_hooks.Batch(True, contracts))
    previous_batches = (port_hooks.Batch(False, contracts), port_hooks.Batch(True, contracts))
    seen_current = set()
    seen_previous = set()
    for index, is_against, path, is_traced, release, block_reg, voice_reg, local_batch, row, sources in scanned:
        native_preloaded.append((release, block_reg))
        goals_preloaded.append((release, voice_reg))
        key = (row["port"], release.sha256)
        if not is_against:
            if key in seen_current:
                raise ValueError(f"duplicate release for {entries[index]['port']}")
            seen_current.add(key)
            current_rows.append(row)
            current_batches[is_traced].merge(local_batch)
            if sources is not None:
                settings_pending.append((row, release, sources, path))
        else:
            if key in seen_previous:
                raise ValueError(f"duplicate release for {row['port']}")
            seen_previous.add(key)
            before.append(index)
            previous_rows.append(row)
            previous_batches[is_traced].merge(local_batch)

    return dict(
        native=native_preloaded,
        goals=goals_preloaded,
        current_rows=current_rows,
        previous_rows=previous_rows,
        before=before,
        current_batches=current_batches,
        previous_batches=previous_batches,
        settings_pending=settings_pending,
    )


def finish_hook_batches(prescanned):
    with port_classfile.reuse_registration_process():
        for batch in prescanned["current_batches"]:
            batch.finish()
        for batch in prescanned["previous_batches"]:
            batch.finish()


def build(data, native, entries, *, prescanned=None, hooks_future=None):
    with reuse_release_metadata(), reuse_class_tables():
        return _build(data, native, entries, prescanned=prescanned, hooks_future=hooks_future)


def _build(data, native, entries, *, prescanned=None, hooks_future=None):
    registries, hashes = port_registry.registries()
    goals = port_goals.batch(entries, with_sounds=True,
                             preloaded=prescanned["goals"] if prescanned is not None else None)
    if prescanned is not None:
        for row, release, sources, path in prescanned["settings_pending"]:
            row["settings"] = port_settings.survey_from(release, sources.sources, sources.refusal)
        if hooks_future is not None:
            hooks_future.result()
        else:
            finish_hook_batches(prescanned)
        hooks = port_hooks.report(
            entries,
            comparisons=data["releases"],
            draft_settings=True,
            preloaded=(prescanned["current_rows"], prescanned["previous_rows"], prescanned["before"]),
        )
    else:
        hooks = port_hooks.report(entries, comparisons=data["releases"], draft_settings=True)
    gaps = defaultdict(lambda: defaultdict(set))
    releases, drift = [], []
    peers = port_features.peers(data["releases"])
    for entry, declarations, ai, events in zip(data["releases"], native["releases"], goals["releases"],
                                                hooks["releases"], strict=True):
        for result in (declarations, ai, events):
            previous = result.get("against_sha256", result.get("changes", {}).get("previous_sha256"))
            if result["sha256"] != entry["sha256"] or previous != entry["previous_sha256"]:
                raise ValueError(f"{entry['port']}: release changed between scans")
        port = events["port"]
        inspected = {}
        with reuse_release_metadata(), reuse_class_tables():
            outputs = list(generated(entry, ai, peers=peers, settings_plan=inspected))
        drafts = (port_settings.drafts(inspected["evidence"], inspected["policy"])
                  if inspected else events.get("settings", {}))
        settings = inspected.get("bindings", {})
        factory_checks(outputs, events)
        if check := entry.get("patch_check"):
            outputs.append(check)
        if audit := port_modules.audit(entry, outputs):
            outputs.append(audit)
        drift.extend(dict(row, port=port) for row in outputs if row["status"] != "matches")
        event_counts = Counter(hook["kind"] for hook in events["hooks"])
        event_counts.update(hook["phase"] for hook in events["hooks"] if "phase" in hook)
        event_counts["triage"] = port_hooks.triage_counts(events)
        event_counts["sites"] = events["triage"]
        event_counts["modules"] = len(events["modules"])
        event_counts["config"] = sum(map(len, events["config"].values()))
        if "actions" in events:
            event_counts["actions"] = events["actions"]
        for reason in events.get("stale", []):
            problem = dict(path=str(Path(port) / "hook-checks.json"), status="review", reason=reason)
            drift.append(dict(problem, port=port))
            outputs.append(problem)
        event_counts["client_only"] = sum(hook["client_only"] for hook in events["hooks"])
        if body_effects := dict(body_effect_plan(events)):
            event_counts["body_effects"] = body_effects
        if rays := dict(item_ray_plan(events)):
            event_counts["item_rays"] = rays
        bindings = dict(setting_read_plan(events, settings))
        if bindings:
            event_counts["setting_reads"] = bindings
        if any(port_trades.GUARDED_EVENTS.keys() & set(hook["targets"]) for hook in events["triage"].values()):
            survey, _ = port_trades.scan(entry["jar"], expected=entry["sha256"])
            event_counts["merchant_trades"] = dict(merchant_trade_plan(events, survey, bindings, settings))
        if any(port_landings.TARGETS.intersection(hook["targets"]) for hook in events["triage"].values()):
            landings = port_landings.scan(entry["jar"], expected=entry["sha256"])
            event_counts["block_landings"] = dict(port_landings.plan(events, landings))
        event_counts["unresolved"] = sum(not hook["targets"] and not hook["client_only"] for hook in events["hooks"])
        if "changes" in events:
            event_counts["changes"] = events["changes"]
        selected = {kind for output in outputs if output["path"].endswith("release_sounds.rs")
                    for kind in output.get("species", [])}
        sounds = ai["sounds"]
        sounds["suggestions"] = {key: value for key, value in sounds["suggestions"].items() if key not in selected}
        spawns = ai["spawns"]
        installed = {kind for output in outputs if output["path"].endswith("release_spawns.rs")
                     for kind in output.get("species", [])}
        spawns["suggestions"] = {key: value for key, value in spawns["suggestions"].items() if key not in installed}
        diets = ai["diets"]
        for output in outputs:
            if output.get("family") == "diet":
                for kind, selected_roles in output.get("roles", {}).items():
                    rule = diets["suggestions"][kind]
                    rule["use"] = [role for role in rule["use"] if role not in selected_roles]
                    if not rule["use"]:
                        del diets["suggestions"][kind]
        motion = ai["motion"]
        for output in outputs:
            if output.get("family") == "motion":
                for kind in output.get("species", []):
                    motion["candidates"].pop(kind, None)
        references = port_registry.inspect(Path(port), registries) if registries else None
        releases.append(dict(entry, port=port, sounds=sounds, spawns=spawns, diets=diets, motion=motion,
                             registry_references=references,
                             breeding=ai["breeding"],
                             existing=(Path(entry["port"]) / "Cargo.toml").is_file(),
                             items=declarations["items"], blocks=declarations["blocks"], crops=declarations["crops"],
                             generated=outputs, settings=drafts,
                             goals=goal_report(ai, port, gaps, outputs), entities=ai["entities"], hooks=event_counts,
                             nested=events["nested"], warnings=events["review"]))
    # Count each affected class only once per port, even with several target selectors.
    constructors = [dict(constructor=name, classes=sum(map(len, ports.values())),
                         ports={port: sorted(owners) for port, owners in sorted(ports.items())})
                    for name, ports in gaps.items()]
    constructors.sort(key=lambda row: (-len(row["ports"]), -row["classes"], row["constructor"]))
    return dict(releases=releases, drift=drift, data=data["families"], registrations=native["gaps"],
                goal_constructors=constructors, registry_sha256=hashes,
                hooks={key: hooks[key] for key in ("totals", "candidates", "unmapped", "load_targets")})


def shared_goals(report, patterns):
    """Keep the input identity and outstanding drift with the selected helper drafts."""
    rows, matched = [], set()
    for release in report["releases"]:
        for entry in release["goals"]["adapters"]:
            draft = entry["draft"]
            names = [draft["bind"], *draft["species"]]
            hits = {pattern for pattern in patterns if any(fnmatchcase(name, pattern) for name in names)}
            if patterns and not hits:
                continue
            matched.update(hits)
            rows.append(dict(entry, port=release["port"], sha256=release["sha256"]))
    if missing := set(patterns) - matched:
        raise ValueError(f"no shared goal matched {min(missing)!r}")
    return dict(drift=report["drift"], adapters=sorted(rows, key=lambda item: -len(item["calls"])))


def shared_goal_summary(report, limit):
    print("Shared goal candidates for review. Use --json for species, arguments and source hashes.")
    for row in report["adapters"][:limit]:
        draft = row["draft"]
        print(f"{len(row['calls']):4}  {row['port']}  {draft['bind']} {draft.get('descriptor', 'navigator')}")
        for slot in draft.get("dispatch", ()):
            key = slot["call"]
            direct = sum("value" in call["dispatch"][key] for call in row["calls"])
            print(f"      {key.rsplit('.', 1)[-1]}  {direct} literal, {len(row['calls']) - direct} for review")
    if report["drift"]:
        print(f"{len(report['drift'])} existing outputs need review. Run the full --plan for details.")


def summary(report, limit):
    print("Read-only release plan. Counts are candidates, not verified gameplay.")
    if not report["registry_sha256"]:
        print("Skipped native ID checks. Engine registry assets are unavailable.")
    print("Items Blocks Crops Mobs Eggs Goals Data+ Review  Release")
    outputs = []
    for row in report["releases"]:
        data = Counter(candidate["status"] for candidate in row["candidates"])
        ready = data["add"] + data["update"]
        source = Path(row["jar"]).name
        port = row["port"] if row["existing"] else row["port"] + " (new)"
        print(f"{len(row['items']['supported']):5} {len(row['blocks']['supported']):6} {len(row['crops']['supported']):5} "
              f"{len(row['entities']['supported']):4} {len(row['entities']['eggs']):4} {row['goals']['supported']:5} "
              f"{ready:5} {data.total()-ready:6}  {source} -> {port}")
        tasks = [(site, task) for site, task in row["hooks"].get("sites", {}).items()
                 if (task.get("mechanic") and not task["mechanic"]["checked"]) or task.get("name_only_scenarios")]
        if tasks:
            print(f"    {len(tasks)} handler review leads (not test results).")
            for site, task in tasks[:limit]:
                print(f"      {site} [{task['activity']}/{task['evidence']}]")
                if gap := task.get("mechanic"):
                    print(f"        MECHANICS.md:{gap['line']} {gap['heading']} / {gap['label']}")
                if native := task.get("native_operation"):
                    print("        Reviewed SDK operation: " + native)
                elif task["operations"]:
                    print("        SDK candidates: " + ", ".join(task["operations"]))
                if task.get("scenarios"):
                    print("        Linked scenarios: " + ", ".join(task["scenarios"]))
                if task.get("name_only_scenarios"):
                    print("        Name matches only: " + ", ".join(task["name_only_scenarios"]))
        refs = row["registry_references"]
        if refs and refs["missing"]:
            print(f"    {len(refs['missing'])} native references need review against the engine registries.")
            for ref in refs["missing"][:limit]:
                print(f"      {ref['path']}:{ref['line']}  {ref['method']}  {ref['id']} absent from {ref['registry']}")
        ores = [g for g in row.get("ores", []) if "review" in g or set(g["status"].values()) != {"match"}]
        if ores:
            print(f"    {len(ores)} ore additions to check with port_ores.py.")
            for graph in ores[:limit]:
                print(f"      {graph['root']}  {graph.get('review') or ', '.join(graph['blocks'])}")
        checked = {entry["id"] for entry in (row.get("patch_check") or {}).get("features", [])}
        patches = [entry for entry in row.get("patches", []) if entry["id"] not in checked]
        if patches:
            print(f"    {len(patches)} unselected patches to review with port_patches.py.")
            for patch in patches[:limit]:
                print(f"      {patch['id']}  {patch.get('review') or ', '.join(patch['states'])}")
        if structures := row.get("structures"):
            print(f"    {len(structures['sets'])} structure sets, {structures['templates']} NBT templates. "
                  "Follow dependencies with port_structures.py.")
            for generator, paths in list(structures["generators"].items())[:limit]:
                print(f"      {generator}  {len(paths)} definitions")
        if draft := row["goals"]["suggestions"]:
            print(f"    {len(draft)} unselected species to review with --goals. Examples: {', '.join(list(draft)[:3])}")
        if (settings := row.get("settings")) and (settings["fields"] or settings["review"]):
            print(f"    {settings['fields']} unselected scalar settings in {len(settings['suggestions'])} drafts. "
                  f"Review notes for {len(settings['review'])} owners. See port_settings.py --draft.")
        if sounds := row["sounds"]["suggestions"]:
            print(f"    {len(sounds)} species to review with --mob-sounds. Examples: {', '.join(list(sounds)[:3])}")
        if spawns := row["spawns"]["suggestions"]:
            print(f"    {len(spawns)} species to review with --spawns. Examples: {', '.join(list(spawns)[:3])}")
        if diets := row["diets"]["suggestions"]:
            print(f"    {len(diets)} species to review with --diets. Examples: {', '.join(list(diets)[:3])}")
        if swimmers := row["motion"]["candidates"]:
            print(f"    {len(swimmers)} swimming profiles to review with --motion. Examples: {', '.join(list(swimmers)[:3])}")
        if affected := row["diets"].get("changed"):
            print(f"    {len(affected)} changed diet records. See --json for tag and method evidence.")
        if affected := row["breeding"].get("changed"):
            print(f"    {len(affected)} changed breeding records. Check births with --verify-actions and --breeding.")
        if "methods" in row:
            changed = sum(method["status"] != "normalized" for method in row["methods"].values())
            print(f"    {changed} changed or unverified classes. See --json for method changes.")
            impact = row["hooks"]["changes"]["impact"]
            affected = impact["handlers"]
            print(f"    {len(affected)} possibly affected handlers, "
                  f"{sum(h['client_only'] for h in affected)} marked client. Check external and indirect calls.")
            if impact["warnings"] or impact["nested"]:
                print("    Incomplete hook evidence. Review warnings and nested archives in --json.")
            if skipped := impact.get("skipped_checks"):
                print(f"    {len(skipped)} stale or retired check bindings omitted. See --json for handlers.")
            for kind in ("scenarios", "client"):
                if impact[kind]:
                    print(f"    Suggested {kind}: {', '.join(impact[kind])}")
        outputs.extend(row["generated"])
    print("Data+ and Review count data files only. More detail, skipped declarations and draft goals in --json.")
    for row in outputs:
        count = f" ({row['registrations']} registrations)" if "registrations" in row else ""
        if "defaults" in row:
            count = f" ({row['defaults']} settings defaults)"
        print(f"{row['path']}  {row['status']}{count} {row.get('reason', '')}".rstrip())
    for field, title, metric, label in [
        ("goal_constructors", "Goal constructors needing review", "classes", "constructor"),
        ("registrations", "Registration gaps", "total", "reason"),
        ("candidates", "Possible SDK hooks", "methods", "candidate"),
        ("unmapped", "Unmapped Java hooks", "methods", "target"),
    ]:
        rows = report[field] if field in report else report["hooks"][field]
        if rows:
            print(f"{title} (ports / {metric})")
            for group in rows[:limit]:
                name = group[label].removeprefix(port_goals.AI)
                prefix = group["kind"] + " / " if field == "registrations" else ""
                print(f"  {len(group['ports']):4} {group[metric]:5}  {prefix}{name}")
    hooks = report["hooks"]["totals"]
    print(f"Hooks excluded from ranking: {hooks['client_only']} client, {hooks['unresolved']} unresolved. "
          f"Inspect {hooks['nested']} nested archives and {hooks['review']} warnings.")
    print("Check carrier behavior and handwritten code, then run the applicable trial or installed pack probes.")
