//! Placed Storage settings templates. The archive contains settings, never inventory.
use crate::{
    API, MENU, View,
    double_chests::Container,
    inventory::{Compound, Inventory},
    memory::{self, PersonalPreset},
    pages::control_stack,
};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Player, RegistrationError, Registry,
    abi::ENTITY_ALIVE,
    content::World,
    entities::{self, Entity},
    inventory_menu::{self, Access, Control, ManagedSlots, Validity},
    native_screen::{self, Layout, Role, Slot, State},
    saved_data::{self, Key},
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

const FLAG: u64 = 1 << 61;
const MASK: u64 = FLAG - 1;
const NUMBERED: usize = 9;
const NAMED: usize = 18;
const PAGE: usize = 45;
const BACK: usize = 45;
const PREV: usize = 46;
const NEXT: usize = 47;
const MAIN_CONTEXT: usize = 48;
const APPLY: usize = 49;
const EXPORT: usize = 50;
const REMEMBER: usize = 51;
const PREVIEW: usize = 64;
const SAVE: usize = 96;
const ACCESS: [Access; 54] = [Access {
    take: false,
    insert: false,
}; 54];
const LIMITS: [u32; 54] = [0; 54];
static KEY: OnceLock<Key> = OnceLock::new();
static SEARCH_PREFS: OnceLock<sophisticated_template_data::PlayerSearchPreferences> =
    OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
type Sessions = HashMap<(usize, String), Session>;
static SESSIONS: LazyLock<Mutex<Sessions>> = LazyLock::new(Mutex::default);
type Pending = HashMap<(usize, u64), String>;
static TEXT: LazyLock<Mutex<Pending>> = LazyLock::new(Mutex::default);
static HAS_TEXT: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Presets {
    numbered: Vec<PersonalPreset>,
    named: BTreeMap<String, PersonalPreset>,
}
type Archive = BTreeMap<String, Presets>;

#[derive(Clone, PartialEq, Eq)]
enum Choice {
    Number(usize),
    Name(String),
    Pack {
        generation: u64,
        index: usize,
        name: String,
    },
}

#[derive(Clone)]
enum Panel {
    List(usize),
    Export(usize),
    Preview {
        list: usize,
        key: Choice,
        preset: PersonalPreset,
        page: usize,
    },
}

#[derive(Clone)]
struct Session {
    id: u64,
    uuid: [u8; 16],
    entity: i32,
    target: View,
    panel: Panel,
    choices: Vec<Choice>,
    more: bool,
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    saved_data::require()?;
    native_screen::require()?;
    moddedmc_api::mobs::require()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    SEARCH_PREFS
        .set(sophisticated_template_data::PlayerSearchPreferences::register(registry)?)
        .map_err(|_| RegistrationError::DuplicateId)?;
    KEY.set(
        saved_data::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register(registry, "storage_settings_templates")?,
    )
    .map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) fn is_editor(id: u64) -> bool {
    id & !MASK == FLAG
}

fn uuid(entity: Entity<'_>) -> Option<[u8; 16]> {
    moddedmc_api::mobs::require().ok()?.uuid(entity)
}

fn player_remembers(world: World<'_>, owner: [u8; 16]) -> bool {
    SEARCH_PREFS
        .get()
        .is_some_and(|prefs| prefs.enabled(world, owner))
}

pub(crate) fn remember_for(player: &Player<'_>) -> bool {
    player
        .with_entity_context(|world, entity| {
            uuid(entity).is_some_and(|id| player_remembers(world, id))
        })
        .unwrap_or(false)
}

fn owner_key(owner: [u8; 16]) -> String {
    owner.iter().map(|b| format!("{b:02x}")).collect()
}

fn name_ok(name: &str) -> bool {
    !name.trim().is_empty()
        && name.encode_utf16().count() <= 50
        && !name.chars().any(char::is_control)
}

// Java's per-player TreeMap<String, ...> orders the named display entries
// by UTF-16 units. Keep the archive's exact String keys and lookup policy.
fn named_choices(book: &Presets) -> impl Iterator<Item = Choice> + '_ {
    let mut names: Vec<_> = book.named.keys().collect();
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    names.into_iter().map(|name| Choice::Name(name.clone()))
}

fn decode(bytes: &[u8]) -> Option<Archive> {
    let doc: Compound = fastnbt::from_bytes(bytes).ok()?;
    doc.into_iter()
        .map(|(owner, value)| {
            let Value::Compound(mut record) = value else {
                return None;
            };
            let Value::List(numbered) = record.remove("numbered")? else {
                return None;
            };
            let Value::Compound(named) = record.remove("named")? else {
                return None;
            };
            if numbered.len() > NUMBERED {
                return None;
            }
            let numbered = numbered
                .into_iter()
                .map(PersonalPreset::from_value)
                .collect::<Option<Vec<_>>>()?;
            let named = named
                .into_iter()
                .map(|(name, row)| Some((name, PersonalPreset::from_value(row)?)))
                .collect::<Option<BTreeMap<_, _>>>()?;
            Some((owner, Presets { numbered, named }))
        })
        .collect()
}

fn encode(archive: Archive) -> Option<Vec<u8>> {
    let document: Compound = archive
        .into_iter()
        .map(|(owner, presets)| {
            let numbered = Value::List(
                presets
                    .numbered
                    .into_iter()
                    .map(PersonalPreset::into_value)
                    .collect(),
            );
            let named = Value::Compound(
                presets
                    .named
                    .into_iter()
                    .map(|(key, snapshot)| (key, snapshot.into_value()))
                    .collect(),
            );
            (
                owner,
                Value::Compound([("numbered".into(), numbered), ("named".into(), named)].into()),
            )
        })
        .collect();
    fastnbt::to_bytes(&document).ok()
}

fn read(world: World<'_>) -> Option<Archive> {
    saved_data::require()
        .ok()?
        .read(&world, *KEY.get()?)
        .map_or_else(|| Some(Archive::new()), |bytes| decode(&bytes))
}

fn write(world: World<'_>, archive: Archive) -> Option<()> {
    saved_data::require()
        .ok()?
        .write(&world, *KEY.get()?, &encode(archive)?)
        .then_some(())
}

fn lookup<'a>(book: &'a Presets, key: &Choice) -> Option<&'a PersonalPreset> {
    match key {
        Choice::Number(n) => book.numbered.get(*n),
        Choice::Name(name) => book.named.get(name),
        Choice::Pack { .. } => None,
    }
}

fn selected(
    world: World<'_>,
    view: View,
    book: &Presets,
    key: &Choice,
    inventory: &Inventory,
) -> Option<PersonalPreset> {
    if let Choice::Pack {
        generation, index, ..
    } = key
    {
        let template = sophisticated_template_data::get(*generation, *index)?;
        template.has_slot_settings().then_some(())?;
        PersonalPreset::from_datapack(world, view, inventory, &template)
    } else {
        lookup(book, key)?.matching_target(world, view, inventory)
    }
}

fn session_key(world: World<'_>, player: &Player<'_>) -> (usize, String) {
    (world.id(), player.name().to_owned())
}

fn current(world: World<'_>, player: &Player<'_>, id: u64) -> Option<Session> {
    let guard = SESSIONS.lock().ok()?;
    let active = guard.get(&session_key(world, player))?;
    (active.id == id).then(|| active.clone())
}

pub(crate) fn valid(event: &Validity<'_>) -> bool {
    current(event.world, &event.player, event.inventory).is_some_and(|active| {
        event.context == active.id.to_le_bytes()
            && memory::load(event.world, &event.player, active.target).is_some()
    })
}

pub(crate) fn open(
    world: World<'_>,
    player: &Player<'_>,
    entity: Entity<'_>,
    target: View,
) -> Option<()> {
    show(world, player, entity, target, Panel::List(0))
}

type Stacks = Vec<Option<Vec<u8>>>;
fn draw(
    world: World<'_>,
    active: &mut Session,
    book: &Presets,
    inventory: &Inventory,
    remember_search: bool,
) -> Option<(String, Stacks, Vec<Control>)> {
    let capacity = inventory.capacity();
    let mut stacks = vec![None; 54];
    let mut controls = Vec::new();
    fn icon(
        stacks: &mut [Option<Vec<u8>>],
        controls: &mut Vec<Control>,
        slot: usize,
        tag: usize,
        item: &str,
        label: &str,
    ) -> Option<()> {
        stacks[slot] = Some(control_stack(item, label)?);
        controls.push(Control {
            slot: slot as u8,
            tag: tag as u64,
        });
        Some(())
    }
    macro_rules! button {
        ($slot:expr, $tag:expr, $item:expr, $name:expr) => {
            icon(&mut stacks, &mut controls, $slot, $tag, $item, $name)?
        };
    }
    let title = match &active.panel {
        Panel::List(list) => {
            let offset = list.saturating_mul(NAMED);
            let pack = sophisticated_template_data::current();
            let total = book.named.len()
                + pack.as_ref().map_or(0, |(_, entries)| {
                    entries
                        .iter()
                        .filter(|entry| entry.template.has_slot_settings())
                        .count()
                });
            active.more = total.saturating_sub(offset) > NAMED;
            button!(
                BACK,
                BACK,
                "minecraft:arrow",
                "Back to Slot Memory Settings"
            );
            if *list > 0 {
                button!(PREV, PREV, "minecraft:arrow", "Previous templates");
            }
            if active.more {
                button!(NEXT, NEXT, "minecraft:arrow", "Next templates");
            }
            for i in 0..NUMBERED {
                active.choices.push(Choice::Number(i));
                if i < book.numbered.len() {
                    button!(
                        9 + i,
                        PREVIEW + i,
                        "minecraft:enchanted_book",
                        &format!("Preview template {}", i + 1)
                    );
                }
                if i <= book.numbered.len() {
                    button!(
                        18 + i,
                        SAVE + i,
                        "minecraft:writable_book",
                        &format!("Save to template {}", i + 1)
                    );
                }
            }
            let extra = named_choices(book).chain(pack.iter().flat_map(|(generation, entries)| {
                entries
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| entry.template.has_slot_settings())
                    .map(|(index, entry)| Choice::Pack {
                        generation: *generation,
                        index,
                        name: entry.label.clone(),
                    })
            }));
            for (i, choice) in extra.skip(offset).take(NAMED).enumerate() {
                let index = i + NUMBERED;
                match &choice {
                    Choice::Name(name) => {
                        button!(18 + index, PREVIEW + index, "minecraft:book", name)
                    }
                    Choice::Pack { name, .. } => {
                        button!(
                            18 + index,
                            PREVIEW + index,
                            "minecraft:enchanted_book",
                            &format!("Datapack: {name}")
                        );
                    }
                    Choice::Number(_) => return None,
                }
                active.choices.push(choice);
            }
            button!(
                MAIN_CONTEXT,
                MAIN_CONTEXT,
                "minecraft:compass",
                memory::search_settings(inventory.entity_data())
                    .context
                    .label()
            );
            stacks[49] = Some(control_stack(
                "minecraft:name_tag",
                "Type a name above to save these settings",
            )?);
            button!(
                REMEMBER,
                REMEMBER,
                sophisticated_template_data::SearchSettings::remember_icon(remember_search),
                sophisticated_template_data::SearchSettings::remember_label(remember_search)
            );
            if sophisticated_template_data::supports_export() {
                button!(
                    EXPORT,
                    EXPORT,
                    "minecraft:writable_book",
                    "Export current settings to the world's datapack"
                );
            }
            "Personal storage templates".to_owned()
        }
        Panel::Export(_) => {
            button!(BACK, BACK, "minecraft:arrow", "Back to personal templates");
            stacks[49] = Some(control_stack(
                "minecraft:name_tag",
                "Type a filename to export these settings",
            )?);
            "Export Storage settings".to_owned()
        }
        Panel::Preview {
            key, preset, page, ..
        } => {
            if *page >= capacity.div_ceil(PAGE)
                || selected(world, active.target, book, key, inventory).as_ref() != Some(preset)
            {
                return None;
            }
            button!(BACK, BACK, "minecraft:arrow", "Back to personal templates");
            if *page > 0 {
                button!(PREV, PREV, "minecraft:arrow", "Previous preview page");
            }
            if page + 1 < capacity.div_ceil(PAGE) {
                button!(NEXT, NEXT, "minecraft:arrow", "Next preview page");
            }
            button!(
                APPLY,
                APPLY,
                "minecraft:lime_dye",
                "Apply settings without moving items"
            );
            let start = page * PAGE;
            for (slot, i) in (start..capacity.min(start + PAGE)).enumerate() {
                use sophisticated_template_data::{SlotImage, no_sort_sample};
                let color = preset.selected_no_sort_color(i);
                let raw = if let Some(id) = preset.sample_id(i) {
                    control_stack(
                        id,
                        if preset.keeps(i) {
                            "Remembered and kept in place"
                        } else {
                            "Remembered item"
                        },
                    )?
                } else if let Some(color) = color {
                    let (raw, role) = if let Some((_, raw)) = inventory.preview(i) {
                        (raw, SlotImage::Item)
                    } else {
                        (
                            control_stack(
                                &format!("minecraft:{}_stained_glass_pane", color.name()),
                                "Kept in place",
                            )?,
                            SlotImage::Empty,
                        )
                    };
                    stacks[slot] = no_sort_sample(&raw, Some(color), role);
                    continue;
                } else {
                    control_stack("minecraft:gray_stained_glass_pane", "Clear slot settings")?
                };
                stacks[slot] = if color.is_some() {
                    no_sort_sample(&raw, color, SlotImage::Item)
                } else {
                    Some(raw)
                };
            }
            match key {
                Choice::Number(n) => format!("Preview template {}", n + 1),
                Choice::Name(name) => format!("Preview: {name}"),
                Choice::Pack { name, .. } => sophisticated_template_data::preview_title(name),
            }
        }
    };
    Some((title, stacks, controls))
}

fn show(
    world: World<'_>,
    player: &Player<'_>,
    entity: Entity<'_>,
    target: View,
    panel: Panel,
) -> Option<()> {
    let (container, _) = memory::load(world, player, target)?;
    if container.storage.is_limited() {
        return None;
    }
    let owner = uuid(entity)?;
    let archive = read(world)?;
    let empty = Presets::default();
    let book = archive.get(&owner_key(owner)).unwrap_or(&empty);
    let id = FLAG | (NEXT_ID.fetch_add(1, Ordering::Relaxed) & MASK);
    let mut active = Session {
        id,
        uuid: owner,
        entity: entity.id(),
        target,
        panel,
        choices: Vec::new(),
        more: false,
    };
    let inventory = container.inventory()?;
    let remember = memory::search_settings(inventory.entity_data())
        .remembers(|| player_remembers(world, owner));
    let (title, stacks, controls) = draw(world, &mut active, book, &inventory, remember)?;
    let &menu = MENU.get()?;
    let context = id.to_le_bytes();
    let preview = matches!(active.panel, Panel::Preview { .. });
    let text_screen = matches!(active.panel, Panel::List(_) | Panel::Export(_));
    SESSIONS
        .lock()
        .ok()?
        .insert(session_key(world, player), active);
    if !API.get()?.menus.open_recovery(
        player,
        menu,
        id,
        &title,
        ManagedSlots {
            world,
            access: &ACCESS,
            context: &context,
            controls: &controls,
        },
        &LIMITS,
        None,
        None,
        || Some(stacks),
    ) {
        SESSIONS.lock().ok()?.remove(&session_key(world, player));
        return None;
    }
    if preview {
        native_screen::projected_slot_style(player, menu, id, (1_u64 << PAGE) - 1, 0);
    }
    if text_screen && let Ok(screens) = native_screen::require() {
        let slots = (0u8..54)
            .map(|index| Slot {
                index,
                role: if controls.iter().any(|c| c.slot == index) {
                    Role::Control
                } else {
                    Role::Display
                },
                x: 8 + 18 * u16::from(index % 9),
                y: 18 + 18 * u16::from(index / 9),
            })
            .collect::<Vec<_>>();
        if let Some(screen) = screens.show_view(
            player,
            menu,
            id,
            Layout {
                width: 176,
                height: 225,
                inventory: [8, 143, 201],
                slots: &slots,
            },
            State::default(),
        ) {
            native_screen::text_input(player, screen, "", name_from_screen);
        }
    }
    Some(())
}

fn load(
    world: World<'_>,
    player: &Player<'_>,
    entity: Entity<'_>,
    active: &Session,
) -> Option<Container> {
    (entity.id() == active.entity
        && uuid(entity)? == active.uuid
        && entity.flags() & ENTITY_ALIVE != 0)
        .then_some(())?;
    inventory_menu::require_cursor()
        .ok()?
        .get(player, *MENU.get()?, active.id)?
        .is_empty()
        .then_some(())?;
    memory::load(world, player, active.target).map(|(container, _)| container)
}

pub(crate) fn action(
    world: World<'_>,
    player: &Player<'_>,
    entity: Entity<'_>,
    id: u64,
    tag: u64,
    quick: bool,
) -> Option<()> {
    if quick {
        return None;
    }
    let active = current(world, player, id)?;
    let container = load(world, player, entity, &active)?;
    let target = active.target;
    let mut archive = read(world)?;
    let book = archive.entry(owner_key(active.uuid)).or_default();
    let next = match (active.panel, usize::try_from(tag).ok()?) {
        (Panel::List(_), BACK) => return memory::open(world, player, target),
        (Panel::List(page), PREV) if page > 0 => Panel::List(page - 1),
        (Panel::List(page), NEXT) if active.more => Panel::List(page + 1),
        (Panel::List(list), tag) if (PREVIEW..PREVIEW + NUMBERED + NAMED).contains(&tag) => {
            let key = active.choices.get(tag - PREVIEW)?.clone();
            let preset = selected(world, target, book, &key, &container.inventory()?)?;
            Panel::Preview {
                list,
                key,
                preset,
                page: 0,
            }
        }
        (Panel::List(list), tag) if (SAVE..SAVE + NUMBERED).contains(&tag) => {
            let n = tag - SAVE;
            let inv = container.inventory()?;
            let preset = PersonalPreset::capture(inv.entity_data(), inv.capacity());
            match n.cmp(&book.numbered.len()) {
                std::cmp::Ordering::Less => book.numbered[n] = preset,
                std::cmp::Ordering::Equal => book.numbered.push(preset),
                _ => return None,
            }
            write(world, archive)?;
            Panel::List(list)
        }
        (Panel::List(list), EXPORT) if sophisticated_template_data::supports_export() => {
            Panel::Export(list)
        }
        (Panel::Export(list), BACK) => Panel::List(list),
        (Panel::List(list), MAIN_CONTEXT) => {
            let mut inv = container.inventory()?;
            let mut search = memory::search_settings(inv.entity_data());
            search.context = search.context.toggled();
            memory::set_search_settings(inv.entity_data_mut(), search);
            container.commit(world, inv).then_some(())?;
            Panel::List(list)
        }
        (Panel::List(list), REMEMBER) => {
            use sophisticated_template_data::MainSettingsContext;
            let mut inv = container.inventory()?;
            let mut search = memory::search_settings(inv.entity_data());
            match search.context {
                MainSettingsContext::Player => SEARCH_PREFS.get()?.toggle(world, active.uuid)?,
                MainSettingsContext::Container => {
                    search.forget_in_container = !search.forget_in_container;
                    memory::set_search_settings(inv.entity_data_mut(), search);
                    container.commit(world, inv).then_some(())?;
                }
            }
            Panel::List(list)
        }
        (Panel::Preview { list, .. }, BACK) => Panel::List(list),
        (
            Panel::Preview {
                list,
                key,
                preset,
                page,
            },
            PREV,
        ) if page > 0 => Panel::Preview {
            list,
            key,
            preset,
            page: page - 1,
        },
        (
            Panel::Preview {
                list,
                key,
                preset,
                page,
            },
            NEXT,
        ) if (page + 1) * PAGE < container.slots() => Panel::Preview {
            list,
            key,
            preset,
            page: page + 1,
        },
        (Panel::Preview { key, preset, .. }, APPLY) => {
            let mut inv = container.inventory()?;
            if selected(world, target, book, &key, &inv).as_ref() != Some(&preset) {
                return None;
            }
            if let Choice::Pack {
                generation, index, ..
            } = key
            {
                let template = sophisticated_template_data::get(generation, index)?;
                preset.apply_datapack(inv.entity_data_mut(), &template);
            } else {
                let capacity = inv.capacity();
                preset.apply(inv.entity_data_mut(), capacity);
            }
            if target.compression {
                // Refuse an inconsistent unformed family rather than closing
                // the player's paid bank under a newly applied memory image.
                crate::compression::memory_templates(world, &inv)?;
            }
            container.commit(world, inv).then_some(())?;
            crate::pages::schedule_refresh(world, target.position);
            return memory::open(world, player, target);
        }
        _ => return None,
    };
    show(world, player, entity, target, next)
}

fn name_from_screen(world: World<'_>, context: &[u8], name: &str) {
    let Ok(context) = context.try_into() else {
        return;
    };
    let id = u64::from_le_bytes(context);
    if is_editor(id)
        && name_ok(name)
        && let Ok(mut queue) = TEXT.lock()
    {
        queue.insert((world.id(), id), name.to_owned());
        HAS_TEXT.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn tick(world: World<'_>) {
    if !HAS_TEXT.load(Ordering::Relaxed) {
        return;
    }
    let pending = TEXT
        .lock()
        .ok()
        .map(|mut all| {
            let ids = all
                .keys()
                .filter(|(current, _)| *current == world.id())
                .copied()
                .collect::<Vec<_>>();
            let pending = ids
                .into_iter()
                .filter_map(|key| Some((key.1, all.remove(&key)?)))
                .collect::<Vec<_>>();
            HAS_TEXT.store(!all.is_empty(), Ordering::Relaxed);
            pending
        })
        .unwrap_or_default();
    if pending.is_empty() {
        return;
    }
    let Ok(entities) = entities::require() else {
        return;
    };
    for (id, name) in pending {
        let entity_id = SESSIONS.lock().ok().and_then(|sessions| {
            sessions.iter().find_map(|((current, _), session)| {
                (*current == world.id() && id == session.id).then_some(session.entity)
            })
        });
        let Some(entity_id) = entity_id else { continue };
        entities.with_entity(world, entity_id, |entity| {
            let player = entity.as_player()?;
            let active = current(world, &player, id)?;
            let target = load(world, &player, entity, &active)?.inventory()?;
            let preset = PersonalPreset::capture(target.entity_data(), target.capacity());
            let list = match active.panel {
                Panel::List(list) => {
                    let mut archive = read(world)?;
                    archive
                        .entry(owner_key(active.uuid))
                        .or_default()
                        .named
                        .insert(name, preset);
                    write(world, archive)?;
                    list
                }
                Panel::Export(list) => {
                    let published = preset.export_settings().is_some_and(|source| {
                        sophisticated_template_data::publish(world, &player, &name, &source)
                    });
                    if !published {
                        player.action_bar("Couldn't export these Storage settings.");
                        return None;
                    }
                    player.action_bar("Exported Storage settings to this world's datapack.");
                    list
                }
                Panel::Preview { .. } => return None,
            };
            show(world, &player, entity, active.target, Panel::List(list))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn named_template_choices_use_utf16_at_the_actual_page_boundary() {
        let names = [
            "00",
            "01",
            "02",
            "03",
            "04",
            "05",
            "06",
            "07",
            "08",
            "09",
            "10",
            "11",
            "12",
            "13",
            "A",
            "a",
            "a0",
            "\u{10000}",
            "\u{e000}",
        ];
        assert_eq!(names.len(), NAMED + 1);
        let mut book = Presets::default();
        book.numbered.push(PersonalPreset::default());
        for (index, &name) in names.iter().enumerate().rev() {
            assert!(name_ok(name));
            let data = Compound::from([(
                "sophisticatedstorage:noSortSlots".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![i32::try_from(index).unwrap()])),
            )]);
            book.named
                .insert(name.into(), PersonalPreset::capture(&data, names.len()));
        }
        let before = book.named.clone();
        let owner = owner_key([1; 16]);
        let saved = encode(BTreeMap::from([(owner.clone(), book)])).unwrap();
        let archive = decode(&saved).unwrap();
        let book = &archive[&owner];
        assert_eq!(book.named, before);
        assert_eq!(book.numbered.len(), 1);

        // Use the existing named-plus-pack pagination, with invented pack
        // choices in the order provided by the pack iterator.
        let pack = [
            Choice::Pack {
                generation: 17,
                index: 4,
                name: "Pack B".into(),
            },
            Choice::Pack {
                generation: 17,
                index: 1,
                name: "Pack A".into(),
            },
        ];
        let first: Vec<_> = named_choices(book)
            .chain(pack.clone())
            .take(NAMED)
            .collect();
        assert_eq!(first.len(), NAMED);
        for (choice, &name) in first.iter().zip(&names[..NAMED]) {
            assert!(matches!(choice, Choice::Name(actual) if actual == name));
            assert_eq!(lookup(book, choice), before.get(name));
        }
        let mut second = named_choices(book).chain(pack).skip(NAMED).take(NAMED);
        let last = second.next().unwrap();
        assert!(matches!(&last, Choice::Name(actual) if actual == names[NAMED]));
        assert_eq!(lookup(book, &last), before.get(names[NAMED]));
        assert!(matches!(
            second.next(),
            Some(Choice::Pack { generation: 17, index: 4, name }) if name == "Pack B"
        ));
        assert!(matches!(
            second.next(),
            Some(Choice::Pack { generation: 17, index: 1, name }) if name == "Pack A"
        ));
        assert!(second.next().is_none());
        assert_eq!(book.named, before);
    }

    #[test]
    fn archive_isolates_numbered_and_named_by_player_identity() {
        let (alice, bob) = (owner_key([1; 16]), owner_key([2; 16]));
        let mut first = Presets::default();
        first.numbered.push(PersonalPreset::default());
        first
            .named
            .insert("Mining".into(), PersonalPreset::default());
        let archive = BTreeMap::from([(alice.clone(), first), (bob.clone(), Presets::default())]);
        let saved = decode(&encode(archive).unwrap()).unwrap();
        assert_eq!(saved[&alice].numbered.len(), 1);
        assert!(lookup(&saved[&alice], &Choice::Name("Mining".into())).is_some());
        assert!(saved[&bob].numbered.is_empty() && saved[&bob].named.is_empty());
        assert!(!name_ok(&"a".repeat(51)));
        assert!(name_ok("Mining"));
    }
}
