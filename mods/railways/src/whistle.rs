use moddedmc_api::{
    abi::SOUND_BLOCKS,
    content::{self, World},
    effects,
    entities::Entity,
    interaction::{UseMob, UseOnBlock, UseResult},
    mobs,
    services::create_tracks::TrainDispatch,
};
use serde::{Deserialize, Serialize};

pub(super) const ID: &str = "railways:conductor_whistle";

#[derive(Serialize, Deserialize)]
struct Binding {
    train: i32,
    conductor: [i8; 16],
    #[serde(default)]
    color: Option<i8>,
}

pub(super) fn bind(context: &mut UseMob<'_>, conductor: Entity<'_>) -> UseResult {
    let mut bind = || {
        let mobs = mobs::require().ok()?;
        let player = context.player?;
        let operator = mobs.uuid(conductor)?;
        let owner = mobs.uuid(player)?;
        let train = super::TRACKS
            .get()?
            .bind_operator(context.world, owner, operator)?;
        let binding = fastnbt::to_bytes(&Binding {
            train,
            conductor: operator.map(u8::cast_signed),
            color: Some(super::conductor::color(conductor)),
        })
        .ok()?;
        context.stack.set_data(&binding).then_some(())?;
        player.as_player()?.action_bar("Conductor Whistle bound");
        if let Some(view) = conductor.view() {
            sound(
                context.world,
                view.position,
                "create:peculiar_bell_use",
                0.5,
                1.1,
            );
        }
        Some(())
    };
    if bind().is_some() {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

pub(super) fn use_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    let mut dispatch = || {
        let binding: Binding = fastnbt::from_bytes(&context.stack.data()?).ok()?;
        let player = context.player?;
        let at = [context.position.x, context.position.y, context.position.z]
            .map(|axis| f64::from(axis) + 0.5);
        if context.sneaking {
            context.stack.set_data(&[]).then_some(())?;
            player.as_player()?.action_bar("Conductor Whistle cleared");
            sound(context.world, at, "create:controller_click", 1.0, 0.5);
            return Some(());
        }
        if !player.may_build() {
            return None;
        }
        let color = binding
            .color
            .and_then(|id| usize::try_from(id).ok())
            .and_then(|index| super::caps::COLORS.get(index))
            .map_or("red", |&(name, _)| name);
        let request = TrainDispatch {
            train: binding.train,
            owner: mobs::require().ok()?.uuid(player)?,
            operator: binding.conductor.map(i8::cast_unsigned),
            destination: context.position,
            yaw: player.view()?.yaw,
            flag_state: content::require()
                .ok()?
                .state(&format!("{ID}[color={color}]"))?,
        };
        super::TRACKS
            .get()?
            .dispatch_train(context.world, &request)
            .then_some(())?;
        player.as_player()?.action_bar("Conductor dispatched");
        sound(context.world, at, ID, 0.3, 1.0);
        sound(context.world, at, "create:controller_click", 1.0, 1.0);
        Some(())
    };
    if dispatch().is_some() {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

fn sound(world: World<'_>, position: [f64; 3], id: &str, volume: f32, pitch: f32) {
    if let Ok(effects) = effects::require() {
        effects.play_sound(world, position, id, SOUND_BLOCKS, volume, pitch);
    }
}
