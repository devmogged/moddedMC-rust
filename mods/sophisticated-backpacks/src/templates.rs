//! Player-owned snapshots of backpack settings. Never contains inventory stacks.
use super::settings::Settings;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Default, Deserialize, Serialize)]
pub(super) struct PlayerTemplates {
    numbered: Vec<Settings>,
    named: BTreeMap<String, Settings>,
}

pub(super) const NUMBERED_SLOTS: usize = 9;

impl PlayerTemplates {
    pub(super) fn numbered(&self) -> &[Settings] {
        &self.numbered
    }

    pub(super) fn named(&self) -> &BTreeMap<String, Settings> {
        &self.named
    }

    /// The release makes the next numbered slot available, never leaves gaps.
    pub(super) fn save_numbered(&mut self, slot: usize, snapshot: Settings) -> bool {
        if slot >= NUMBERED_SLOTS || slot > self.numbered.len() {
            return false;
        }
        if slot == self.numbered.len() {
            self.numbered.push(snapshot);
        } else {
            self.numbered[slot] = snapshot;
        }
        true
    }

    pub(super) fn save_named(&mut self, name: &str, snapshot: Settings) -> bool {
        if name.trim().is_empty()
            || name.encode_utf16().count() > 50
            || name.chars().any(char::is_control)
        {
            return false;
        }
        self.named.insert(name.to_owned(), snapshot);
        true
    }
}

/// A template can be previewed or applied to a smaller backpack without
/// carrying slot references outside its present capacity.
pub(super) fn fit(mut settings: Settings, capacity: usize) -> Settings {
    settings.memory.retain(|&i, _| i < capacity);
    settings.no_sort.retain(|&i| i < capacity);
    if settings.display.slot.is_some_and(|i| i >= capacity) {
        settings.display.slot = None;
        settings.display.rotation = 0;
        settings.display.depth = 0;
    }
    settings
}

pub(super) fn player_key(uuid: [u8; 16]) -> String {
    uuid.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_template_preview_refuses_a_different_key_at_the_old_row() {
        let mut source = PlayerTemplates::default();
        let original = Settings::default();
        assert!(source.save_numbered(0, original.clone()));
        assert!(source.save_named("Bravo", original.clone()));
        assert!(source.save_named("Charlie", original));
        let bag = super::super::Bag::new(5);
        let initial = Screen::new(View::List(0), &source, &bag, None).unwrap();
        let selection = |index, page| View::Preview {
            list: 0,
            index,
            page,
            pack: None,
        };
        let index = NUMBERED_SLOTS;
        assert!(selection(index, 0).is_personal_preview());
        assert!(!View::List(0).is_personal_preview());
        assert!(!View::Export(0).is_personal_preview());
        let public = View::Preview {
            list: 0,
            index,
            page: 0,
            pack: Some(PackChoice {
                generation: 1,
                index: 0,
            }),
        };
        assert!(!public.is_personal_preview());
        let preview = Screen::new(selection(index, 0), &source, &bag, None).unwrap();
        assert!(preview.matches_previous_personal_choice(&initial));
        let next_page = Screen::new(selection(index, 1), &source, &bag, None).unwrap();
        assert!(next_page.matches_previous_personal_choice(&preview));
        let other_row = Screen::new(selection(index + 1, 0), &source, &bag, None).unwrap();
        assert!(!other_row.matches_previous_personal_choice(&preview));

        // A changed setting on the same exact key still receives the
        // current preview and keeps the existing apply-time recheck.
        let mut revised = Settings::default();
        revised.no_sort.insert(1);
        assert!(source.save_named("Bravo", revised.clone()));
        let same = Screen::new(selection(index, 0), &source, &bag, None).unwrap();
        assert!(same.matches_previous_personal_choice(&initial));
        assert_eq!(same.selected().unwrap().1, revised);

        // A save queued ahead of an old row click can shift the row.
        assert!(source.save_named("Alpha", Settings::default()));
        let inserted = Screen::new(selection(index, 0), &source, &bag, None).unwrap();
        assert!(!inserted.matches_previous_personal_choice(&initial));
        assert!(!inserted.matches_previous_personal_choice(&preview));
        let numbered = Screen::new(selection(0, 0), &source, &bag, None).unwrap();
        assert!(numbered.matches_previous_personal_choice(&initial));

        source.named.remove("Alpha");
        source.named.remove("Bravo");
        let removed = Screen::new(selection(index, 0), &source, &bag, None).unwrap();
        assert!(!removed.matches_previous_personal_choice(&initial));
        source.named.remove("Charlie");
        let missing = Screen::new(selection(index, 0), &source, &bag, None).unwrap();
        assert!(!missing.matches_previous_personal_choice(&initial));
    }

    #[test]
    fn preserves_live_search_phrase_and_context() {
        let mut bag = super::super::Bag::new(0);
        bag.settings = serde_json::from_value(serde_json::json!({
            "search": {"phrase": "@minecraft #field Pocket", "context": "container"}
        }))
        .unwrap();
        let snbt = export_settings(&bag).unwrap();
        assert!(snbt.contains(r#""searchPhrase":"@minecraft #field Pocket""#));
        assert!(snbt.contains(r#""mainSettingsContext":"container""#));
    }

    #[test]
    fn a_public_no_sort_preset_does_not_change_the_bags_other_settings() {
        let mut bag = super::super::Bag::new(0);
        bag.settings.another_player_can_open = false;
        bag.settings.display.slot = Some(1);
        bag.settings.ignore_components = false;
        let template = sophisticated_template_data::Template {
            memory: None,
            no_sort: Some(sophisticated_template_data::NoSort {
                slots: vec![2, 99],
                color: Default::default(),
            }),
            item_display: None,
        };
        let saved = pack_settings(&bag, &template).unwrap();
        let mut expected = bag.settings.clone();
        expected.no_sort.insert(2);
        assert_eq!(saved, expected);
    }

    #[test]
    fn numbered_templates_advance_contiguously_and_named_keys_are_exact() {
        let mut templates = PlayerTemplates::default();
        let first = Settings::default();
        let mut next = first.clone();
        next.no_sort.insert(2);
        assert!(!templates.save_numbered(1, first.clone()));
        assert!(templates.save_numbered(0, first.clone()));
        assert!(templates.save_numbered(0, next.clone()));
        assert!(templates.save_numbered(1, first.clone()));
        assert_eq!(templates.numbered(), &[next.clone(), first.clone()]);
        assert!(!templates.save_numbered(NUMBERED_SLOTS, first.clone()));
        assert!(!templates.save_named("   ", first.clone()));
        assert!(templates.save_named("Mine Run", first.clone()));
        assert!(templates.save_named("mine run", next.clone()));
        assert_eq!(templates.named().get("mine run"), Some(&next));
        assert_eq!(templates.named().get("Mine Run"), Some(&first));
    }

    #[test]
    fn player_archive_does_not_expose_another_players_numbered_or_named_templates() {
        let alpha = player_key([1; 16]);
        let bravo = player_key([2; 16]);
        let mut first = PlayerTemplates::default();
        assert!(first.save_numbered(0, Settings::default()));
        assert!(first.save_named("Mining route", Settings::default()));
        let archive = BTreeMap::from([
            (alpha.clone(), first),
            (bravo.clone(), PlayerTemplates::default()),
        ]);
        let decoded: BTreeMap<String, PlayerTemplates> =
            serde_json::from_slice(&serde_json::to_vec(&archive).unwrap()).unwrap();
        assert_eq!(decoded[&alpha].numbered().len(), 1);
        assert!(decoded[&alpha].named().contains_key("Mining route"));
        assert!(decoded[&bravo].numbered().is_empty());
        assert!(decoded[&bravo].named().is_empty());
    }

    #[test]
    fn smaller_previews_do_not_modify_the_saved_source() {
        let mut source = Settings::default();
        source.memory.insert(90, vec![1]);
        source.no_sort.extend([0, 91]);
        source.display.slot = Some(91);
        source.display.rotation = 90;
        source.display.depth = 2;
        let preview = fit(source.clone(), 27);
        assert!(preview.memory.is_empty());
        assert_eq!(preview.no_sort.iter().copied().collect::<Vec<_>>(), [0]);
        assert_eq!(preview.display.slot, None);
        assert_eq!(preview.display.rotation, 0);
        assert_eq!(preview.display.depth, 0);
        assert_eq!(source.display.slot, Some(91));
        assert!(source.memory.contains_key(&90));
        assert_ne!(player_key([1; 16]), player_key([2; 16]));
    }
}

pub(super) const PAGE: u8 = 220;
pub(super) const OPEN: u64 = 7600;
const BACK: u64 = 7601;
const PREV: u64 = 7602;
const NEXT: u64 = 7603;
const APPLY: u64 = 7604;
const EXPORT: u64 = 7605;
const MAIN_CONTEXT: u64 = 7606;
const REMEMBER: u64 = 7607;
const LOAD: u64 = 7620;
const SAVE: u64 = 7680;
const NAMED_PER_PAGE: usize = 18;

static SEARCH_PREFS: std::sync::OnceLock<sophisticated_template_data::PlayerSearchPreferences> =
    std::sync::OnceLock::new();

pub(super) fn register(
    reg: &mut moddedmc_api::Registry<'_>,
) -> Result<(), moddedmc_api::RegistrationError> {
    SEARCH_PREFS
        .set(sophisticated_template_data::PlayerSearchPreferences::register(reg)?)
        .map_err(|_| moddedmc_api::RegistrationError::DuplicateId)
}

pub(super) fn remember_for(world: super::World<'_>, owner: [u8; 16]) -> bool {
    SEARCH_PREFS
        .get()
        .is_some_and(|prefs| prefs.enabled(world, owner))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PackChoice {
    generation: u64,
    index: usize,
}

#[derive(Clone, Copy)]
pub(super) enum View {
    List(usize),
    Export(usize),
    Preview {
        list: usize,
        index: usize,
        page: usize,
        pack: Option<PackChoice>,
    },
}

impl View {
    pub(super) fn is_personal_preview(self) -> bool {
        matches!(self, Self::Preview { pack: None, .. })
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Key {
    Number(usize),
    Name(String),
    Pack(PackChoice, String),
}

fn export_settings(bag: &super::Bag) -> Option<String> {
    use sophisticated_template_data::{
        DisplaySide, DisplaySlot, ItemDisplay, Memory, NoSort, Template, encode_settings_snbt,
    };
    let settings = fit(bag.settings.clone(), bag.items.len());
    let display = settings
        .display
        .slot
        .map(|index| DisplaySlot {
            index,
            rotation: settings.display.rotation,
            depth: settings.display.depth,
        })
        .into_iter()
        .collect();
    let template = Template {
        memory: Some(Memory::from_settings_samples(
            settings.ignore_components,
            settings.memory,
        )?),
        no_sort: Some(NoSort {
            slots: settings.no_sort.into_iter().collect(),
            color: settings.no_sort_color,
        }),
        item_display: Some(ItemDisplay {
            color: settings.display.color,
            slots: display,
            side: DisplaySide::Front,
        }),
    };
    encode_settings_snbt(&template, settings.search.context, &settings.search.phrase)
}

fn pack_settings(
    bag: &super::Bag,
    template: &sophisticated_template_data::Template,
) -> Option<Settings> {
    let mut setting = bag.settings.clone();
    if let Some(memory) = &template.memory {
        let stacks = super::HOST.get()?.stacks;
        setting.ignore_components = memory.ignore_components;
        setting.memory = memory
            .applicable(bag.items.len(), stacks, |slot| {
                bag.items.get(slot).cloned().flatten()
            })
            .map(|(slot, sample)| (slot, sample.raw.clone()))
            .collect();
    }
    if let Some(selection) = &template.no_sort {
        setting.no_sort_color = selection.color;
        setting.no_sort = selection
            .slots
            .iter()
            .copied()
            .filter(|&slot| slot < bag.items.len())
            .collect();
    }
    if let Some(display) = &template.item_display {
        // BackpackBlockEntityRenderer projects the first in-range slot
        // on its pouch anchor, regardless of the shared DisplaySide field.
        let slot = display
            .slots
            .iter()
            .find(|slot| slot.index < bag.items.len());
        setting.display = super::settings::Display {
            slot: slot.map(|slot| slot.index),
            rotation: slot.map_or(0, |slot| slot.rotation),
            depth: slot.map_or(0, |slot| slot.depth),
            color: display.color,
        };
    }
    Some(setting)
}

#[derive(Clone)]
pub(super) struct Screen {
    view: View,
    // Fixed control-to-key mapping for the menu the player actually sees.
    rows: Vec<Option<(Key, Settings)>>,
    next: bool,
    capacity: usize,
    main_context: sophisticated_template_data::MainSettingsContext,
    remember_search: Option<bool>,
}

impl Screen {
    pub(super) fn new(
        view: View,
        source: &PlayerTemplates,
        bag: &super::Bag,
        remember_search: Option<bool>,
    ) -> Option<Self> {
        let capacity = bag.items.len();
        let list = match view {
            View::List(n) | View::Export(n) | View::Preview { list: n, .. } => n,
        };
        let offset = list.saturating_mul(NAMED_PER_PAGE);
        let mut rows: Vec<_> = (0..NUMBERED_SLOTS)
            .map(|i| {
                source
                    .numbered()
                    .get(i)
                    .cloned()
                    .map(|s| (Key::Number(i), s))
            })
            .collect();
        let catalog = sophisticated_template_data::current();
        let public = catalog.iter().flat_map(|(generation, entries)| {
            entries.iter().enumerate().map(|(index, entry)| {
                Some((
                    Key::Pack(
                        PackChoice {
                            generation: *generation,
                            index,
                        },
                        entry.label.clone(),
                    ),
                    // A catalog row has no pending update until selected.
                    Settings::default(),
                ))
            })
        });
        rows.extend(
            source
                .named()
                .iter()
                .map(|(name, s)| Some((Key::Name(name.clone()), s.clone())))
                .chain(public)
                .skip(offset)
                .take(NAMED_PER_PAGE),
        );
        if let View::Preview { index, pack, .. } = view {
            if let Some(key) = pack {
                let (generation, entries) = catalog.as_ref()?;
                if key.generation != *generation || index >= NUMBERED_SLOTS + NAMED_PER_PAGE {
                    return None;
                }
                let entry = entries.get(key.index)?;
                rows.resize_with(rows.len().max(index + 1), || None);
                rows[index] = Some((
                    Key::Pack(key, entry.label.clone()),
                    pack_settings(bag, &entry.template)?,
                ));
            } else if matches!(rows.get(index), Some(Some((Key::Pack(..), _)))) {
                return None;
            }
        }
        let total = source.named().len() + catalog.as_ref().map_or(0, |(_, entries)| entries.len());
        Some(Self {
            view,
            rows,
            next: total.saturating_sub(offset) > NAMED_PER_PAGE,
            capacity,
            main_context: bag.settings.search.context,
            remember_search,
        })
    }

    fn selected(&self) -> Option<&(Key, Settings)> {
        let View::Preview { index, .. } = self.view else {
            return None;
        };
        self.rows.get(index)?.as_ref()
    }

    fn matches_previous_personal_choice(&self, previous: &Self) -> bool {
        let View::Preview {
            list,
            index,
            pack: None,
            ..
        } = self.view
        else {
            return false;
        };
        let prior = match previous.view {
            View::List(previous_list) if previous_list == list => {
                previous.rows.get(index).and_then(Option::as_ref)
            }
            View::Preview {
                list: previous_list,
                index: previous_index,
                pack: None,
                ..
            } if previous_list == list && previous_index == index => previous.selected(),
            _ => None,
        };
        let Some((key, _)) = self.selected() else {
            return false;
        };
        matches!(key, Key::Number(_) | Key::Name(_))
            && prior.is_some_and(|(previous_key, _)| previous_key == key)
    }

    pub(super) fn checked_personal_preview(
        view: View,
        source: &PlayerTemplates,
        bag: &super::Bag,
        remember_search: Option<bool>,
        context: super::Context,
    ) -> Option<Self> {
        let screen = Self::new(view, source, bag, remember_search)?;
        let views = super::ACTIVE.lock().ok()?;
        let previous = views.get(&context.root().0)?;
        if previous.context != context {
            return None;
        }
        screen
            .matches_previous_personal_choice(previous.templates.as_ref()?)
            .then_some(screen)
    }

    pub(super) fn title(&self) -> String {
        match self.selected().map(|(key, _)| key) {
            Some(Key::Number(n)) => format!("Preview template {}", n + 1),
            Some(Key::Name(name)) => format!("Preview: {name}"),
            Some(Key::Pack(_, name)) => sophisticated_template_data::preview_title(name),
            None if matches!(self.view, View::Export(_)) => "Export Backpack settings".into(),
            None => "Personal settings templates".into(),
        }
    }

    pub(super) fn allows_name(&self) -> bool {
        matches!(self.view, View::List(_) | View::Export(_))
    }

    pub(super) fn preview_mask(&self) -> Option<u64> {
        let View::Preview { page, .. } = self.view else {
            return None;
        };
        let count = self
            .capacity
            .saturating_sub(page.saturating_mul(super::PAGE_SIZE))
            .min(super::PAGE_SIZE);
        (count != 0).then_some((1_u64 << count) - 1)
    }

    pub(super) fn draw(
        &self,
        cargo: &[super::Stack],
        stacks: &mut [super::Stack],
        controls: &mut Vec<super::Control>,
        can_export: bool,
    ) {
        use super::processing::icon;
        use sophisticated_template_data::{SlotImage, no_sort_sample};
        let capacity = cargo.len();
        let mut control = |slot: usize, tag, item, label: &str| {
            stacks[slot] = icon(item, label);
            controls.push(super::Control {
                slot: slot as u8,
                tag,
            });
        };
        match self.view {
            View::List(page) => {
                control(45, BACK, "minecraft:arrow", "Back to backpack settings");
                if page != 0 {
                    control(46, PREV, "minecraft:arrow", "Previous named templates");
                }
                if self.next {
                    control(47, NEXT, "minecraft:arrow", "Next named templates");
                }
                for i in 0..NUMBERED_SLOTS {
                    if self.rows[i].is_some() {
                        control(
                            9 + i,
                            LOAD + i as u64,
                            "minecraft:enchanted_book",
                            &format!("Preview template {}", i + 1),
                        );
                    }
                    if i == 0 || self.rows[i - 1].is_some() {
                        control(
                            18 + i,
                            SAVE + i as u64,
                            "minecraft:writable_book",
                            &format!("Save to template {}", i + 1),
                        );
                    }
                }
                for (i, row) in self.rows.iter().enumerate().skip(NUMBERED_SLOTS) {
                    match row {
                        Some((Key::Name(name), _)) => {
                            control(18 + i, LOAD + i as u64, "minecraft:book", name)
                        }
                        Some((Key::Pack(_, name), _)) => control(
                            18 + i,
                            LOAD + i as u64,
                            "minecraft:enchanted_book",
                            &format!("Datapack: {name}"),
                        ),
                        _ => (),
                    }
                }
                if can_export {
                    control(
                        50,
                        EXPORT,
                        "minecraft:writable_book",
                        "Export current settings to the world's datapack",
                    );
                }
                control(
                    48,
                    MAIN_CONTEXT,
                    "minecraft:compass",
                    self.main_context.label(),
                );
                if let Some(remember_search) = self.remember_search {
                    control(
                        51,
                        REMEMBER,
                        sophisticated_template_data::SearchSettings::remember_icon(remember_search),
                        sophisticated_template_data::SearchSettings::remember_label(
                            remember_search,
                        ),
                    );
                }
                control(
                    49,
                    BACK,
                    "minecraft:name_tag",
                    "Type a name above to save these settings",
                );
                // The help icon has no action.
                controls.pop();
            }
            View::Export(_) => {
                control(45, BACK, "minecraft:arrow", "Back to personal templates");
                stacks[49] = icon(
                    "minecraft:name_tag",
                    "Type a filename to export these settings",
                );
            }
            View::Preview { page, .. } => {
                control(45, BACK, "minecraft:arrow", "Back to personal templates");
                if page != 0 {
                    control(46, PREV, "minecraft:arrow", "Previous preview page");
                }
                if (page + 1).saturating_mul(super::PAGE_SIZE) < capacity {
                    control(47, NEXT, "minecraft:arrow", "Next preview page");
                }
                if let Some((_, settings)) = self.selected() {
                    control(
                        49,
                        APPLY,
                        "minecraft:lime_dye",
                        "Apply these settings (does not move items)",
                    );
                    let start = page.saturating_mul(super::PAGE_SIZE);
                    for (i, cargo_stack) in
                        cargo.iter().enumerate().skip(start).take(super::PAGE_SIZE)
                    {
                        let slot = i - start;
                        let color = settings
                            .no_sort
                            .contains(&i)
                            .then_some(settings.no_sort_color);
                        let item = settings
                            .memory
                            .get(&i)
                            .or_else(|| color.and(cargo_stack.as_ref()));
                        let item = if let Some(item) = item {
                            no_sort_sample(item, color, SlotImage::Item)
                        } else if settings.display.slot == Some(i) {
                            super::marker("minecraft:item_frame")
                                .and_then(|raw| no_sort_sample(&raw, color, SlotImage::Item))
                        } else if let Some(color) = color {
                            super::marker(&format!("minecraft:{}_stained_glass_pane", color.name()))
                                .and_then(|raw| no_sort_sample(&raw, Some(color), SlotImage::Empty))
                        } else {
                            super::marker("minecraft:gray_stained_glass_pane")
                        };
                        stacks[slot] = item;
                    }
                }
            }
        }
    }
}

pub(super) fn navigate(world: super::World<'_>, ctx: super::Context, view: View) {
    super::queue(
        world,
        ctx.owner,
        super::OpenRequest::From {
            context: ctx,
            destination: super::Destination::Templates(view),
        },
    );
}

fn active_screen(ctx: super::Context) -> Option<Screen> {
    let views = super::ACTIVE.lock().ok()?;
    let active = views.get(&ctx.root().0)?;
    (active.context == ctx)
        .then(|| active.templates.clone())
        .flatten()
}

enum Edit<'a> {
    Number(usize),
    Name(&'a str),
    Apply(&'a Key, &'a Settings),
    ToggleMainContext,
    ToggleRememberSearch,
}

fn edit(world: super::World<'_>, ctx: super::Context, edit: Edit<'_>) -> Option<()> {
    let _lock = super::STORE_LOCK.lock().ok()?;
    let expected = {
        let views = super::ACTIVE.lock().ok()?;
        let active = views.get(&ctx.root().0)?;
        (active.context == ctx).then_some(active.bag.as_ref()?.settings.clone())?
    };
    let mut store = super::read(world)?;
    if !store.valid_context(ctx)
        || ctx.placed.is_some_and(|cell| {
            !super::placed_transfer::live_session(world, &store, ctx.root().0, ctx.root().1, cell)
        })
    {
        return None;
    }
    let id = store.canonical(ctx.bag);
    let bag = store.bags.get_mut(&id)?;
    if bag.settings != expected {
        return None;
    }
    let player = player_key(ctx.owner.uuid);
    match edit {
        Edit::Number(n) => {
            if !store
                .templates
                .entry(player)
                .or_default()
                .save_numbered(n, expected)
            {
                return None;
            }
        }
        Edit::Name(name) => {
            if !store
                .templates
                .entry(player)
                .or_default()
                .save_named(name, expected)
            {
                return None;
            }
        }
        Edit::ToggleMainContext => {
            bag.settings.search.context = bag.settings.search.context.toggled();
        }
        Edit::ToggleRememberSearch => {
            use sophisticated_template_data::MainSettingsContext;
            let search = &mut bag.settings.search;
            match search.context {
                MainSettingsContext::Player => {
                    return SEARCH_PREFS.get()?.toggle(world, ctx.owner.uuid);
                }
                MainSettingsContext::Container => {
                    search.forget_in_container = !search.forget_in_container;
                }
            }
        }
        Edit::Apply(key, settings) => {
            let current = match key {
                Key::Number(n) => store.templates.get(&player)?.numbered().get(*n)?.clone(),
                Key::Name(name) => store.templates.get(&player)?.named().get(name)?.clone(),
                Key::Pack(key, _) => {
                    let selected = sophisticated_template_data::get(key.generation, key.index)?;
                    pack_settings(bag, &selected)?
                }
            };
            if *settings != current {
                return None;
            }
            // Core overwrites the slot setting categories only, not the
            // wrapper's Main Settings or its separate search phrase.
            let search = bag.settings.search.clone();
            bag.settings = if matches!(key, Key::Pack(..)) {
                current
            } else {
                fit(current, bag.items.len())
            };
            bag.settings.search = search;
        }
    }
    super::write(world, &store).then_some(())
}

fn current_export(world: super::World<'_>, ctx: super::Context) -> Option<String> {
    if ctx.guest_holder.is_some() {
        return None;
    }
    let _lock = super::STORE_LOCK.lock().ok()?;
    let expected = {
        let views = super::ACTIVE.lock().ok()?;
        let active = views.get(&ctx.root().0)?;
        (active.context == ctx).then_some(active.bag.as_ref()?.settings.clone())?
    };
    let store = super::read(world)?;
    if !store.valid_context(ctx)
        || ctx.placed.is_some_and(|cell| {
            !super::placed_transfer::live_session(world, &store, ctx.root().0, ctx.root().1, cell)
        })
    {
        return None;
    }
    let bag = store.bags.get(&store.canonical(ctx.bag))?;
    (bag.settings == expected).then_some(())?;
    export_settings(bag)
}

pub(super) fn action(event: &super::Action<'_>, ctx: super::Context) {
    let Some(screen) = active_screen(ctx) else {
        return;
    };
    let world = event.world;
    match (screen.view, event.tag) {
        (View::List(_), BACK) => super::queue(
            world,
            ctx.owner,
            super::OpenRequest::From {
                context: ctx,
                destination: super::Destination::Page(super::MEMORY_PAGE),
            },
        ),
        (View::List(page), PREV) if page > 0 => navigate(world, ctx, View::List(page - 1)),
        (View::List(page), NEXT) if screen.next => navigate(world, ctx, View::List(page + 1)),
        (View::List(list), tag)
            if (LOAD..LOAD + (NAMED_PER_PAGE + NUMBERED_SLOTS) as u64).contains(&tag) =>
        {
            let index = (tag - LOAD) as usize;
            if let Some(Some((key, _))) = screen.rows.get(index) {
                let pack = match key {
                    Key::Pack(selection, _) => Some(*selection),
                    _ => None,
                };
                navigate(
                    world,
                    ctx,
                    View::Preview {
                        list,
                        index,
                        page: 0,
                        pack,
                    },
                );
            }
        }
        (View::List(list), tag) if (SAVE..SAVE + NUMBERED_SLOTS as u64).contains(&tag) => {
            if edit(world, ctx, Edit::Number((tag - SAVE) as usize)).is_some() {
                navigate(world, ctx, View::List(list));
            }
        }
        (View::List(list), MAIN_CONTEXT) if ctx.guest_holder.is_none() => {
            if edit(world, ctx, Edit::ToggleMainContext).is_some() {
                navigate(world, ctx, View::List(list));
            }
        }
        (View::List(list), REMEMBER) if ctx.guest_holder.is_none() => {
            if edit(world, ctx, Edit::ToggleRememberSearch).is_some() {
                navigate(world, ctx, View::List(list));
            }
        }
        (View::List(list), EXPORT)
            if ctx.guest_holder.is_none() && sophisticated_template_data::supports_export() =>
        {
            navigate(world, ctx, View::Export(list));
        }
        (View::Export(list), BACK) => navigate(world, ctx, View::List(list)),
        (View::Preview { list, .. }, BACK) => navigate(world, ctx, View::List(list)),
        (
            View::Preview {
                list,
                index,
                page,
                pack,
            },
            PREV,
        ) if page > 0 => {
            navigate(
                world,
                ctx,
                View::Preview {
                    list,
                    index,
                    page: page - 1,
                    pack,
                },
            );
        }
        (
            View::Preview {
                list,
                index,
                page,
                pack,
            },
            NEXT,
        ) if (page + 1) * super::PAGE_SIZE < screen.capacity => {
            navigate(
                world,
                ctx,
                View::Preview {
                    list,
                    index,
                    page: page + 1,
                    pack,
                },
            );
        }
        (View::Preview { .. }, APPLY) => {
            if let Some((key, settings)) = screen.selected()
                && edit(world, ctx, Edit::Apply(key, settings)).is_some()
            {
                super::queue(
                    world,
                    ctx.owner,
                    super::OpenRequest::From {
                        context: ctx,
                        destination: super::Destination::Page(super::MEMORY_PAGE),
                    },
                );
            }
        }
        _ => {}
    }
}

pub(super) fn save_named_from_screen(world: super::World<'_>, ctx: super::Context, name: &str) {
    let Some(screen) = active_screen(ctx) else {
        return;
    };
    let Some(host) = super::HOST.get() else {
        return;
    };
    host.entities
        .with_entity(world, ctx.owner.entity, |entity| {
            if !ctx.owner.matches(entity) || !super::authorized_context(world, entity, ctx) {
                return;
            }
            match screen.view {
                View::List(list) if edit(world, ctx, Edit::Name(name)).is_some() => {
                    navigate(world, ctx, View::List(list));
                }
                View::Export(list) if ctx.guest_holder.is_none() => {
                    let Some(player) = entity.as_player() else {
                        return;
                    };
                    let published = current_export(world, ctx).is_some_and(|source| {
                        sophisticated_template_data::publish(world, &player, name, &source)
                    });
                    if published {
                        player.action_bar("Exported Backpack settings to this world's datapack.");
                        navigate(world, ctx, View::List(list));
                    } else {
                        player.action_bar("Couldn't export these Backpack settings.");
                    }
                }
                _ => {}
            }
        });
}
