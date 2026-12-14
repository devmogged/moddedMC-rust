use std::sync::OnceLock;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    block_output::ArchiveEdit,
    entities::{self, EntitiesExtension},
    inventory_menu::{
        self, Access, Action, ActionSlots, Actions, Change, Control, Managed, ManagedChange,
        ManagedSlots, MenuKind, Target, Validity,
    },
    saved_data::{self, Key},
};
use serde::{Deserialize, Serialize};

static MENUS: OnceLock<Actions> = OnceLock::new();
static KIND: OnceLock<MenuKind> = OnceLock::new();
static RECORD: OnceLock<Key> = OnceLock::new();
static OVERFLOW: OnceLock<Key> = OnceLock::new();
static MANAGED: OnceLock<Managed> = OnceLock::new();
static MANAGED_KIND: OnceLock<MenuKind> = OnceLock::new();
static PREIMAGE_KEYS: OnceLock<[Key; 2]> = OnceLock::new();
static WIDE_KEY: OnceLock<Key> = OnceLock::new();
static WORK_KEY: OnceLock<Key> = OnceLock::new();

#[derive(Serialize)]
struct Stack {
    id: &'static str,
    count: i32,
}

#[derive(Deserialize)]
struct SavedStack {
    id: String,
    count: i32,
}

fn open_followup(menus: Actions, kind: MenuKind, action: Action<'_>) {
    let access = [Access {
        take: false,
        insert: false,
    }; 9];
    menus
        .menus()
        .open(&action.player, kind, 5, "Next page", &access, || {
            let mut slots = vec![None; 9];
            slots[0] = Some(
                fastnbt::to_bytes(&Stack {
                    id: "minecraft:arrow",
                    count: 1,
                })
                .ok()?,
            );
            Some(slots)
        });
}

fn clicked(action: Action<'_>) {
    let (Some(&menus), Some(&kind)) = (MENUS.get(), KIND.get()) else {
        return;
    };
    if action.inventory != 2 {
        return;
    }
    match action.tag {
        0 => {
            restore(menus, kind, &action.player);
        }
        1 => open_followup(menus, kind, action),
        _ => {}
    }
}

fn restore(menus: Actions, kind: MenuKind, player: &moddedmc_api::Player<'_>) -> bool {
    menus.menus().restore_matching(
        player,
        kind,
        2,
        &[Target {
            menu_slot: 0,
            player_slot: 39,
        }],
    )
}

fn changed(mut change: Change<'_>) {
    if (6..=7).contains(&change.inventory) {
        check_preimage(change);
        return;
    }
    if change.inventory == 1 {
        moddedmc_api::info("abi_inventory_menu rejected");
        return;
    }
    let (Some(&items), Some(&overflow_key)) = (RECORD.get(), OVERFLOW.get()) else {
        return;
    };
    if change.inventory == 4 {
        let save = saved_data::require().expect("saved data required in start");
        let items_empty = save
            .read(&change.world, items)
            .is_some_and(|data| data.is_empty());
        let helmet_saved = save
            .read(&change.world, overflow_key)
            .and_then(|data| fastnbt::from_bytes::<SavedStack>(&data).ok())
            .is_some_and(|stack| stack.id == "minecraft:iron_helmet" && stack.count == 1);
        if items_empty && helmet_saved {
            moddedmc_api::info("abi_inventory_menu saved slots and overflow survived restart");
        }
        return;
    }
    let overflow = change.overflow().len();
    let (key, record) = if change.inventory == 2 {
        (overflow_key, change.overflow().next().unwrap_or_default())
    } else {
        (items, change.slots().next().flatten().unwrap_or_default())
    };
    if change.commit(key, record) {
        moddedmc_api::info(&format!("abi_inventory_menu committed overflow={overflow}"));
    }
}

fn initial_preimage() -> Vec<u8> {
    use fastnbt::Value;
    let custom = Value::Compound(std::collections::HashMap::from([(
        "w7_marker".to_owned(),
        Value::String("exact".to_owned()),
    )]));
    let components = Value::Compound(std::collections::HashMap::from([(
        "minecraft:custom_data".to_owned(),
        custom,
    )]));
    fastnbt::to_bytes(&Value::Compound(std::collections::HashMap::from([
        (
            "id".to_owned(),
            Value::String("minecraft:diamond".to_owned()),
        ),
        ("count".to_owned(), Value::Int(7)),
        ("components".to_owned(), components),
    ])))
    .expect("fixture stack")
}

fn preimage_key(inventory: u64) -> Option<Key> {
    PREIMAGE_KEYS
        .get()?
        .get(inventory.checked_sub(6)? as usize)
        .copied()
}

fn preimage_record(world: &moddedmc_api::content::World<'_>, inventory: u64) -> Option<Vec<u8>> {
    let key = preimage_key(inventory)?;
    Some(
        saved_data::require()
            .ok()?
            .read(world, key)
            .unwrap_or_else(initial_preimage),
    )
}

// An untouched default bundle must not prevent an unrelated diamond withdrawal.
fn empty_bundle() -> Vec<u8> {
    fastnbt::to_bytes(&Stack {
        id: "minecraft:bundle",
        count: 1,
    })
    .expect("fixture bundle")
}

fn untouched_tail(before: &[Option<&[u8]>], after: &[Option<&[u8]>], bundle: bool) -> bool {
    if before.len() != 9
        || after.len() != 9
        || before[1..8].iter().any(Option::is_some)
        || after[1..8].iter().any(Option::is_some)
    {
        return false;
    }
    let decode = |bytes: &[u8]| fastnbt::from_bytes::<fastnbt::Value>(bytes).ok();
    if !bundle {
        return before[8].is_none() && after[8].is_none();
    }
    before[8]
        .and_then(|bytes| fastnbt::from_bytes::<SavedStack>(bytes).ok())
        .is_some_and(|stack| stack.id == "minecraft:bundle" && stack.count == 1)
        && before[8].and_then(decode) == after[8].and_then(decode)
}

fn check_preimage(mut change: Change<'_>) {
    let Some(before) = change.before_slots().map(|slots| slots.collect::<Vec<_>>()) else {
        moddedmc_api::info("abi_preimage unavailable");
        return;
    };
    let Some(record) = preimage_record(&change.world, change.inventory) else {
        return;
    };
    let expected = fastnbt::from_bytes::<fastnbt::Value>(&record).ok();
    let actual = before
        .first()
        .copied()
        .flatten()
        .and_then(|bytes| fastnbt::from_bytes::<fastnbt::Value>(bytes).ok());
    let after: Vec<_> = change.slots().collect();
    if !untouched_tail(&before, &after, change.inventory == 7)
        || actual != expected
        || expected.is_none()
    {
        moddedmc_api::info("abi_preimage mismatch");
        return;
    }
    let count = before[0]
        .and_then(|bytes| fastnbt::from_bytes::<SavedStack>(bytes).ok())
        .map_or(0, |stack| stack.count);
    let after_count = after[0]
        .and_then(|bytes| fastnbt::from_bytes::<SavedStack>(bytes).ok())
        .map_or(0, |stack| stack.count);
    let Some(key) = preimage_key(change.inventory) else {
        return;
    };
    let replacement = after[0].unwrap_or_default();
    let committed = if change.inventory == 7 {
        let save = saved_data::require().expect("saved data required in start");
        let checked = saved_data::require_checked().expect("checked saved data required in start");
        let live = save.read(&change.world, key);
        // Absent and present-but-empty must differ, even on the first click.
        let stale = || ArchiveEdit {
            key,
            expected: live.is_none().then_some(&[]),
            replacement,
        };
        if checked.write(change.world, stale()) || change.commit_checked(checked, stale()) {
            moddedmc_api::error("abi_preimage accepted stale archive");
            return;
        }
        change.commit_checked(
            checked,
            ArchiveEdit {
                key,
                expected: live.as_deref(),
                replacement,
            },
        )
    } else {
        change.commit(key, replacement)
    };
    if committed {
        moddedmc_api::info(&format!(
            "abi_preimage id={} before={count} after={after_count} passed=true",
            change.inventory
        ));
    } else {
        moddedmc_api::info(&format!(
            "abi_preimage id={} commit rejected",
            change.inventory
        ));
    }
}

fn managed_changed(change: ManagedChange<'_>) {
    if change.change.inventory == 12 {
        let returned = inventory_menu::require_return_slot().unwrap().slot(&change);
        let mut change = change.change;
        let mut record = std::collections::HashMap::new();
        for (slot, bytes) in change.slots().enumerate() {
            if let Some(bytes) = bytes {
                record.insert(
                    slot.to_string(),
                    fastnbt::from_bytes::<fastnbt::Value>(bytes).unwrap(),
                );
            }
        }
        if change.commit(
            *WORK_KEY.get().unwrap(),
            &fastnbt::to_bytes(&record).unwrap(),
        ) {
            moddedmc_api::info(&format!(
                "abi_workstation remaining={} returned={returned:?}",
                record.len()
            ));
        }
    } else if change.change.inventory == 11 {
        check_wide(change.change);
    } else {
        check_preimage(change.change);
    }
}

fn wide_record(world: &moddedmc_api::content::World<'_>) -> Option<Vec<u8>> {
    let key = *WIDE_KEY.get()?;
    Some(
        saved_data::require()
            .ok()?
            .read(world, key)
            .unwrap_or_else(|| {
                // WideStack encodes an explicit empty component patch in the preimage.
                use fastnbt::Value;
                fastnbt::to_bytes(&Value::Compound(std::collections::HashMap::from([
                    ("id".into(), Value::String("minecraft:diamond".into())),
                    ("count".into(), Value::Int(1024)),
                    ("components".into(), Value::Compound(Default::default())),
                ])))
                .expect("fixture stack")
            }),
    )
}

fn check_wide(mut change: Change<'_>) {
    let Some(record) = wide_record(&change.world) else {
        return;
    };
    let Some(before) = change.before_slots().map(|s| s.collect::<Vec<_>>()) else {
        return;
    };
    let after = change.slots().collect::<Vec<_>>();
    let decode = |data: &[u8]| fastnbt::from_bytes::<fastnbt::Value>(data).ok();
    if !untouched_tail(&before, &after, true) || before[0].and_then(decode) != decode(&record) {
        moddedmc_api::info("abi_wide mismatch");
        return;
    }
    let count = |data: Option<&[u8]>| {
        data.and_then(|b| fastnbt::from_bytes::<SavedStack>(b).ok())
            .map_or(0, |s| s.count)
    };
    let old = count(before[0]);
    let new = count(after[0]);
    if let Some(&key) = WIDE_KEY.get()
        && change.commit(key, after[0].unwrap_or_default())
    {
        moddedmc_api::info(&format!("abi_wide before={old} after={new}"));
    }
}

fn managed_action(_: Action<'_>) {}
fn managed_validity(_: Validity<'_>) -> bool {
    true
}
fn managed_accept(_: &[u8], _: u8, _: &[u8]) -> bool {
    false
}
fn managed_route(_: &[u8], _: &[u8]) -> u64 {
    0
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
        let _ = MENUS.set(inventory_menu::require_actions()?);
        saved_data::require()?;
        saved_data::require_checked()?;
        inventory_menu::require_before_slots()?;
        if inventory_menu::require_durable_checkpoint().is_ok() {
            moddedmc_api::info("abi_inventory_menu durable checkpoint available");
        }
        let _ = MANAGED.set(inventory_menu::require_managed()?);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let menus = MENUS.get().expect("inventory menu required in start");
        let save = saved_data::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        let _ = RECORD.set(save.register(registry, "fixture_items")?);
        let _ = OVERFLOW.set(save.register(registry, "fixture_overflow")?);
        let _ = KIND.set(menus.menus().register(registry, changed)?);
        menus.on_action(registry, clicked)?;
        let _ = PREIMAGE_KEYS.set([
            save.register(registry, "legacy_preimage")?,
            save.register(registry, "managed_preimage")?,
        ]);
        let _ = WIDE_KEY.set(save.register(registry, "wide_preimage")?);
        let _ = WORK_KEY.set(save.register(registry, "workstation")?);
        registry.add_command("abi_workstation", "Open a temporary workstation", 12)?;
        registry.add_command("abi_ground_inputs", "Drop workstation inputs on close", 14)?;
        registry.add_command(
            "abi_workstation_alias",
            "Probe a shared view of the workstation",
            13,
        )?;
        let managed = MANAGED.get().expect("managed required in start");
        let _ = MANAGED_KIND.set(managed.register(
            registry,
            managed_changed,
            managed_action,
            managed_validity,
            managed_accept,
            managed_route,
        )?);
        registry.add_command("abi_menu_preimage", "Open legacy preimage fixture", 6)?;
        registry.add_command("abi_menu_wide", "Open wide count fixture", 11)?;
        registry.add_command("abi_menu_probe_fence", "Probe a pending archive write", 8)?;
        registry.add_command(
            "abi_menu_probe_stale",
            "Change the backing record behind a view",
            10,
        )?;
        registry.add_command(
            "abi_menu_probe_items",
            "Count exact recovered diamond components",
            9,
        )?;
        registry.add_command(
            "abi_menu_preimage_managed",
            "Open managed preimage fixture",
            7,
        )?;
        registry.add_command("abi_menu", "Open the fixture inventory", 0)?;
        registry.add_command("abi_menu_deny", "Open an inventory that declines edits", 1)?;
        registry.add_command("abi_menu_equipment", "Open matching equipment", 2)?;
        registry.add_command("abi_menu_restore", "Restore matching equipment", 3)?;
        registry.add_command("abi_menu_saved", "Inspect the saved fixture records", 4)?;
        registry.add_command(
            "abi_menu_alias",
            "Check that a control cannot be opened as a normal slot",
            5,
        )?;
        moddedmc_api::info("abi_inventory_menu ready");
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let (Some(player), Some(&menus), Some(&kind)) = (command.player, MENUS.get(), KIND.get())
        else {
            return 0;
        };
        if tag == 3 {
            return i32::from(restore(menus, kind, &player));
        }
        if matches!(tag, 12..=14) {
            let managed = *MANAGED.get().unwrap();
            let kind = *MANAGED_KIND.get().unwrap();
            let access = [Access {
                take: true,
                insert: false,
            }; 9];
            return i32::from(
                player.with_entity_context(|world, _| {
                    let slots = ManagedSlots {
                        world,
                        access: &access,
                        controls: &[],
                        context: &[],
                    };
                    if tag == 13 {
                        let opened =
                            managed.open(&player, kind, 12, "Alias", slots, || Some(vec![None; 9]));
                        moddedmc_api::info(&format!("abi_workstation alias={opened}"));
                        return !opened;
                    }
                    let close = if tag == 14 {
                        inventory_menu::CloseInputs::Ground(0b101)
                    } else {
                        inventory_menu::CloseInputs::Inventory(0b101)
                    };
                    managed.open_with_close(
                        &player,
                        kind,
                        12,
                        "Workstation",
                        slots,
                        &[0; 9],
                        close,
                        || {
                            let mut stacks = vec![None; 9];
                            if let Some(bytes) =
                                saved_data::require().ok()?.read(&world, *WORK_KEY.get()?)
                            {
                                let record: std::collections::HashMap<String, fastnbt::Value> =
                                    fastnbt::from_bytes(&bytes).ok()?;
                                for (index, value) in record {
                                    *stacks.get_mut(index.parse::<usize>().ok()?)? =
                                        Some(fastnbt::to_bytes(&value).ok()?);
                                }
                            } else {
                                stacks[0] = Some(initial_preimage());
                                stacks[2] = Some(
                                    fastnbt::to_bytes(&Stack {
                                        id: "minecraft:paper",
                                        count: 2,
                                    })
                                    .ok()?,
                                );
                                stacks[8] = Some(empty_bundle());
                            }
                            Some(stacks)
                        },
                    )
                }) == Some(true),
            );
        }
        if tag == 11 {
            let (Some(&managed), Some(&managed_kind)) = (MANAGED.get(), MANAGED_KIND.get()) else {
                return 0;
            };
            let access = [Access {
                take: true,
                insert: false,
            }; 9];
            return i32::from(
                player.with_entity_context(|world, _| {
                    managed.open_wide(
                        &player,
                        managed_kind,
                        tag,
                        "Wide storage",
                        ManagedSlots {
                            world,
                            access: &access,
                            controls: &[],
                            context: &[],
                        },
                        &[2048; 9],
                        || {
                            let mut slots = vec![None; 9];
                            let record = wide_record(&world)?;
                            slots[0] = (!record.is_empty()).then_some(record);
                            slots[8] = Some(empty_bundle());
                            Some(slots)
                        },
                    )
                }) == Some(true),
            );
        }
        if tag == 5 {
            let access = [Access {
                take: true,
                insert: false,
            }; 9];
            let opened = menus
                .menus()
                .open(&player, kind, 2, "Alias", &access, || Some(vec![None; 9]));
            if !opened {
                moddedmc_api::info("abi_inventory_menu rejected unlocked alias");
            }
            return i32::from(!opened);
        }
        if tag == 8 {
            return i32::from(
                player.with_entity_context(|world, _| {
                    let Some(key) = preimage_key(6) else {
                        return false;
                    };
                    let Some(record) = preimage_record(&world, 6) else {
                        return false;
                    };
                    let Ok(save) = saved_data::require() else {
                        return false;
                    };
                    let write = save.write(&world, key, &record);
                    let commit = save.commit(&world, key, &record);
                    moddedmc_api::info(&format!(
                        "abi_preimage fence write={write} commit={commit:?}"
                    ));
                    true
                }) == Some(true),
            );
        }
        if tag == 9 {
            return i32::from(player.with_entity_context(|_, entity| {
                use fastnbt::Value;
                let mut exact = 0;
                let mut other = 0;
                for slot in 0..41 {
                    let Some(bytes) = entity.player_inventory_stack(slot) else { continue; };
                    let Ok(Value::Compound(stack)) = fastnbt::from_bytes::<Value>(&bytes) else { return false; };
                    if stack.get("id") != Some(&Value::String("minecraft:diamond".to_owned())) {
                        continue;
                    }
                    let Some(Value::Int(count)) = stack.get("count") else { return false; };
                    let marked = matches!(stack.get("components"), Some(Value::Compound(components))
                        if matches!(components.get("minecraft:custom_data"), Some(Value::Compound(custom))
                            if custom.get("w7_marker") == Some(&Value::String("exact".to_owned()))));
                    if marked { exact += count; } else { other += count; }
                }
                moddedmc_api::info(&format!("abi_preimage recovered exact={exact} other={other}"));
                true
            }) == Some(true));
        }
        if tag == 10 {
            return i32::from(
                player.with_entity_context(|world, _| {
                    use fastnbt::Value;
                    let Some(key) = preimage_key(6) else {
                        return false;
                    };
                    let Some(record) = preimage_record(&world, 6) else {
                        return false;
                    };
                    let Ok(Value::Compound(mut stack)) = fastnbt::from_bytes::<Value>(&record)
                    else {
                        return false;
                    };
                    stack.insert("count".to_owned(), Value::Int(5));
                    let Ok(bytes) = fastnbt::to_bytes(&Value::Compound(stack)) else {
                        return false;
                    };
                    let Ok(save) = saved_data::require() else {
                        return false;
                    };
                    let committed = save.commit(&world, key, &bytes) == Some(true);
                    moddedmc_api::info(&format!("abi_preimage stale backing change={committed}"));
                    committed
                }) == Some(true),
            );
        }
        if (6..=7).contains(&tag) {
            let access = [Access {
                take: true,
                insert: false,
            }; 9];
            return i32::from(
                player.with_entity_context(|world, _| {
                    let load = || {
                        let bytes = preimage_record(&world, tag)?;
                        let mut slots = vec![None; 9];
                        slots[0] = (!bytes.is_empty()).then_some(bytes);
                        if tag == 7 {
                            slots[8] = Some(empty_bundle());
                        }
                        Some(slots)
                    };
                    if tag == 6 {
                        menus
                            .menus()
                            .open(&player, kind, tag, "Legacy preimage", &access, load)
                    } else {
                        let (Some(&managed), Some(&managed_kind)) =
                            (MANAGED.get(), MANAGED_KIND.get())
                        else {
                            return false;
                        };
                        managed.open(
                            &player,
                            managed_kind,
                            tag,
                            "Managed preimage",
                            ManagedSlots {
                                world,
                                access: &access,
                                controls: &[],
                                context: &[],
                            },
                            load,
                        )
                    }
                }) == Some(true),
            );
        }
        let item = if tag == 2 {
            Stack {
                id: "minecraft:diamond_helmet",
                count: 1,
            }
        } else {
            Stack {
                id: "minecraft:diamond",
                count: 7,
            }
        };
        let mut access = [Access {
            take: true,
            insert: false,
        }; 9];
        let controls = if tag == 2 {
            access[7..].fill(Access {
                take: false,
                insert: false,
            });
            &[Control { slot: 8, tag: 0 }, Control { slot: 7, tag: 1 }][..]
        } else {
            &[]
        };
        i32::from(
            player.with_entity_context(|world, _| {
                menus.open(
                    &player,
                    kind,
                    tag,
                    "Fixture inventory",
                    ActionSlots {
                        world,
                        access: &access,
                        controls,
                    },
                    || {
                        let mut slots = vec![None; 9];
                        slots[0] = Some(fastnbt::to_bytes(&item).ok()?);
                        if tag == 2 {
                            slots[7] = Some(
                                fastnbt::to_bytes(&Stack {
                                    id: "minecraft:compass",
                                    count: 1,
                                })
                                .ok()?,
                            );
                            slots[8] = Some(
                                fastnbt::to_bytes(&Stack {
                                    id: "minecraft:barrier",
                                    count: 1,
                                })
                                .ok()?,
                            );
                        }
                        Some(slots)
                    },
                )
            }) == Some(true),
        )
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_inventory_menu");
