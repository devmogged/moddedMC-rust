use moddedmc_api::{
    content,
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
}

pub(super) fn bind(context: &mut UseMob<'_>, conductor: Entity<'_>) -> UseResult {
    let mut bind = || {
        let mobs = mobs::require().ok()?;
        let player = context.player?;
        let conductor = mobs.uuid(conductor)?;
        let owner = mobs.uuid(player)?;
        let train = super::TRACKS
            .get()?
            .bind_operator(context.world, owner, conductor)?;
        let binding = fastnbt::to_bytes(&Binding {
            train,
            conductor: conductor.map(u8::cast_signed),
        })
        .ok()?;
        context.stack.set_data(&binding).then_some(())?;
        player.as_player()?.action_bar("Conductor Whistle bound");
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
        if context.sneaking {
            context.stack.set_data(&[]).then_some(())?;
            player.as_player()?.action_bar("Conductor Whistle cleared");
            return Some(());
        }
        if !player.may_build() {
            return None;
        }
        let request = TrainDispatch {
            train: binding.train,
            owner: mobs::require().ok()?.uuid(player)?,
            operator: binding.conductor.map(i8::cast_unsigned),
            destination: context.position,
            yaw: player.view()?.yaw,
            flag_state: content::require().ok()?.state(ID)?,
        };
        super::TRACKS
            .get()?
            .dispatch_train(context.world, &request)
            .then_some(())?;
        player.as_player()?.action_bar("Conductor dispatched");
        if let Ok(effects) = moddedmc_api::effects::require() {
            effects.play_sound(
                context.world,
                [context.position.x, context.position.y, context.position.z]
                    .map(|axis| f64::from(axis) + 0.5),
                "minecraft:block.note_block.flute",
                moddedmc_api::abi::SOUND_BLOCKS,
                0.3,
                1.0,
            );
        }
        Some(())
    };
    if dispatch().is_some() {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}
