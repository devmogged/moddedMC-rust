use moddedmc_api::{
    Command,
    stacks::{self, ItemDisplay, ItemDisplayAlternative},
};
use std::sync::atomic::{AtomicI32, Ordering};

static DISPLAY: AtomicI32 = AtomicI32::new(0);

pub(super) fn command(tag: u64, command: Command<'_>) -> i32 {
    let (Some(player), Ok(displays), Ok(interpolation)) = (
        command.player,
        stacks::require_displays(),
        stacks::require_item_interpolation(),
    ) else {
        return 0;
    };
    let result = player.with_entity_context(|world, entity| {
        let Some(view) = entity.view() else {
            return false;
        };
        let mut position = view.position;
        position[1] += 2.;
        let mut pose = ItemDisplay {
            position,
            rotation: [0., 0., 0., 1.],
            scale: 1.,
            context: 0,
            interpolation: 1,
        };
        let id = DISPLAY.load(Ordering::Relaxed);
        match tag {
            8 | 12 => {
                let Ok(mut stack) = fastnbt::to_bytes(&fastnbt::nbt!({
                    "id": "minecraft:paper",
                    "count": 1i32,
                    "components": {"minecraft:custom_data": {"fixture": "keep"}},
                })) else {
                    return false;
                };
                if tag == 12 {
                    let Ok(alternatives) = stacks::require_item_display_alternatives() else {
                        return false;
                    };
                    let preference = "abi_native_entity:show_custom_pose";
                    let mut alternative = ItemDisplayAlternative {
                        translation: [0., 0.125, 0.],
                        rotation: [0., 1., 0., 0.],
                        scale: 0.5,
                        context: 8,
                    };
                    let Some(decorated) = alternatives.decorate(&stack, preference, &alternative)
                    else {
                        return false;
                    };
                    alternative.rotation = [f32::NAN, 0., 0., 0.];
                    let rejected = alternatives
                        .decorate(&stack, preference, &alternative)
                        .is_none();
                    moddedmc_api::info(&format!(
                        "abi_item_display invalid alternative rejected={rejected}"
                    ));
                    if !rejected {
                        return false;
                    }
                    stack = decorated;
                }
                let Some(id) = displays.spawn_item(world, &stack, &pose) else {
                    return false;
                };
                DISPLAY.store(id, Ordering::Relaxed);
                moddedmc_api::info("abi_item_display spawned");
                true
            }
            9 => {
                pose.rotation = [0., 1., 0., 0.];
                let invalid = interpolation.update(world, id, &pose, -1)
                    || interpolation.update(world, id, &pose, 1201);
                let valid = interpolation.update(world, id, &pose, 2);
                moddedmc_api::info(&format!(
                    "abi_item_display update={valid} invalid={invalid}"
                ));
                !invalid
            }
            10 => {
                displays.remove(world, id);
                let stale = interpolation.update(world, id, &pose, 2);
                moddedmc_api::info(&format!("abi_item_display stale={stale}"));
                !stale
            }
            _ => false,
        }
    });
    i32::from(result == Some(true))
}
