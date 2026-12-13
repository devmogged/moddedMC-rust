use moddedmc_api::{
    Command, Menu, MenuButton, Player,
    abi::{FIRST_ADDITIONAL_DEATH_SLOT, MAX_ADDITIONAL_DEATH_DROPS},
    commands::Argument,
    content::World,
    entities::Entity,
    inventory_menu::{Access, Action, ActionSlots, Change, Control},
    lifecycle,
};

use crate::settings::now_millis;
use crate::{
    MODERATOR_LEVEL, RUNTIME, Runtime, UUID_HISTORY, archive,
    menus::{
        RESTORE, RESTORE_SLOT, additional_targets, inventory_slots, main_access, matching_targets,
        restore_button_stack,
    },
    player_uuid,
    records::{Grave, PAGE_SLOTS, SavedStack},
};

const ACTION_PREFIX: &str = "corpse:history/";
const CREATIVE_MODE: i32 = 1;
const CREATIVE_PREVIEW: u32 = 1 << 31;
// Reserve the high bit for history, then one page number and a viewer id.
const PAGE_COUNT: usize = MAX_ADDITIONAL_DEATH_DROPS.div_ceil(PAGE_SLOTS) + 1;
const VIEWER_MASK: u32 = CREATIVE_PREVIEW / PAGE_COUNT.next_power_of_two() as u32 - 1;
const ADDITIONAL_RESTORE: u8 = 53;

fn additional(death: &Grave) -> impl Iterator<Item = &SavedStack> {
    death
        .original
        .iter()
        .filter(|item| item.slot >= FIRST_ADDITIONAL_DEATH_SLOT as i32)
}

#[derive(Clone, Copy)]
pub struct DeathLink {
    id: i64,
    record: [u8; 16],
}

impl DeathLink {
    fn matches(self, death: &Grave) -> bool {
        self.id == death.id && death.uuid() == Some(self.record)
    }
}

pub fn personal(runtime: Runtime, world: World<'_>, player: &Player<'_>) -> bool {
    let Some(uuid) = player_uuid(runtime, player) else {
        return false;
    };
    show(runtime, world, player, &uuid, None)
}

pub fn moderated(runtime: Runtime, player: Player<'_>, tag: u64, command: &Command<'_>) -> bool {
    let Some(commands) = runtime.interfaces.commands else {
        return false;
    };
    if !can_moderate(&player) {
        return false;
    }
    let target = if tag == UUID_HISTORY {
        commands.uuid(command, "player_uuid")
    } else {
        let mut target = None;
        commands.select(command, "player", Argument::Player, |_, entity, _| {
            target = runtime.interfaces.mobs.uuid(entity);
        });
        target
    };
    let Some(target) = target else {
        return false;
    };
    player.with_entity_context(|world, _| show(runtime, world, &player, &target, None))
        == Some(true)
}

fn can_moderate(player: &Player<'_>) -> bool {
    player
        .permission_level()
        .is_some_and(|level| level >= MODERATOR_LEVEL)
}

fn show(
    runtime: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    uuid: &[u8; 16],
    requested: Option<DeathLink>,
) -> bool {
    let now = now_millis();
    let menu = archive(runtime, world, |current| {
        let deaths: Vec<_> = current
            .deaths
            .iter()
            .rev()
            .filter(|death| death.is_recorded(now) && death.owns(uuid))
            .collect();
        let index = requested.map_or(Some(0), |link| {
            deaths.iter().position(|death| link.matches(death))
        })?;
        let death = deaths.get(index)?;
        let [x, y, z] = death.position;
        let mut buttons = Vec::new();
        if let Some(newer) = index.checked_sub(1).and_then(|index| deaths.get(index)) {
            buttons.extend(button("Newer", "show", newer));
        }
        buttons.extend(button("Show items", "items", death));
        for page in 1..=additional(death).count().div_ceil(PAGE_SLOTS) {
            buttons.extend(button(
                &format!("Additional items {page}"),
                &format!("additional-{page}"),
                death,
            ));
        }
        buttons.extend(button("Death location", "location", death));
        if let Some(older) = deaths.get(index + 1) {
            buttons.extend(button("Older", "show", older));
        }
        Some(Menu {
            title: format!("Death History ({}/{})", index + 1, deaths.len()),
            body: format!(
                "{}\n{}\n{}\n{x:.1}, {y:.1}, {z:.1}",
                death.owner,
                timestamp(death.created_at),
                death.dimension
            ),
            buttons,
        })
    })
    .flatten();
    if let Some(menu) = menu {
        player.show_menu(&menu);
        true
    } else {
        if requested.is_none() {
            if player_uuid(runtime, player).as_ref() == Some(uuid) {
                player.send_message("You have no recorded deaths.");
            } else {
                player.send_message("That player has no recorded deaths.");
            }
        }
        false
    }
}

fn button(label: &str, action: &str, death: &Grave) -> Option<MenuButton> {
    let record = u128::from_be_bytes(death.uuid()?);
    Some(MenuButton {
        label: label.to_owned(),
        tooltip: String::new(),
        action: format!("{ACTION_PREFIX}{action}/{}/{record:032x}", death.id),
    })
}

pub fn click(player: Player<'_>, action: &str) {
    let Some((verb, death)) = action
        .strip_prefix(ACTION_PREFIX)
        .and_then(|action| action.split_once('/'))
    else {
        return;
    };
    let (Some((id, record)), Some(&runtime)) = (death.split_once('/'), RUNTIME.get()) else {
        return;
    };
    let (Ok(id), Ok(record)) = (id.parse::<i64>(), u128::from_str_radix(record, 16)) else {
        return;
    };
    let link = DeathLink {
        id,
        record: record.to_be_bytes(),
    };
    player.with_entity_context(|world, entity| match verb {
        "show" => authorized_death(runtime, world, &player, link, |death, _| death.owner_uuid())
            .is_some_and(|uuid| show(runtime, world, &player, &uuid, Some(link))),
        "items" => show_items(runtime, world, &player, entity, link, 0),
        _ if verb.starts_with("additional-") => verb
            .strip_prefix("additional-")
            .and_then(|page| page.parse::<usize>().ok())
            .filter(|page| (1..PAGE_COUNT).contains(page))
            .is_some_and(|page| show_items(runtime, world, &player, entity, link, page)),
        "location" => suggest_location(runtime, world, player, link),
        _ => false,
    });
}

fn authorized_death<T>(
    runtime: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    link: DeathLink,
    read: impl FnOnce(&Grave, bool) -> Option<T>,
) -> Option<T> {
    let viewer = player_uuid(runtime, player)?;
    let moderator = can_moderate(player);
    let now = now_millis();
    archive(runtime, world, |current| {
        let death = current.get(link.id)?;
        let own = death.owns(&viewer);
        if (own || moderator) && link.matches(death) && death.is_recorded(now) {
            read(death, own)
        } else {
            None
        }
    })?
}

fn suggest_location(
    runtime: Runtime,
    world: World<'_>,
    player: Player<'_>,
    link: DeathLink,
) -> bool {
    let Some((dimension, [x, y, z])) =
        authorized_death(runtime, world, &player, link, |death, _| {
            Some((
                death.dimension.clone(),
                death.position.map(|coord| coord.floor() as i32),
            ))
        })
    else {
        return false;
    };
    let Ok(chat) = lifecycle::require() else {
        return false;
    };
    let component = serde_json::json!({
        "text": "Death location ",
        "extra": [{
            "text": format!("[{x}, {y}, {z}]"),
            "color": "green",
            "click_event": {
                "action": "suggest_command",
                "command": format!("/execute in {dimension} run tp @s {x} {y} {z}")
            }
        }]
    });
    chat.send_component(player, &component.to_string(), false)
}

fn show_items(
    runtime: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    entity: Entity<'_>,
    link: DeathLink,
    page: usize,
) -> bool {
    let Ok(number) = u32::try_from(link.id) else {
        return false;
    };
    let Some((owner, mut items, own)) =
        authorized_death(runtime, world, player, link, |death, own| {
            let items = if page == 0 {
                inventory_slots(&death.original)
            } else {
                let mut items: Vec<_> = additional(death)
                    .skip((page - 1) * PAGE_SLOTS)
                    .take(PAGE_SLOTS)
                    .map(|item| Some(item.bytes()))
                    .collect();
                if items.is_empty() {
                    return None;
                }
                items.resize(54, None);
                items
            };
            Some((death.owner.clone(), items, own))
        })
    else {
        return false;
    };
    let mut viewer = VIEWER_MASK;
    let restore = if page == 0 {
        RESTORE_SLOT
    } else {
        ADDITIONAL_RESTORE
    };
    if own
        && runtime.interfaces.mobs.game_mode(entity) == Some(CREATIVE_MODE)
        && let Ok(id) = u32::try_from(entity.id())
        && id < VIEWER_MASK
    {
        viewer = id;
        items[usize::from(restore)] = restore_button_stack();
    }
    let controls = [Control {
        slot: restore,
        tag: RESTORE,
    }];
    let creative = viewer != VIEWER_MASK;
    let access = if page == 0 {
        main_access(creative).to_vec()
    } else {
        (0..items.len())
            .map(|slot| Access {
                take: creative && slot < PAGE_SLOTS,
                insert: false,
            })
            .collect()
    };
    // Live body pages use the lower half. Creative viewers each get their own copy.
    let preview = CREATIVE_PREVIEW | (page as u32 * (VIEWER_MASK + 1)) | viewer;
    let inventory = (u64::from(number) << 32) | u64::from(preview);
    runtime.interfaces.menus.open(
        player,
        runtime.menu,
        inventory,
        &format!("Death of {owner}"),
        ActionSlots {
            world,
            access: &access,
            controls: if creative { &controls } else { &[] },
        },
        || Some(items),
    )
}

pub fn creative_player(inventory: u64) -> Option<i32> {
    let preview = u32::try_from(inventory & u64::from(u32::MAX)).ok()?;
    if preview & VIEWER_MASK == VIEWER_MASK || preview & CREATIVE_PREVIEW == 0 {
        return None;
    }
    i32::try_from(preview & VIEWER_MASK).ok()
}

pub fn transfer(action: Action<'_>, player_id: i32) {
    let Some(&runtime) = RUNTIME.get() else {
        return;
    };
    if action.tag != RESTORE
        || action.player.with_entity_context(|_, entity| {
            entity.id() == player_id
                && runtime.interfaces.mobs.game_mode(entity) == Some(CREATIVE_MODE)
        }) != Some(true)
    {
        return;
    }
    let targets = if action.inventory as u32 & !(CREATIVE_PREVIEW | VIEWER_MASK) == 0 {
        matching_targets()
    } else {
        additional_targets()
    };
    if !runtime.interfaces.menus.menus().restore_matching(
        &action.player,
        runtime.menu,
        action.inventory,
        &targets,
    ) {
        action
            .player
            .send_message("No saved items could be transferred.");
    }
}

pub fn change(mut change: Change<'_>, player_id: i32) {
    let Some(&runtime) = RUNTIME.get() else {
        return;
    };
    if change.overflow().len() != 0 {
        return;
    }
    let permitted = runtime
        .interfaces
        .entities
        .with_entity(change.world, player_id, |entity| {
            runtime.interfaces.mobs.uuid(entity) == Some(change.player_uuid)
                && runtime.interfaces.mobs.game_mode(entity) == Some(CREATIVE_MODE)
        })
        == Some(true);
    let Some(id) = u32::try_from(change.inventory >> 32).ok().map(i64::from) else {
        return;
    };
    let recorded = permitted
        && archive(runtime, change.world, |current| {
            current.get(id).is_some_and(|death| {
                death.owns(&change.player_uuid) && death.is_recorded(now_millis())
            })
        }) == Some(true);
    if recorded {
        change.commit(runtime.preview_key, &[]);
    }
}

fn timestamp(milliseconds: i64) -> String {
    let seconds = milliseconds / 1000;
    if !(0..253_402_300_800).contains(&seconds) {
        return String::new();
    }
    let mut days = seconds / 86_400;
    let mut year = 1970;
    let leap = |year| year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    loop {
        let length = 365 + i64::from(leap(year));
        if days < length {
            break;
        }
        days -= length;
        year += 1;
    }
    let lengths = [
        31,
        28 + i64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 1;
    for length in lengths {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let (hour, minute, second) = ((seconds / 3600) % 24, (seconds / 60) % 60, seconds % 60);
    format!(
        "{year:04}/{month:02}/{:02} {hour:02}:{minute:02}:{second:02} UTC",
        days + 1
    )
}
