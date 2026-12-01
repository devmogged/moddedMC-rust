//! Dockyard discovery and ship-side service reservation state. Job mutations
//! stay disabled until a durable coordinator transaction can own the debits.
use crate::{
    API, LIVE, cannons,
    ship::{TYPES, profile},
};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, Placement, State, World},
    entities::Entity,
    interaction::{BlockUseResult, UseBlock},
};
use serde::{Deserialize, Serialize};

const ID: &str = "smallships:dockyard";
const FACING: [&str; 4] = ["north", "east", "south", "west"];
const CLAIM_KEY: &str = "smallships:service";
const RANGE: f64 = 16.;
const LEASE_TICKS: i64 = 40;

/// A single actor-side record, scoped to a dockyard and a job, never a player.
/// Expiration permits another reservation; it does not authorize a refund or
/// prove that a previously paid job completed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Reservation {
    dimension: String,
    yard: [i32; 3],
    job: [i32; 4],
    refreshed: i64,
}

impl Reservation {
    fn valid(&self) -> bool {
        !self.dimension.is_empty() && self.job != [0; 4] && self.refreshed >= 0
    }

    fn active(&self, now: i64) -> bool {
        // A clock rollback must not let another dockyard steal an active job.
        now.saturating_sub(self.refreshed) < LEASE_TICKS
    }

    fn belongs_to(&self, dimension: &str, yard: Pos) -> bool {
        self.dimension == dimension && self.yard == [yard.x, yard.y, yard.z]
    }
}

fn active_reservation(world: World<'_>, ship: Entity<'_>) -> Result<Option<Reservation>, ()> {
    let Some(bytes) = ship.data(CLAIM_KEY) else {
        return Ok(None);
    };
    let claim: Reservation = fastnbt::from_bytes(&bytes).map_err(|_| ())?;
    if !claim.valid() {
        return Err(());
    }
    let now = world.game_time().ok_or(())?;
    Ok(claim.active(now).then_some(claim))
}

/// Fail closed if a reservation exists but cannot be decoded or timed.
pub fn working(world: World<'_>, ship: Entity<'_>) -> bool {
    !matches!(active_reservation(world, ship), Ok(None))
}

pub fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let properties = FACING.map(|face| format!("facing={face}"));
    let physical = FACING.map(|face| format!("minecraft:barrel[facing={face},open=false]"));
    let states: Vec<_> = (0..4)
        .map(|i| State {
            properties: &properties[i],
            physical: &physical[i],
            model: "minecraft:block/barrel",
            rotating_model: "",
            x: 90,
            y: i as i16 * 90,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect();
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Dockyard",
            entity: ID,
            item_model: "minecraft:item/barrel",
            states: &states,
        },
        Some(placed),
    )?;
    content.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:barrel",
            hardness: Some(3.5),
            map_color: None,
        },
    )
}

fn placed(ctx: Placement<'_>) -> Option<u32> {
    let facing = FACING[((ctx.yaw / 90. + 0.5).floor() as i32 & 3) as usize];
    API.get()?.content.state(&format!("{ID}[facing={facing}]"))
}

// Square hull part footprints, expressed as (fore, vertical, lateral, width,
// height). Release hull dimensions exclude mast definitions.
fn hull_parts(kind: usize) -> &'static [[f64; 5]] {
    match kind {
        0 => &[
            [-2.1, 0., 0., 2.8, 1.6],
            [-3.4, 0., 0., 2.35, 2.7],
            [0., 0., 0., 2.3, 1.6],
            [1.5, 0., 0., 2.3, 1.6],
            [3., 1., 0., 0.75, 1.5],
        ],
        1 => &[
            [0., -0.4, 0., 3.25, 2.1],
            [-2.5, -0.4, 0., 3.2, 2.1],
            [2.5, -0.4, 0., 3., 2.1],
        ],
        2 => &[
            [-2.65, 0., 0., 2.8, 1.6],
            [2.65, 0., 0., 2.5, 1.6],
            [0., 0., 0., 3., 1.6],
            [4.35, 0.75, 0., 1.25, 1.],
        ],
        3 => &[
            [-4., 1., 0., 2., 0.6],
            [-2.5, 0., 0., 2.5, 1.6],
            [2.5, 0., 0., 2.5, 1.6],
            [0., 0., 0., 3.5, 1.6],
            [3.5, 0., 0., 2., 1.6],
        ],
        4 => &[
            [-2.3, 0., 0., 2.8, 1.6],
            [2.65, 0., 0., 2.5, 1.6],
            [0., 0., 0., 3., 1.6],
            [3.8, 0., 0., 2.5, 1.6],
            [4.75, 1.5, 0., 0.75, 3.],
            [-3.5, 1.5, 0., 0.75, 3.],
        ],
        5 => &[
            [-4., 0., 0., 2., 1.25],
            [-4., 0.85, 0., 2., 1.25],
            [-2.5, 0., 0., 2.5, 1.25],
            [-3., 0.85, 0., 2.5, 1.25],
            [2.5, 0., 0., 2.5, 1.25],
            [3.5, 0., 0., 2., 1.25],
            [4.5, 1., 0., 0.75, 1.6],
        ],
        6 => &[
            [1.75, -1.5, 0., 5., 4.],
            [-1.75, -1.5, 0., 5., 4.],
            [0., -1.5, 0., 5., 4.],
            [-4.5, -1.5, 1., 2.5, 4.5],
            [-4.5, -1.5, -1., 2.5, 4.5],
            [4.8, -1.5, 1., 2.5, 4.5],
            [4.8, -1.5, -1., 2.5, 4.5],
            [6.5, 0., 0., 1., 3.],
        ],
        _ => &[],
    }
}

fn hull_distance(kind: usize, ship: [f64; 3], yaw: f32, center: [f64; 3]) -> Option<f64> {
    let angle = f64::from(yaw).to_radians();
    let (sin, cos) = angle.sin_cos();
    hull_parts(kind)
        .iter()
        .filter_map(|&[fore, vertical, lateral, width, height]| {
            let p = [
                ship[0] - fore * sin - lateral * cos,
                ship[1] + vertical,
                ship[2] + fore * cos - lateral * sin,
            ];
            let half = width / 2.;
            let min = [p[0] - half, p[1], p[2] - half];
            let max = [p[0] + half, p[1] + height, p[2] + half];
            // The dockyard searches a block AABB inflated by 16; the hull carrier
            // is smaller than the release's multipart ship, so test its parts.
            if (0..3)
                .any(|i| min[i] >= center[i] + RANGE + 0.5 || max[i] <= center[i] - RANGE - 0.5)
            {
                return None;
            }
            Some(
                (0..3)
                    .map(|i| (min[i] - center[i]).max(center[i] - max[i]).max(0.).powi(2))
                    .sum::<f64>(),
            )
        })
        .min_by(f64::total_cmp)
}

pub fn used(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(api) = API.get() else {
        return BlockUseResult::Fail;
    };
    if !ctx.main_hand
        || !FACING
            .iter()
            .any(|face| api.content.state(&format!("{ID}[facing={face}]")) == Some(ctx.state))
    {
        return BlockUseResult::Pass;
    }
    let (Some(player), Some(dimension)) = (ctx.player, ctx.world.dimension_id()) else {
        return BlockUseResult::Fail;
    };
    let center = [
        f64::from(ctx.position.x) + 0.5,
        f64::from(ctx.position.y) + 0.5,
        f64::from(ctx.position.z) + 0.5,
    ];
    // Expand the query to cover a hull whose stern/bow is in range but whose
    // stock interaction carrier is not. Check exact actor UUID in this world.
    let candidates = api.entities.entities_in(
        ctx.world,
        center.map(|v| v - 25.),
        center.map(|v| v + 25.),
        player.id(),
    );
    let nearest = candidates
        .into_iter()
        .filter_map(|id| {
            let (kind, uuid) = LIVE.lock().unwrap().get(&id).map(|l| (l.kind, l.uuid))?;
            api.entities
                .with_entity(ctx.world, id, |ship| {
                    if api.mobs.uuid(ship) != Some(uuid) {
                        return None;
                    }
                    if active_reservation(ctx.world, ship)
                        .ok()?
                        .is_some_and(|claim| !claim.belongs_to(dimension, ctx.position))
                    {
                        return None;
                    }
                    let view = ship.view()?;
                    let distance = hull_distance(kind, view.position, view.yaw, center)?;
                    let capacity = profile(kind)?.cannons;
                    let mut guns = cannons(ship)?;
                    if !guns.normalize(capacity) {
                        return None;
                    }
                    Some((distance, uuid, kind, guns.installed, capacity))
                })
                .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if let Some((_, _, kind, installed, capacity)) = nearest {
        ctx.action_bar(&format!(
            "Dockyard: {} ({installed}/{capacity} cannons). Work unavailable.",
            TYPES[kind]
        ));
    } else {
        ctx.action_bar("Dockyard: no serviceable ship in range.");
    }
    // Selection is read-only; an idle dockyard never takes a service claim.
    BlockUseResult::Consume
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservation_expires_and_is_scoped_to_the_yard_and_job() {
        let claim = Reservation {
            dimension: "minecraft:overworld".into(),
            yard: [3, 4, 5],
            job: [1, 2, 3, 4],
            refreshed: 100,
        };
        let restored: Reservation =
            fastnbt::from_bytes(&fastnbt::to_bytes(&claim).unwrap()).unwrap();
        assert_eq!(claim, restored);
        assert!(restored.valid());
        assert!(restored.active(99));
        assert!(restored.active(139));
        assert!(!restored.active(140));
        assert!(restored.belongs_to("minecraft:overworld", Pos { x: 3, y: 4, z: 5 }));
        assert!(!restored.belongs_to("minecraft:the_nether", Pos { x: 3, y: 4, z: 5 }));
        assert!(!restored.belongs_to("minecraft:overworld", Pos { x: 4, y: 4, z: 5 }));
    }

    #[test]
    fn selection_uses_the_hull_instead_of_its_center() {
        let yard = [0., 0., 0.];
        // A galleon's bow enters the search volume while its center does not.
        assert!(hull_distance(6, [0., 0., -22.], 0., yard).is_some());
        assert!(hull_distance(6, [0., 0., -22.], 90., yard).is_none());
        assert!(hull_distance(6, [0., 0., -30.], 0., yard).is_none());
        for kind in 0..7 {
            assert!(hull_distance(kind, yard, 0., yard).is_some());
        }
    }
}
