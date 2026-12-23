//! Create's three Minecart Contraption items. Only the Host spends the
//! real Wrench interaction or the held stack; this planner transforms the
//! already-funded body between its two mutually exclusive representations.
use std::sync::LazyLock;

use fastnbt::IntArray;
use moddedmc_api::{
    content::World,
    interaction::{UseOnBlock, UseResult},
    native_minecarts::{PortableCart, PortablePlan},
};
use serde::{Deserialize, Serialize};

use super::{Blocks, Load, MAX_ASSEMBLY_DATA_BYTES, Mode, MountedArchive, SAVE};

const RIDEABLE: &str = "create:minecart_contraption";
const CHEST: &str = "create:chest_minecart_contraption";
const FURNACE: &str = "create:furnace_minecart_contraption";
const BODY_TYPE: &str = "create:mounted";
const HEADINGS: [&str; 4] = ["NORTH", "WEST", "SOUTH", "EAST"];

/// The supported portion of Contraption.writeNBT + MountedContraption.writeNBT.
/// Cart/entity UUID, current world identity, Pos and Motion are not cargo.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
struct Body {
    #[serde(rename = "Type")]
    kind: String,
    anchor: IntArray,
    initial_orientation: String,
    rotation_mode: String,
    blocks: Blocks,
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Rotate => "ROTATE",
        Mode::PauseActors => "ROTATE_PAUSED",
        Mode::Locked => "ROTATION_LOCKED",
    }
}

fn survival_pickup(source: &str) -> bool {
    toml::from_str::<toml::Value>(source)
        .ok()
        .and_then(|root| {
            root.get("kinetics")?
                .get("contraptions")?
                .get("survivalContraptionPickup")?
                .as_bool()
        })
        .unwrap_or(true)
}

fn no_pickup(block: &str, section: Option<&toml::Value>) -> bool {
    crate::server_settings::movement_setting(block, section) == Some("NO_PICKUP")
}

pub(crate) fn register(
    reg: &mut moddedmc_api::Registry<'_>,
) -> Result<(), moddedmc_api::RegistrationError> {
    if let Some((_, rails, _)) = SAVE.get()
        && rails.require_portable().is_ok()
    {
        if rails.register_portable_family(reg, crate::WRENCH, RIDEABLE, CHEST, FURNACE, plan)? {
            rails.enable_portable_dispenser(reg, refresh)?;
            rails.configure_portable_survival(
                reg,
                crate::server_settings::minecart_contraption_in_containers(),
                award_large_pickup,
            )?;
        } else {
            rails.register_portable(reg, crate::WRENCH, RIDEABLE, plan)?;
        }
    }
    Ok(())
}

fn award_large_pickup(player: moddedmc_api::entities::Entity<'_>, bytes: &[u8]) {
    if !player.is_simulated_player()
        && fastnbt::from_bytes::<Body>(bytes)
            .is_ok_and(|body| body.kind == BODY_TYPE && body.blocks.block_list.len() > 200)
        && let Ok(mobs) = moddedmc_api::mobs::require()
    {
        mobs.award_advancement(player, "create:cart_pickup", "0");
    }
}

fn refresh(world: World<'_>) {
    super::with_pending(world.id(), |pending| pending.refresh = true);
}

pub(crate) fn is_portable(item: &str) -> bool {
    matches!(item, RIDEABLE | CHEST | FURNACE)
}

fn plan(ctx: PortableCart<'_>) -> Option<PortablePlan> {
    static ALLOW: LazyLock<bool> =
        LazyLock::new(|| survival_pickup(crate::server_settings::source()));
    convert(ctx, *ALLOW, crate::server_settings::contraptions())
}

fn convert(
    ctx: PortableCart<'_>,
    survival_allowed: bool,
    settings: Option<&toml::Value>,
) -> Option<PortablePlan> {
    if ctx.facing > 3
        || ctx.dimension.is_empty()
        || (!ctx.placing && !ctx.creative && !survival_allowed)
    {
        return None;
    }
    let mut archive = match ctx.archive {
        Some(raw) => fastnbt::from_bytes::<MountedArchive>(raw).ok()?,
        None if ctx.placing => MountedArchive::default(),
        None => return None,
    };
    // A pending capture or a duplicate live identity is not a portable load.
    if archive.reserved.iter().any(|row| row.cart == ctx.cart) {
        return None;
    }
    let payload = if ctx.placing {
        if archive.loads.iter().any(|load| load.owns(ctx.cart))
            || ctx.payload.is_empty()
            || ctx.payload.len() > MAX_ASSEMBLY_DATA_BYTES
        {
            return None;
        }
        let mut body: Body = fastnbt::from_bytes(ctx.payload).ok()?;
        if body.kind != BODY_TYPE || body.anchor.len() != 3 || !body.blocks.portable_native_cells()
        {
            return None;
        }
        let from_heading = u8::try_from(
            HEADINGS
                .iter()
                .position(|&h| h == body.initial_orientation)?,
        )
        .ok()?;
        let mode = [Mode::Rotate, Mode::PauseActors, Mode::Locked]
            .into_iter()
            .find(|&m| mode_name(m) == body.rotation_mode)?;
        let origin = [
            ctx.position.x,
            ctx.position.y.checked_add(1)?,
            ctx.position.z,
        ];
        body.blocks.forget_portable_contact_projection();
        archive.loads.push(Load {
            cart: ctx.cart,
            dimension: ctx.dimension.to_owned(),
            origin,
            from_heading,
            mode,
            // A fresh native cart starts in the player's actual horizontal facing,
            // not the original assembler's heading; retain both through cold load.
            placed_heading: Some((6 - ctx.facing) & 3),
            capture: None,
            mate: None,
            blocks: body.blocks,
        });
        None
    } else {
        if !ctx.payload.is_empty() {
            return None;
        }
        let mut owned = archive
            .loads
            .iter()
            .enumerate()
            .filter(|(_, load)| load.cart == ctx.cart);
        let (index, load) = owned.next()?;
        if owned.next().is_some()
            || load.dimension != ctx.dimension
            || load.mate.is_some()
            || !load.blocks.portable_native_cells()
        {
            return None;
        }
        if load.blocks.block_list.iter().any(|row| {
            load.blocks
                .palette
                .get(row.palette_index())
                .is_none_or(|state| no_pickup(&state.name, settings))
        }) {
            return None;
        }
        let mut load = archive.loads.swap_remove(index);
        load.blocks.forget_portable_contact_projection();
        let body = Body {
            kind: BODY_TYPE.into(),
            anchor: IntArray::new(load.origin.to_vec()),
            initial_orientation: HEADINGS.get(usize::from(load.from_heading))?.to_string(),
            rotation_mode: mode_name(load.mode).into(),
            blocks: load.blocks,
        };
        let bytes = fastnbt::to_bytes(&body).ok()?;
        if bytes.len() > MAX_ASSEMBLY_DATA_BYTES {
            return None;
        }
        Some(bytes)
    };
    Some(PortablePlan {
        archive: fastnbt::to_bytes(&archive).ok()?,
        payload,
    })
}

pub(crate) fn place(context: &UseOnBlock<'_>) -> UseResult {
    if let Some((_, rails, _)) = SAVE.get()
        && context
            .player
            .is_some_and(|player| rails.place_portable(player))
    {
        refresh(context.world);
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::nbt;
    use moddedmc_api::Pos;

    #[test]
    fn closed_barrel_is_portable_not_a_reused_native_identity() {
        let blocks: Blocks = fastnbt::from_value(&nbt!({
            "Palette":[{"Name":"minecraft:barrel"}],
            "BlockList":[{"Pos":0i64,"State":0i32,"Data":{
                "id":"minecraft:barrel","Items":[{"Slot":4i8,"id":"minecraft:iron_ingot","count":3i32,
                "components":{"minecraft:custom_data":{"portable_marker":41i32}}}]
            }}]
        })).unwrap();
        let archive = MountedArchive {
            loads: vec![Load {
                cart: [1; 16],
                dimension: "minecraft:overworld".into(),
                origin: [4, 65, 8],
                from_heading: 0,
                mode: Mode::Locked,
                placed_heading: None,
                capture: Some(37),
                mate: None,
                blocks,
            }],
            ..MountedArchive::default()
        };
        let before = fastnbt::to_bytes(&archive).unwrap();
        let pick = |creative| PortableCart {
            placing: false,
            creative,
            facing: 0,
            cart: [1; 16],
            dimension: "minecraft:overworld",
            position: Pos {
                x: 19,
                y: 70,
                z: 18,
            },
            archive: Some(&before),
            payload: &[],
        };
        assert!(convert(pick(false), false, None).is_none());
        let out = convert(pick(false), true, None).unwrap();
        assert!(
            fastnbt::from_bytes::<MountedArchive>(&out.archive)
                .unwrap()
                .loads
                .is_empty()
        );
        assert!(convert(pick(true), false, None).is_some());
        let payload = out.payload.unwrap();
        let body: fastnbt::Value = fastnbt::from_bytes(&payload).unwrap();
        let fields = crate::filtering::compound(&body).unwrap();
        for key in ["UUID", "Pos", "Motion", "cart", "dimension"] {
            assert!(!fields.contains_key(key));
        }
        assert_eq!(
            fields["InitialOrientation"],
            fastnbt::Value::String("NORTH".into())
        );
        let place = |cart, before| PortableCart {
            placing: true,
            creative: false,
            facing: 3,
            cart,
            dimension: "minecraft:the_nether",
            position: Pos {
                x: 71,
                y: 56,
                z: -14,
            },
            archive: before,
            payload: &payload,
        };
        assert!(convert(place([1; 16], Some(&before)), true, None).is_none());
        let restored = convert(place([7; 16], Some(&out.archive)), true, None).unwrap();
        assert!(restored.payload.is_none());
        let fresh = fastnbt::from_bytes::<MountedArchive>(&restored.archive)
            .unwrap()
            .loads
            .pop()
            .unwrap();
        assert_eq!(
            (fresh.cart, fresh.dimension.as_str(), fresh.origin),
            ([7; 16], "minecraft:the_nether", [71, 57, -14])
        );
        assert_eq!(
            (fresh.mode, fresh.from_heading, fresh.placed_heading),
            (Mode::Locked, 0, Some(3))
        );
        assert_eq!(
            fresh.blocks.block_list[0].nbt,
            archive.loads[0].blocks.block_list[0].nbt
        );
    }

    #[test]
    fn registered_no_pickup_uses_exact_block_not_base_material() {
        let options =
            toml::from_str("amethystMovement = 'MOVABLE'\nmovableObsidian = 'NO_PICKUP'").unwrap();
        assert!(no_pickup("minecraft:budding_amethyst", None));
        assert!(!no_pickup("minecraft:amethyst_block", None));
        assert!(!no_pickup("minecraft:budding_amethyst", Some(&options)));
        assert!(no_pickup("minecraft:respawn_anchor", Some(&options)));
        assert!(!no_pickup("create:redstone_contact", Some(&options)));
    }

    #[test]
    fn only_the_original_nested_contraption_switch_disables_survival_pickup() {
        assert!(survival_pickup(""));
        assert!(survival_pickup(
            "[kinetics]\nsurvivalContraptionPickup = false"
        ));
        assert!(!survival_pickup(
            "[kinetics.contraptions]\nsurvivalContraptionPickup = false"
        ));
    }
}
