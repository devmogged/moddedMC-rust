//! Release 0.2.5 table recipes and saved crafting state.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Mutex, OnceLock},
};

use fastnbt::Value;
use moddedmc_api::{
    Menu, MenuButton, Pos,
    content::{self, ContentEvent, World},
    interaction::{BlockUseResult, UseBlock},
};
use serde::{Deserialize, Serialize};

const JOB_KEY: &str = "siegeweapons:job";
type Sites = HashMap<String, HashSet<Pos>>;
static ACTIVE: OnceLock<Mutex<Sites>> = OnceLock::new();

fn active() -> &'static Mutex<Sites> {
    ACTIVE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Product {
    Catapult,
    Ballista,
    Bolt,
    Cluster,
    FirePot,
    ExplosionPot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Entity(&'static str),
    Item(&'static str, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recipe {
    pub ticks: u32,
    pub materials: &'static [(&'static str, u32)],
    /// Quantity advertised by the release's recipe screen.
    pub amount: u32,
    /// The release completes a job by spawning one entity or one default item
    /// stack, even for the bolt recipe which advertises three.
    pub output: Output,
}

impl Product {
    pub const ALL: [Self; 6] = [
        Self::Catapult,
        Self::Ballista,
        Self::Bolt,
        Self::Cluster,
        Self::FirePot,
        Self::ExplosionPot,
    ];

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Catapult => "Catapult",
            Self::Ballista => "Ballista",
            Self::Bolt => "Ballista bolts",
            Self::Cluster => "Cobble cluster",
            Self::FirePot => "Fire pot",
            Self::ExplosionPot => "Explosive pot",
        }
    }

    pub const fn recipe(self) -> Recipe {
        let (ticks, amount, materials): (_, _, &[_]) = match self {
            Self::Catapult => (
                8500,
                1,
                &[
                    ("minecraft:oak_log", 16),
                    ("minecraft:oak_planks", 64),
                    ("minecraft:string", 32),
                    ("minecraft:leather", 16),
                    ("minecraft:lead", 4),
                    ("minecraft:iron_ingot", 16),
                    ("minecraft:iron_nugget", 8),
                ],
            ),
            Self::Ballista => (
                4000,
                1,
                &[
                    ("minecraft:oak_planks", 16),
                    ("minecraft:string", 16),
                    ("minecraft:lead", 4),
                    ("minecraft:iron_ingot", 16),
                    ("minecraft:iron_nugget", 8),
                ],
            ),
            Self::Bolt => (
                30,
                3,
                &[
                    ("minecraft:oak_planks", 3),
                    ("minecraft:feather", 1),
                    ("minecraft:iron_ingot", 1),
                ],
            ),
            Self::Cluster => (10, 1, &[("minecraft:cobblestone", 1)]),
            Self::FirePot => (
                30,
                1,
                &[
                    ("minecraft:decorated_pot", 1),
                    ("minecraft:gunpowder", 1),
                    ("minecraft:wheat", 3),
                    ("minecraft:fire_charge", 1),
                ],
            ),
            Self::ExplosionPot => (
                30,
                1,
                &[
                    ("minecraft:decorated_pot", 1),
                    ("minecraft:gunpowder", 5),
                    ("minecraft:sand", 4),
                ],
            ),
        };
        Recipe {
            ticks,
            materials,
            amount,
            output: match self {
                Self::Catapult => Output::Entity("siegeweapons:catapult"),
                Self::Ballista => Output::Entity("siegeweapons:ballista"),
                Self::Bolt => Output::Item(crate::BALLISTA_BOLT, 1),
                Self::Cluster => Output::Item(crate::COBBLE_CLUSTER, 1),
                Self::FirePot => Output::Item(crate::FIRE_POT, 1),
                Self::ExplosionPot => Output::Item(crate::EXPLOSION_POT, 1),
            },
        }
    }
}

/// A fully planned debit; the caller must commit every preimage together with
/// the table's new NBT. Missing ingredients never produce a partial plan.
#[derive(Debug, PartialEq, Eq)]
pub struct Debit {
    pub slot: u32,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

pub fn plan_debit(product: Product, slots: &[Option<Vec<u8>>]) -> Option<Vec<Debit>> {
    let mut needed: BTreeMap<_, _> = product.recipe().materials.iter().copied().collect();
    let mut edits = Vec::new();
    for (slot, before) in slots.iter().take(36).enumerate() {
        let Some(before) = before else { continue };
        let mut tag: BTreeMap<String, Value> = fastnbt::from_bytes(before).ok()?;
        let Some(Value::String(id)) = tag.get("id") else {
            return None;
        };
        let Some(remaining) = needed.get_mut(id.as_str()) else {
            continue;
        };
        if *remaining == 0 {
            continue;
        }
        let Some(Value::Int(count)) = tag.get_mut("count") else {
            return None;
        };
        let available = u32::try_from(*count).ok().filter(|n| *n > 0)?;
        let consumed = available.min(*remaining);
        *remaining -= consumed;
        *count -= consumed as i32;
        let after = if *count == 0 {
            Vec::new()
        } else {
            fastnbt::to_bytes(&tag).ok()?
        };
        edits.push(Debit {
            slot: slot as u32,
            before: before.clone(),
            after,
        });
    }
    needed.values().all(|&n| n == 0).then_some(edits)
}

/// Progress advances only while the table's chunk is loaded. A completed
/// job stays pending until a host transaction actually delivers its output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    product: Product,
    progress: u32,
}

impl Job {
    pub fn start(product: Product) -> Self {
        Self {
            product,
            progress: 1,
        }
    }

    pub fn product(self) -> Product {
        self.product
    }

    pub fn progress(self) -> u32 {
        self.progress
    }

    pub fn valid(self) -> bool {
        (1..=self.product.recipe().ticks).contains(&self.progress)
    }

    pub fn tick(&mut self) -> bool {
        let finish = self.product.recipe().ticks;
        self.progress = self.progress.saturating_add(1).min(finish);
        self.progress == finish
    }
}

type TableTag = BTreeMap<String, Value>;

fn read_table(bytes: &[u8]) -> Option<(TableTag, Option<Job>)> {
    let tag: TableTag = if bytes.is_empty() {
        TableTag::new()
    } else {
        fastnbt::from_bytes(bytes).ok()?
    };
    let job = match tag.get(JOB_KEY) {
        None => None,
        Some(value) => {
            let job: Job = fastnbt::from_value(value).ok()?;
            if !job.valid() {
                return None;
            }
            Some(job)
        }
    };
    Some((tag, job))
}

fn write_job(mut tag: TableTag, job: Job) -> Option<Vec<u8>> {
    tag.insert(JOB_KEY.to_owned(), fastnbt::to_value(job).ok()?);
    fastnbt::to_bytes(&tag).ok()
}

fn is_table(state: u32) -> bool {
    crate::APIS
        .get()
        .is_some_and(|api| api.content.state(crate::SIEGE_TABLE) == Some(state))
}

fn preview(job: Option<Job>, slots: &[Option<Vec<u8>>]) -> String {
    if let Some(job) = job {
        return format!(
            "{}: {}/{} ticks{}",
            job.product().label(),
            job.progress(),
            job.product().recipe().ticks,
            if job.progress() == job.product().recipe().ticks {
                " (awaiting delivery)"
            } else {
                ""
            }
        );
    }
    let mut body = String::from("Recipes (timed crafting unavailable):\n");
    for product in Product::ALL {
        let recipe = product.recipe();
        let ingredients = recipe
            .materials
            .iter()
            .map(|(id, count)| {
                format!(
                    "{count} {}",
                    id.trim_start_matches("minecraft:").replace('_', " ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        body.push_str(&format!(
            "\n{} ×{} ({} ticks): {} [{}]",
            product.label(),
            recipe.amount,
            recipe.ticks,
            ingredients,
            if plan_debit(product, slots).is_some() {
                "ready"
            } else {
                "missing materials"
            }
        ));
    }
    body
}

pub(super) fn used(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    if !ctx.main_hand || !is_table(ctx.state) {
        return BlockUseResult::Pass;
    }
    let Some(rider) = ctx.player else {
        return BlockUseResult::Fail;
    };
    let Some(player) = rider.as_player() else {
        return BlockUseResult::Fail;
    };
    let Some(snapshot) = ctx.world.entity_snapshot(ctx.position) else {
        return BlockUseResult::Fail;
    };
    if snapshot.state != ctx.state {
        return BlockUseResult::Fail;
    }
    let Some((_, job)) = read_table(&snapshot.nbt) else {
        ctx.action_bar("Siege table data could not be read.");
        return BlockUseResult::Fail;
    };
    let slots: Vec<_> = (0..36)
        .map(|slot| rider.player_inventory_stack(slot))
        .collect();
    player.show_menu(&Menu {
        title: "Siege Table".into(),
        body: preview(job, &slots),
        buttons: vec![MenuButton {
            label: "Close".into(),
            tooltip: String::new(),
            action: "siegeweapons:table/close".into(),
        }],
    });
    BlockUseResult::Consume
}

pub(super) fn tick(world: World<'_>, _: u64, events: &[ContentEvent]) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let sites = {
        let Ok(mut index) = active().lock() else {
            return;
        };
        let sites = index.entry(dimension.into()).or_default();
        for event in events {
            if event.reason == content::UNLOADED || !is_table(event.state) {
                sites.remove(&event.position);
            } else if world
                .entity_snapshot(event.position)
                .and_then(|snapshot| read_table(&snapshot.nbt))
                .is_some_and(|(_, job)| job.is_some())
            {
                sites.insert(event.position);
            }
        }
        sites.iter().copied().collect::<Vec<_>>()
    };
    for pos in sites {
        let Some(snapshot) = world.entity_snapshot(pos).filter(|s| is_table(s.state)) else {
            continue;
        };
        let Some((tag, Some(mut job))) = read_table(&snapshot.nbt) else {
            if let Ok(mut index) = active().lock()
                && let Some(sites) = index.get_mut(dimension)
            {
                sites.remove(&pos);
            }
            continue;
        };
        if job.progress() < job.product().recipe().ticks {
            job.tick();
            if let Some(bytes) = write_job(tag, job) {
                world.compare_entity(pos, &snapshot, &bytes);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(id: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&BTreeMap::from([
            ("id", Value::String(id.into())),
            ("count", Value::Int(count)),
            ("components", Value::Compound(Default::default())),
        ]))
        .unwrap()
    }

    #[test]
    fn every_selectable_release_recipe_has_exact_inputs_duration_and_output() {
        // SiegeTableRecipe and the selection/output factories in SiegeWeapons
        // 0.2.5. The two unused cart constants are not menu selections.
        type Expected = (Product, u32, u32, Output, &'static [(&'static str, u32)]);
        let expected: [Expected; 6] = [
            (
                Product::Catapult,
                8500,
                1,
                Output::Entity("siegeweapons:catapult"),
                &[
                    ("minecraft:oak_log", 16),
                    ("minecraft:oak_planks", 64),
                    ("minecraft:string", 32),
                    ("minecraft:leather", 16),
                    ("minecraft:lead", 4),
                    ("minecraft:iron_ingot", 16),
                    ("minecraft:iron_nugget", 8),
                ],
            ),
            (
                Product::Ballista,
                4000,
                1,
                Output::Entity("siegeweapons:ballista"),
                &[
                    ("minecraft:oak_planks", 16),
                    ("minecraft:string", 16),
                    ("minecraft:lead", 4),
                    ("minecraft:iron_ingot", 16),
                    ("minecraft:iron_nugget", 8),
                ],
            ),
            (
                Product::Bolt,
                30,
                3,
                Output::Item("siegeweapons:ballista_projectile_item", 1),
                &[
                    ("minecraft:oak_planks", 3),
                    ("minecraft:feather", 1),
                    ("minecraft:iron_ingot", 1),
                ],
            ),
            (
                Product::Cluster,
                10,
                1,
                Output::Item("siegeweapons:cobble_cluster_item", 1),
                &[("minecraft:cobblestone", 1)],
            ),
            (
                Product::FirePot,
                30,
                1,
                Output::Item("siegeweapons:fire_pot_item", 1),
                &[
                    ("minecraft:decorated_pot", 1),
                    ("minecraft:gunpowder", 1),
                    ("minecraft:wheat", 3),
                    ("minecraft:fire_charge", 1),
                ],
            ),
            (
                Product::ExplosionPot,
                30,
                1,
                Output::Item("siegeweapons:explosion_pot_item", 1),
                &[
                    ("minecraft:decorated_pot", 1),
                    ("minecraft:gunpowder", 5),
                    ("minecraft:sand", 4),
                ],
            ),
        ];
        assert_eq!(Product::ALL, expected.map(|entry| entry.0));
        for (index, (product, ticks, amount, output, materials)) in expected.into_iter().enumerate()
        {
            assert_eq!(Product::from_index(index), Some(product));
            let recipe = product.recipe();
            assert_eq!(recipe.ticks, ticks, "{product:?}");
            assert_eq!(recipe.amount, amount, "{product:?}");
            assert_eq!(recipe.output, output, "{product:?}");
            assert_eq!(recipe.materials.len(), materials.len(), "{product:?}");
            assert_eq!(
                recipe.materials.iter().copied().collect::<BTreeMap<_, _>>(),
                materials.iter().copied().collect::<BTreeMap<_, _>>(),
                "{product:?}"
            );
        }
        assert_eq!(Product::from_index(6), None);
    }

    #[test]
    fn split_debit_preserves_components_and_never_uses_offhand() {
        let mut slots = vec![None; 41];
        slots[0] = Some(stack("minecraft:oak_planks", 1));
        slots[9] = Some(stack("minecraft:oak_planks", 5));
        slots[10] = Some(stack("minecraft:iron_ingot", 1));
        slots[40] = Some(stack("minecraft:feather", 1));
        assert!(plan_debit(Product::Bolt, &slots).is_none());
        slots[11] = slots[40].take();
        let edits = plan_debit(Product::Bolt, &slots).unwrap();
        assert_eq!(
            edits.iter().map(|e| e.slot).collect::<Vec<_>>(),
            [0, 9, 10, 11]
        );
        assert!(edits[0].after.is_empty());
        let tag: BTreeMap<String, Value> = fastnbt::from_bytes(&edits[1].after).unwrap();
        assert_eq!(tag["count"], Value::Int(3));
        assert!(tag.contains_key("components"));
        assert!(edits[2].after.is_empty() && edits[3].after.is_empty());
    }

    #[test]
    fn saved_job_resumes_and_completion_is_retryable() {
        let mut job = Job::start(Product::Cluster);
        for _ in 0..4 {
            assert!(!job.tick());
        }
        let bytes = fastnbt::to_bytes(&job).unwrap();
        let mut restored: Job = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(job, restored);
        assert!(restored.valid());
        for _ in 0..4 {
            assert!(!restored.tick());
        }
        assert!(restored.tick());
        assert!(restored.tick());
        assert_eq!(restored.progress(), 10);
    }

    #[test]
    fn table_state_preserves_other_fields_and_rejects_invalid_job() {
        let mut tag = TableTag::new();
        tag.insert("CustomName".into(), Value::String("Workshop".into()));
        let bytes = write_job(tag.clone(), Job::start(Product::Bolt)).unwrap();
        let (saved, job) = read_table(&bytes).unwrap();
        assert_eq!(saved["CustomName"], tag["CustomName"]);
        assert_eq!(job, Some(Job::start(Product::Bolt)));
        assert!(
            read_table(
                &write_job(
                    tag,
                    Job {
                        product: Product::Bolt,
                        progress: 0
                    }
                )
                .unwrap()
            )
            .is_none()
        );
    }
}
