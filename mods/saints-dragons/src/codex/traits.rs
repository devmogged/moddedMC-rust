//! DragonbloomItem, DragonTraitComponent and DragonTraitReroll (1.0.0c).
//! Keep rolled slots independent of removable Codex entries. A binder preserves
//! the dragon UUID, and a paid change journals the slots and flower together.
mod effects;
pub(crate) use effects::bonuses;

use super::{SessionEntries, button, store_session};
use crate::{ENTITIES, MOBS, ai, appearance::Appearance, taming};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Menu, RegistrationError, Registry,
    content::World,
    entities::{ENTITY_ALIVE, Entity, EntityBody},
    interaction::UseResult,
    player_transactions::{
        self, ArchiveEdit, ArchiveTransfers, EquippedArchiveTransactions, SlotEdit,
    },
    saved_data::{self, CheckedSavedData, Key},
};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

pub(crate) const FLOWER: &str = "saintsdragons:dragonbloom";
const UNAVAILABLE: &str = "This dragon is unavailable.";
const MISSING: &str = "You need another Dragonbloom.";
const STALE: &str = "Trait changed. Click Reroll to refresh.";
const LOCKED: &str = "This variant trait is locked.";
const INVALID: &str = "Select an occupied trait slot.";
const EMPTY: &str = "No compatible replacements are available.";
type Id = [u8; 16];
type Result<T> = std::result::Result<T, &'static str>;

struct Host {
    archive: ArchiveTransfers,
    write: CheckedSavedData,
    pay: EquippedArchiveTransactions,
}

static HOST: OnceLock<Host> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();

pub(super) fn require() -> std::result::Result<(), InterfaceUnavailable> {
    let _ = HOST.set(Host {
        archive: player_transactions::require_archive_transfers()?,
        write: saved_data::require_checked()?,
        pay: player_transactions::require_equipped_archive_transactions()?,
    });
    Ok(())
}

pub(super) fn register(
    saves: saved_data::SavedData,
    reg: &mut Registry<'_>,
) -> std::result::Result<(), RegistrationError> {
    KEY.set(saves.register(reg, "dragon_traits")?)
        .map_err(|_| RegistrationError::DuplicateId)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Family {
    Ferocity,
    Fortitude,
    Ironhide,
    Predator,
    Ravager,
    Renewal,
    Resonance,
    Sanguine,
    Sentinel,
    Tenacious,
}

use Family::*;

const FAMILIES: [Family; 10] = [
    Ferocity, Fortitude, Ironhide, Predator, Ravager, Renewal, Resonance, Sanguine, Sentinel,
    Tenacious,
];

impl Family {
    fn stackable(self) -> bool {
        matches!(
            self,
            Ferocity | Ironhide | Predator | Ravager | Resonance | Sentinel
        )
    }

    fn max_tier(self) -> u8 {
        if self == Tenacious { 3 } else { 5 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Trait {
    family: Family,
    tier: u8,
}

impl Trait {
    fn label(self) -> String {
        format!(
            "{:?} {}",
            self.family,
            ["I", "II", "III", "IV", "V"][usize::from(self.tier) - 1]
        )
    }
}

#[derive(Clone, Copy)]
struct Profile {
    ancient: bool,
    elemental: bool,
}

impl Profile {
    fn new(species: &str, variant: &str) -> Self {
        Self {
            ancient: species == "ignivorus" && variant == "saintsdragons:ivory",
            elemental: matches!(
                species,
                "atroxiia" | "cindervane" | "hakuguma" | "ignivorus" | "raevyx" | "volitans"
            ),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Slots {
    dragon: Id,
    rolled: Vec<Trait>,
}

impl Slots {
    fn tier_sum(&self, family: Family) -> f64 {
        self.rolled
            .iter()
            .filter(|t| t.family == family)
            .map(|t| f64::from(t.tier))
            .sum()
    }

    /// DragonEntity.refreshTraitAttributes. Same-family percentages stack
    /// additively. Keep equipment and configured bases separate from the roll.
    fn refresh(&self, mob: Entity<'_>, profile: Profile) {
        use moddedmc_api::mobs::AttributeOperation::{AddMultipliedBase, AddValue};
        let (Some(api), Some(mobs), Some(health)) = (
            crate::ATTRIBUTE_MODIFIERS.get(),
            MOBS.get(),
            crate::MOB_HEALTH.get(),
        ) else {
            return;
        };
        let before = mobs.health(mob);
        let health_bonus =
            (1.0 + 0.05 * self.tier_sum(Sentinel)) * if profile.ancient { 5.0 } else { 1.0 } - 1.0;
        let armor_override = if profile.ancient && !crate::eggs::is_juvenile(mob) {
            crate::MOB_LIFECYCLE
                .get()
                .and_then(|l| l.attribute_base(mob, "minecraft:armor"))
                .map_or(0.0, |base| 6.0 - base)
        } else {
            0.0
        };
        for (attribute, id, amount, op) in [
            (
                "minecraft:max_health",
                "saintsdragons:trait_health",
                health_bonus,
                AddMultipliedBase,
            ),
            (
                "minecraft:armor",
                "saintsdragons:trait_armor",
                armor_override + 5.0 * self.tier_sum(Ironhide),
                AddValue,
            ),
            (
                "minecraft:armor_toughness",
                "saintsdragons:trait_toughness",
                5.0 * self.tier_sum(Fortitude),
                AddValue,
            ),
        ] {
            if amount == 0.0 {
                api.remove(mob, attribute, id);
            } else {
                api.set(mob, attribute, id, amount, op, true);
            }
        }
        if let (Some((hp, old)), Some((_, new))) = (before, mobs.health(mob))
            && old > 0.0
            && old != new
        {
            health.set(mob, (hp / old) * new);
        }
    }

    fn families(&self, profile: Profile, current: Option<Trait>) -> Vec<Family> {
        FAMILIES
            .into_iter()
            .filter(|&family| {
                (profile.elemental || family != Resonance)
                    && current
                        .is_none_or(|old| old.family != family && old.tier <= family.max_tier())
                    && (family.stackable() || !self.rolled.iter().any(|t| t.family == family))
            })
            .collect()
    }

    fn initialize(&mut self, profile: Profile, mut draw: impl FnMut(u64) -> u64) -> Result<()> {
        if self
            .rolled
            .iter()
            .any(|t| !(1..=t.family.max_tier()).contains(&t.tier))
        {
            return Err("This trait cannot be rerolled.");
        }
        let count = 3 - usize::from(profile.ancient);
        self.rolled.truncate(count);
        while self.rolled.len() < count {
            let families = self.families(profile, None);
            let family = families[draw(families.len() as u64) as usize];
            let tier = match draw(1000) {
                0..650 => 1,
                650..900 => 2,
                900..980 => 3,
                980..998 => 4,
                _ => 5,
            };
            self.rolled.push(Trait {
                family,
                tier: tier.min(family.max_tier()),
            });
        }
        Ok(())
    }

    fn options(&self, profile: Profile, slot: usize) -> Result<(usize, Trait, Vec<Family>)> {
        if !(1..=3).contains(&slot) {
            return Err(INVALID);
        }
        if profile.ancient && slot == 1 {
            return Err(LOCKED);
        }
        let index = slot - 1 - usize::from(profile.ancient);
        let current = *self.rolled.get(index).ok_or(INVALID)?;
        let families = self.families(profile, Some(current));
        if families.is_empty() {
            return Err(EMPTY);
        }
        Ok((index, current, families))
    }

    fn reroll(
        &mut self,
        profile: Profile,
        slot: usize,
        expected: Trait,
        mut draw: impl FnMut(u64) -> u64,
    ) -> Result<Trait> {
        let (index, current, families) = self.options(profile, slot)?;
        if current != expected {
            return Err(STALE);
        }
        let family = families[draw(families.len() as u64) as usize];
        let tier = match draw(100) {
            0..40 => 1,
            40..70 => 2,
            70..90 => 3,
            90..98 => 4,
            _ => 5,
        };
        let next = Trait {
            family,
            tier: tier.max(current.tier).min(family.max_tier()),
        };
        self.rolled[index] = next;
        Ok(next)
    }
}

struct Archive {
    key: Key,
    before: Option<Vec<u8>>,
    entries: Vec<Slots>,
}

impl Archive {
    fn read(world: World<'_>) -> Result<Self> {
        let key = *KEY.get().ok_or(UNAVAILABLE)?;
        let before = HOST
            .get()
            .ok_or(UNAVAILABLE)?
            .archive
            .read(world, key)
            .ok_or(UNAVAILABLE)?;
        let entries = match &before {
            Some(bytes) => serde_json::from_slice(bytes).map_err(|_| UNAVAILABLE)?,
            None => Vec::new(),
        };
        Ok(Self {
            key,
            before,
            entries,
        })
    }

    fn save(&self, world: World<'_>) -> Result<()> {
        let replacement = serde_json::to_vec(&self.entries).map_err(|_| UNAVAILABLE)?;
        if !HOST.get().ok_or(UNAVAILABLE)?.write.write(
            world,
            moddedmc_api::block_output::ArchiveEdit {
                key: self.key,
                expected: self.before.as_deref(),
                replacement: &replacement,
            },
        ) {
            return Err(STALE);
        }
        effects::invalidate();
        Ok(())
    }
}

pub(crate) fn forget(world: World<'_>, dragon: Id) {
    if let Ok(mut archive) = Archive::read(world)
        && let Some(i) = archive.entries.iter().position(|s| s.dragon == dragon)
    {
        archive.entries.swap_remove(i);
        let _ = archive.save(world);
    }
}

fn in_reach(eye: [f64; 3], body: EntityBody) -> bool {
    eye.into_iter()
        .enumerate()
        .map(|(i, p)| (p - p.clamp(body.min[i], body.max[i])).powi(2))
        .sum::<f64>()
        <= 64.0
}

fn find(player: Entity<'_>, id: &str) -> Option<u32> {
    (0..=40).find(|&slot| player.player_inventory_item(slot).as_deref() == Some(id))
}

fn validate(player: Entity<'_>, dragon: Entity<'_>) -> Result<u32> {
    let mobs = MOBS.get().ok_or(UNAVAILABLE)?;
    if player.flags() & ENTITY_ALIVE == 0 || !matches!(mobs.game_mode(player), Some(0..=2)) {
        return Err("You cannot reroll right now.");
    }
    if dragon.flags() & ENTITY_ALIVE == 0 || mobs.health(dragon).is_none_or(|(hp, _)| hp <= 0.0) {
        return Err(UNAVAILABLE);
    }
    if !taming::is_owner(dragon, player) {
        return Err("You must own this dragon.");
    }
    let mut eye = player.view().ok_or(UNAVAILABLE)?.position;
    eye[1] += player.eye_height().ok_or(UNAVAILABLE)?;
    if !in_reach(eye, dragon.body().ok_or(UNAVAILABLE)?) {
        return Err("Move closer to your dragon.");
    }
    find(player, super::ID).ok_or("Carry a Draconic Codex to reroll.")
}

fn shrink(bytes: &[u8]) -> Option<Vec<u8>> {
    let Value::Compound(mut stack) = fastnbt::from_bytes(bytes).ok()? else {
        return None;
    };
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == FLOWER) {
        return None;
    }
    match stack.get_mut("count") {
        None | Some(Value::Int(1)) => Some(Vec::new()),
        Some(Value::Int(count)) if *count > 1 => {
            *count -= 1;
            fastnbt::to_bytes(&stack).ok()
        }
        _ => None,
    }
}

fn pay(
    world: World<'_>,
    player: Entity<'_>,
    codex: u32,
    flower: u32,
    archive: &Archive,
) -> Result<()> {
    let book = player.player_inventory_stack(codex).ok_or(STALE)?;
    let before = player.player_inventory_stack(flower).ok_or(MISSING)?;
    let after = shrink(&before).ok_or(MISSING)?;
    if !matches!(fastnbt::from_bytes::<Value>(&book), Ok(Value::Compound(stack)) if matches!(stack.get("id"), Some(Value::String(id)) if id == super::ID))
    {
        return Err(STALE);
    }
    let replacement = serde_json::to_vec(&archive.entries).map_err(|_| UNAVAILABLE)?;
    let slots = [
        SlotEdit {
            slot: codex,
            expected: &book,
            replacement: &book,
        },
        SlotEdit {
            slot: flower,
            expected: &before,
            replacement: &after,
        },
    ];
    let committed = HOST.get().ok_or(UNAVAILABLE)?.pay.compare(
        world,
        player,
        ArchiveEdit {
            key: archive.key,
            expected: archive.before.as_deref(),
            replacement: &replacement,
            slots: &slots,
            selected: None,
            selected_after: None,
            cursor: None,
            item: None,
        },
    );
    committed.then_some(()).ok_or(STALE)?;
    effects::invalidate();
    Ok(())
}

pub(super) struct Session {
    dragon: Id,
    preview: Option<(usize, Trait)>,
}

pub(super) fn click(
    world: World<'_>,
    player: Entity<'_>,
    session: Session,
    operation: &str,
    slot: usize,
) {
    let request = match (operation, session.preview) {
        ("traits", _) => Request::Open,
        ("preview", None) => Request::Preview(slot),
        ("roll", Some((selected, expected))) if slot == selected => Request::Roll(slot, expected),
        _ => return,
    };
    visit(world, player, session.dragon, request);
}

pub(super) fn open(world: World<'_>, player: Entity<'_>, dragon: Id) {
    visit(world, player, dragon, Request::Open);
}

fn visit(world: World<'_>, player: Entity<'_>, dragon: Id, request: Request) {
    let result = ENTITIES
        .get()
        .and_then(|entities| {
            entities.with_entity_uuid(world, dragon, |level, mob| {
                if level.dimension_id() != world.dimension_id() {
                    return Err(UNAVAILABLE);
                }
                interact(world, player, mob, request)
            })
        })
        .unwrap_or(Err(UNAVAILABLE));
    feedback(player, result);
}

fn feedback(player: Entity<'_>, result: Result<()>) {
    if let Err(message) = result
        && let Some(mobs) = MOBS.get()
    {
        mobs.message(player, message, true);
    }
}

pub(crate) fn use_on_mob(world: World<'_>, player: Entity<'_>, dragon: Entity<'_>) -> UseResult {
    feedback(player, interact(world, player, dragon, Request::Open));
    UseResult::Success
}

/// DragonEntity.playEatingFeedback triggers the interaction clip and moving
/// sound without the ordinary feeding handler's food particles.
fn trait_eat(world: World<'_>, dragon: Entity<'_>, species: &str) {
    if species == "nulljaw" {
        crate::audio::nulljaw_eat(world, dragon);
        return;
    }
    crate::visuals::interaction_eat(world, dragon, species);
    crate::audio::eat_sound(world, dragon, Some(species));
}

enum Request {
    Open,
    Preview(usize),
    Roll(usize, Trait),
}

fn interact(world: World<'_>, player: Entity<'_>, mob: Entity<'_>, request: Request) -> Result<()> {
    let codex = validate(player, mob)?;
    let mobs = MOBS.get().ok_or(UNAVAILABLE)?;
    let owner = mobs.uuid(player).ok_or(UNAVAILABLE)?;
    let dragon = mobs.uuid(mob).ok_or(UNAVAILABLE)?;
    let viewer = player.as_player().ok_or(UNAVAILABLE)?;
    let species = mobs
        .kind(mob)
        .filter(|kind| crate::spawns::DRAGONS.contains(kind))
        .and_then(|kind| kind.strip_prefix("saintsdragons:"))
        .ok_or(UNAVAILABLE)?;
    let profile = Profile::new(species, &Appearance::load(mob).variant_id(species));
    let mut archive = Archive::read(world)?;
    let index = archive
        .entries
        .iter()
        .position(|s| s.dragon == dragon)
        .unwrap_or_else(|| {
            archive.entries.push(Slots {
                dragon,
                rolled: Vec::new(),
            });
            archive.entries.len() - 1
        });
    let slots = &mut archive.entries[index];
    let previous = slots.rolled.len();
    slots.initialize(profile, ai::random)?;
    if previous != slots.rolled.len() {
        if matches!(request, Request::Roll(..)) {
            return Err(STALE);
        }
        archive.save(world)?;
        archive.entries[index].refresh(mob, profile);
    }
    let mut body = String::new();
    match request {
        Request::Preview(slot) => {
            let (_, current, choices) = archive.entries[index].options(profile, slot)?;
            let preview = Some((slot, current));
            let nonce = store_session(owner, SessionEntries::Traits(Session { dragon, preview }));
            let choices = choices
                .iter()
                .map(|f| format!("{f:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            let mut buttons = Vec::new();
            body = format!(
                "Slot {slot}: {}\nPossible replacements: {choices}\nCost: 1 Dragonbloom",
                current.label()
            );
            if find(player, FLOWER).is_some() {
                buttons.push(button("Reroll".into(), nonce, "roll", slot));
            } else {
                body.push_str(&format!("\n{MISSING}"));
            }
            buttons.push(button("Back".into(), nonce, "traits", 0));
            viewer.show_menu(&Menu {
                title: "Trait Reroll".into(),
                body,
                buttons,
            });
            return Ok(());
        }
        Request::Roll(slot, expected) => {
            let flower = find(player, FLOWER).ok_or(MISSING)?;
            let next = archive.entries[index].reroll(profile, slot, expected, ai::random)?;
            pay(world, player, codex, flower, &archive)?;
            archive.entries[index].refresh(mob, profile);
            trait_eat(world, mob, species);
            super::remember(world, mob, None);
            body = format!(
                "Slot {slot} changed from {} to {}.\n",
                expected.label(),
                next.label()
            );
        }
        // On direct interaction the host has already identified the staged flower.
        Request::Open => {}
    }
    let nonce = store_session(
        owner,
        SessionEntries::Traits(Session {
            dragon,
            preview: None,
        }),
    );
    let mut buttons = Vec::new();
    if profile.ancient {
        body.push_str("1. Ancient (locked)\n");
    }
    for (i, t) in archive.entries[index].rolled.iter().enumerate() {
        let slot = i + 1 + usize::from(profile.ancient);
        let label = format!("{slot}. {}", t.label());
        body.push_str(&format!("{label}\n"));
        buttons.push(button(label, nonce, "preview", slot));
    }
    buttons.push(button("Done".into(), nonce, "done", 0));
    viewer.show_menu(&Menu {
        title: "Dragon Traits".into(),
        body,
        buttons,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots() -> Slots {
        Slots {
            dragon: [42; 16],
            rolled: vec![
                Trait {
                    family: Sentinel,
                    tier: 2,
                },
                Trait {
                    family: Renewal,
                    tier: 4,
                },
                Trait {
                    family: Ironhide,
                    tier: 1,
                },
            ],
        }
    }

    #[test]
    fn release_family_rules_and_ancient_slot() {
        let mut slots = slots();
        let ground = Profile::new("stegonaut", "saintsdragons:default");
        let (_, _, choices) = slots.options(ground, 1).unwrap();
        assert_eq!(
            choices,
            [
                Ferocity, Fortitude, Ironhide, Predator, Ravager, Sanguine, Tenacious
            ]
        );
        let fire = Profile::new("cindervane", "saintsdragons:default");
        let (_, _, choices) = slots.options(fire, 2).unwrap();
        assert!(choices.contains(&Resonance));
        assert!(choices.contains(&Sentinel));
        assert!(!choices.contains(&Tenacious));
        let ivory = Profile::new("ignivorus", "saintsdragons:ivory");
        slots.initialize(ivory, |_| unreachable!()).unwrap();
        assert_eq!(slots.options(ivory, 1), Err(LOCKED));
        assert_eq!(slots.options(ivory, 2).unwrap().0, 0);
        assert_eq!(slots.options(ivory, 3).unwrap().0, 1);
        assert_eq!(slots.options(ivory, 0), Err(INVALID));
        assert_eq!(slots.options(ivory, 4), Err(INVALID));
        assert_eq!(slots.rolled.len(), 2);
    }

    #[test]
    fn attribute_tiers_stack_and_leave_when_replaced() {
        let mut s = slots();
        s.rolled[2] = Trait {
            family: Sentinel,
            tier: 4,
        };
        assert_eq!(s.tier_sum(Sentinel), 6.0);
        let current = s.rolled[0];
        s.reroll(
            Profile::new("cindervane", "saintsdragons:default"),
            1,
            current,
            |_| 0,
        )
        .unwrap();
        assert_eq!(s.tier_sum(Sentinel), 4.0);
        assert_eq!(s.tier_sum(Ironhide), 0.0);
    }

    #[test]
    fn initial_roll_weights_and_nonstackable_exclusion() {
        let ground = Profile::new("nulljaw", "saintsdragons:default");
        let mut counts = [0; 5];
        for draw in 0..1000 {
            let mut s = Slots {
                dragon: [0; 16],
                rolled: vec![],
            };
            s.initialize(ground, |n| if n == 1000 { draw } else { 1 })
                .unwrap();
            assert_eq!(s.rolled[0].family, Fortitude);
            assert_eq!(s.rolled[1].family, Ironhide);
            assert_eq!(s.rolled[2].family, Ironhide);
            counts[usize::from(s.rolled[0].tier) - 1] += 1;
        }
        assert_eq!(counts, [650, 250, 80, 18, 2]);
    }

    #[test]
    fn rerolls_use_distinct_weights_without_downgrading_or_exceeding_family_cap() {
        let profile = Profile::new("raevyx", "saintsdragons:default");
        for (slot, last, expected) in [
            (3, false, [40, 30, 20, 8, 2]),
            (1, true, [0, 70, 30, 0, 0]),
            (2, false, [0, 0, 0, 98, 2]),
        ] {
            let mut counts = [0; 5];
            for draw in 0..100 {
                let mut s = slots();
                let old = s.rolled[slot - 1];
                let new = s
                    .reroll(profile, slot, old, |n| {
                        if n == 100 {
                            draw
                        } else if last {
                            n - 1
                        } else {
                            0
                        }
                    })
                    .unwrap();
                if last {
                    assert_eq!(new.family, Tenacious);
                }
                assert_ne!(old.family, new.family);
                counts[usize::from(new.tier) - 1] += 1;
            }
            assert_eq!(counts, expected);
        }
    }

    #[test]
    fn only_selected_slot_changes_and_survives_reload_and_stale_request() {
        let mut s = slots();
        let before = s.rolled.clone();
        let profile = Profile::new("volitans", "saintsdragons:default");
        let next = s.reroll(profile, 2, before[1], |_| 0).unwrap();
        let bytes = serde_json::to_vec(&[s]).unwrap();
        let mut restored: Vec<Slots> = serde_json::from_slice(&bytes).unwrap();
        let s = &mut restored[0];
        s.initialize(profile, |_| unreachable!()).unwrap();
        assert_eq!(s.dragon, [42; 16]);
        assert_eq!(
            s.reroll(profile, 2, before[1], |_| unreachable!()),
            Err(STALE)
        );
        assert_eq!(s.rolled, [before[0], next, before[2]]);
    }

    #[test]
    fn one_flower_only_preserving_components_and_rejecting_raw_blooms() {
        let stack = |item: &str, count| {
            fastnbt::to_bytes(&std::collections::BTreeMap::from([
                ("id", Value::String(item.into())),
                ("count", Value::Int(count)),
                (
                    "components",
                    Value::Compound(std::collections::HashMap::from([(
                        "minecraft:custom_name".into(),
                        Value::String("lot 17".into()),
                    )])),
                ),
            ]))
            .unwrap()
        };
        assert!(shrink(&stack("saintsdragons:raw_dragonbloom", 2)).is_none());
        assert!(shrink(&stack(FLOWER, 0)).is_none());
        assert_eq!(shrink(&stack(FLOWER, 1)), Some(vec![]));
        let actual: Value = fastnbt::from_bytes(&shrink(&stack(FLOWER, 2)).unwrap()).unwrap();
        assert_eq!(
            actual,
            fastnbt::from_bytes::<Value>(&stack(FLOWER, 1)).unwrap()
        );
    }

    #[test]
    fn reach_is_measured_from_eye_to_nearest_point_on_body() {
        let body = EntityBody {
            min: [-5., 1., -4.],
            max: [5., 7., 4.],
            ..Default::default()
        };
        assert!(in_reach([13., 3., 0.], body));
        assert!(!in_reach([13.001, 3., 0.], body));
        assert!(!in_reach([12., 11., 4.], body));
    }
}
