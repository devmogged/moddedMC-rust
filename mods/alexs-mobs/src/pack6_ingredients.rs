//! Plain Item(new Item.Properties()) entries owned by pack 6.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    container_loot::{self, LootTableAppend},
    effects, entities, fluid_world,
    interaction::{self, InteractionExtension, PreUseRay, UseMob, UseResult},
    items::{self, Item},
    mob_ai::{self, MobAiExtension},
    mobs,
};

const ANCIENT_DART_LOOT: &str = "alexsmobs:chests/ancient_dart";
const LAVA_BOTTLE: &str = "alexsmobs:lava_bottle";
const GLASS_BOTTLE: &str = "minecraft:glass_bottle";

// ServerEvents.onUseItem receives vanilla items too. on_use_item is
// dispatched by the item's owning mod and therefore cannot see these uses.
fn vanilla_use(ctx: &PreUseRay<'_>) -> bool {
    if ctx.stack_nbt.is_empty() {
        return super::comb_jelly::wash_self(ctx, None).is_some();
    }
    let Ok(stack) = fastnbt::from_bytes::<super::MobNbt>(ctx.stack_nbt) else {
        return false;
    };
    let Some(fastnbt::Value::String(id)) = stack.get("id") else {
        return false;
    };
    match id.as_str() {
        "minecraft:sponge" => super::comb_jelly::wash_self(ctx, Some(stack)).is_some(),
        "minecraft:wheat" => super::pack3_elephant::use_charge(ctx, stack),
        GLASS_BOTTLE if super::config::lava_bottle_enabled() => try_fill_lava_bottle(ctx).is_some(),
        _ => false,
    }
}

fn try_fill_lava_bottle(ctx: &PreUseRay<'_>) -> Option<()> {
    let delta: [f64; 3] = std::array::from_fn(|axis| ctx.end[axis] - ctx.eye[axis]);
    let length = delta.iter().map(|n| n * n).sum::<f64>().sqrt();
    if length <= 0.0 {
        return None;
    }
    let end = std::array::from_fn(|axis| ctx.eye[axis] + delta[axis] * ctx.reach / length);
    let hit = fluid_world::require_contact()
        .ok()?
        .source_outline(ctx.world, ctx.eye, end)?;
    if !hit.hit {
        return None;
    }
    let cell = fluid_world::require().ok()?.inspect(ctx.world, hit.block)?;
    if !cell.source || cell.fluid.as_deref() != Some("minecraft:lava") {
        return None;
    }
    let player = ctx.player.view()?;
    let bottle = super::skunk_spray::stack(LAVA_BOTTLE)?;
    if !ctx.exchange(hit.block, cell.state, &bottle) {
        return None;
    }
    ctx.world.emit_game_event(
        "minecraft:item_interact_start",
        player.position,
        Some(ctx.player.id()),
    );
    if let Ok(fx) = effects::require() {
        fx.play_sound(
            ctx.world,
            player.position,
            "minecraft:item.bottle.fill",
            effects::SOUND_NEUTRAL,
            1.0,
            1.0,
        );
    }
    if let Ok(mobs) = mobs::require() {
        mobs.award_stat(ctx.player, "minecraft:used", GLASS_BOTTLE, 1);
        mobs.set_on_fire(ctx.player, 120);
    }
    Some(())
}
const RABBIT_TEMPT_ITEM: &str = "alexsmobs:mungal_spores";
const ENDER_FLU: &str = "alexsmobs:ender_flu";
const FLOAT_ROLLS: u64 = 1 << 24;

fn lava_bottle_defaults() -> Result<Vec<u8>, RegistrationError> {
    use fastnbt::Value;
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    items::require_defaults()?;
    fluid_world::require_contact()?;
    interaction::require()?.require_extension(InteractionExtension::PreUseRay)?;
    interaction::require()?.require_extension(InteractionExtension::UseRayExchange)?;
    interaction::require()?.require_extension(InteractionExtension::PreLivingUse)?;
    interaction::require_consumable_finish()?;
    mob_ai::require()?.require_extension(MobAiExtension::VanillaTempt)?;
    container_loot::require()?.require_tables()
}

// ServerEvents.java:411-432.
fn rabbit_spore_use(kind: &str, item: &str, enabled: bool, roll: u64) -> Option<bool> {
    (enabled && kind == "minecraft:rabbit" && item == RABBIT_TEMPT_ITEM)
        .then_some((roll as f32 / FLOAT_ROLLS as f32) < 0.15_f32)
}

fn feed_rabbit(click: &mut UseMob<'_>) -> UseResult {
    let (Some(rabbit), Some(_)) = (click.mob, click.player) else {
        return UseResult::Pass;
    };
    let Some(item) = click
        .stack
        .read()
        .and_then(|b| super::pack2_items::item(&b))
    else {
        return UseResult::Pass;
    };
    let Ok(m) = mobs::require() else {
        return UseResult::Pass;
    };
    if m.kind(rabbit).is_some()
        || rabbit_spore_use(
            rabbit.registry_id(),
            &item,
            super::config::bunfungus_transformation(),
            0,
        )
        .is_none()
    {
        return UseResult::Pass;
    }
    let convert = rabbit_spore_use(
        rabbit.registry_id(),
        &item,
        true,
        super::random(FLOAT_ROLLS),
    )
    .unwrap_or(false);
    let (Some(view), Ok(es)) = (rabbit.view(), entities::require()) else {
        return UseResult::Fail;
    };
    if convert {
        let Some(id) = m.spawn(click.world, super::bunfungus::KIND, view.position) else {
            return UseResult::Fail;
        };
        if !rabbit.discard() {
            es.with_entity(click.world, id, |e| e.discard());
            return UseResult::Fail;
        }
    } else if let Ok(fx) = effects::require() {
        let mut at = view.position;
        let body = rabbit.body();
        at[1] += body.as_ref().map_or(0.3, |b| (b.max[1] - b.min[1]) * 0.6);
        let spread = body.map_or([0.3, 0., 0.3], |b| {
            [(b.max[0] - b.min[0]) * 0.7, 0., (b.max[2] - b.min[2]) * 0.7]
        });
        fx.particles(
            click.world,
            "minecraft:happy_villager",
            at,
            spread,
            0.02,
            2 + super::random(2) as u32,
        );
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    UseResult::Success
}

fn use_special_item(click: &mut UseMob<'_>) -> UseResult {
    // ServerEvents.onInteractWithEntity runs before held-item interactions,
    // including empty-hand clicks on ordinary animals, not just AM targets.
    if super::pack6h_lasso::interact(click) == UseResult::Success {
        return UseResult::Success;
    }
    match feed_ender_flu(click) {
        UseResult::Pass => {}
        result => return result,
    }
    match super::comb_jelly::remove_rainbow(click) {
        UseResult::Pass => {}
        result => return result,
    }
    match super::comb_jelly::apply_jelly(click) {
        UseResult::Pass => feed_rabbit(click),
        result => result,
    }
}

// ServerEvents.java:382–397.
fn chorus_cure(
    player: bool,
    kind: &str,
    item: &str,
    infected: bool,
    roll: impl FnOnce() -> u64,
) -> Option<bool> {
    (!player && kind != "alexsmobs:endergrade" && item == "minecraft:chorus_fruit" && infected)
        .then(|| (roll() as f32 / FLOAT_ROLLS as f32) < 0.4_f32)
}

fn feed_ender_flu(click: &mut UseMob<'_>) -> UseResult {
    let (Some(target), Some(_), Ok(m), Ok(fx)) =
        (click.mob, click.player, mobs::require(), effects::require())
    else {
        return UseResult::Pass;
    };
    let Some(view) = target.view() else {
        return UseResult::Pass;
    };
    let Some(raw) = click.stack.read() else {
        return UseResult::Pass;
    };
    let Some(item) = super::pack2_items::item(&raw) else {
        return UseResult::Pass;
    };
    let Some(cure) = chorus_cure(
        view.kind & entities::ENTITY_PLAYER != 0,
        m.kind(target).unwrap_or_else(|| target.registry_id()),
        &item,
        fx.effect_instance(target, ENDER_FLU).is_some(),
        || super::random(FLOAT_ROLLS),
    ) else {
        return UseResult::Pass;
    };
    if !click.creative {
        click.stack.shrink(1);
    }
    fx.emit_game_event(
        click.world,
        "minecraft:eat",
        view.position,
        Some(target.id()),
    );
    fx.play_sound(
        click.world,
        view.position,
        "minecraft:entity.generic.eat",
        effects::SOUND_NEUTRAL,
        1.,
        0.5 + super::random(FLOAT_ROLLS) as f32 / FLOAT_ROLLS as f32,
    );
    if cure {
        let _ = target.remove_effect(ENDER_FLU);
        if let Ok(finish) = interaction::require_consumable_finish()
            && let Ok(mut consumed) =
                fastnbt::from_bytes::<std::collections::HashMap<String, fastnbt::Value>>(&raw)
        {
            consumed.insert("count".into(), fastnbt::Value::Int(1));
            if let Ok(bytes) = fastnbt::to_bytes(&consumed) {
                let _ = finish.finish(target, &bytes);
            }
        }
    }
    UseResult::Success
}

fn supplemental_loot_table(key: &str) -> Option<&'static str> {
    match key {
        "minecraft:chests/jungle_temple" | "minecraft:chests/jungle_temple_dispenser" => {
            Some(ANCIENT_DART_LOOT)
        }
        _ => None,
    }
}

fn supplemental_loot(key: &str) -> Vec<LootTableAppend> {
    let Some(table) = supplemental_loot_table(key) else {
        return Vec::new();
    };
    if !super::config::add_loot_to_chests() {
        return Vec::new();
    }
    vec![LootTableAppend {
        table: table.into(),
        inherit_modifiers: false,
    }]
}

// Names are the released en_us translations. Models are vanilla placeholders
// until the original assets can be imported locally.
const INGREDIENTS: &[(&str, &str, &str)] = &[
    (
        "alexsmobs:shark_tooth",
        "Shark Tooth",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:centipede_leg",
        "Cave Centipede Leg",
        "minecraft:item/stick",
    ),
    (
        "alexsmobs:moose_antler",
        "Moose Antler",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:mimicream",
        "Mimicream",
        "minecraft:item/magma_cream",
    ),
    (
        "alexsmobs:soul_heart",
        "Soul Heart",
        "minecraft:item/ghast_tear",
    ),
    (
        "alexsmobs:spiked_scute",
        "Spiked Scute",
        "minecraft:item/turtle_scute",
    ),
    (
        "alexsmobs:guster_eye",
        "Guster Eye",
        "minecraft:item/ender_eye",
    ),
    (
        "alexsmobs:warped_muscle",
        "Warped Muscle",
        "minecraft:item/warped_fungus",
    ),
    (
        "alexsmobs:hemolymph_sac",
        "Hemolymph Sac",
        "minecraft:item/slime_ball",
    ),
    (
        "alexsmobs:dropbear_claw",
        "Dropbear Claw",
        "minecraft:item/rabbit_foot",
    ),
    (
        "alexsmobs:cachalot_whale_tooth",
        "Cachalot Whale Tooth",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:falconry_hood",
        "Falconry Hood",
        "minecraft:item/leather_helmet",
    ),
    (
        "alexsmobs:void_worm_mandible",
        "Void Worm Mandible",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:serrated_shark_tooth",
        "Serrated Shark Tooth",
        "minecraft:item/flint",
    ),
    (
        "alexsmobs:froststalker_horn",
        "Froststalker Horn",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:rocky_shell",
        "Rocky Shell",
        "minecraft:item/turtle_scute",
    ),
    (
        RABBIT_TEMPT_ITEM,
        "Mungal Spores",
        "minecraft:item/red_mushroom",
    ),
    ("alexsmobs:bison_fur", "Bison Fur", "minecraft:item/leather"),
    (
        "alexsmobs:lost_tentacle",
        "Lost Tentacle",
        "minecraft:item/ink_sac",
    ),
    ("alexsmobs:fish_bones", "Fish Bones", "minecraft:item/bone"),
    (
        "alexsmobs:skreecher_soul",
        "Skreecher Soul",
        "minecraft:item/ghast_tear",
    ),
    (
        "alexsmobs:elastic_tendon",
        "Elastic Tendon",
        "minecraft:item/string",
    ),
    (
        "alexsmobs:banana_slug_slime",
        "Banana Slug Slime",
        "minecraft:item/slime_ball",
    ),
];

const FIREPROOF_INGREDIENTS: &[(&str, &str, &str)] = &[
    (
        "alexsmobs:straddlite",
        "Straddlite",
        "minecraft:item/nether_brick",
    ),
    (
        "alexsmobs:straddle_helmet",
        "Straddlite Tack",
        "minecraft:item/netherite_helmet",
    ),
    (
        "alexsmobs:straddle_saddle",
        "Straddlite Saddle",
        "minecraft:item/saddle",
    ),
];

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_pre_use_living(reg, use_special_item)?;
    container_loot::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_tables(reg, supplemental_loot)?;
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(id, display_name, model) in INGREDIENTS {
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
    }
    // ServerEvents.java adds a separate priority-3 non-scared goal, not a breeding food.
    if super::config::bunfungus_transformation() {
        mob_ai::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_vanilla_tempt(reg, "minecraft:rabbit", RABBIT_TEMPT_ITEM, 3, 1.0, false)?;
    }
    let defaults = super::straddlite::fireproof_defaults()?;
    let fireproof = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_pre_use_ray(reg, vanilla_use)?;
    fireproof.add_item(
        reg,
        &Item {
            id: LAVA_BOTTLE,
            display_name: "Lava Bottle",
            carrier: "minecraft:paper",
            model: "minecraft:item/honey_bottle",
        },
        &lava_bottle_defaults()?,
    )?;
    for &(id, display_name, model) in FIREPROOF_INGREDIENTS {
        fireproof.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
            &defaults,
        )?;
    }
    Ok(())
}
