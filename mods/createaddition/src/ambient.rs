use moddedmc_api::{
    Pos,
    block_entity_presentation::{self, Presentation},
    content::World,
};
use std::sync::OnceLock;

static PRESENTATION: OnceLock<Presentation> = OnceLock::new();
const TRACKING_DISTANCE: u16 = 24;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Source {
    Dynamo(f32),
    Tesla,
    Charge(f32),
}

pub(crate) const DYNAMO: Source = Source::Dynamo(1.);

pub(crate) fn init() {
    if let Ok(presentation) = block_entity_presentation::require() {
        let _ = PRESENTATION.set(presentation);
    }
}

pub(crate) fn update(
    world: World<'_>,
    pos: Pos,
    current: &mut Option<Source>,
    next: Option<Source>,
) {
    let next = next.filter(|_| crate::config::get().audio_enabled);
    if *current == next {
        return;
    }
    let Some(presentation) = PRESENTATION.get() else {
        return;
    };
    let snapshot = next.map_or_else(String::new, |source| {
        let (sound, pitch, gain) = match source {
            Source::Dynamo(pitch) => ("createaddition:electric_motor_buzz", pitch, 0.75),
            Source::Tesla => ("createaddition:electric_charge", 1., 1.),
            Source::Charge(pitch) => ("createaddition:electric_charge", pitch, 0.2),
        };
        serde_json::json!({"ambient_loop": {"sound": sound, "pitch": pitch, "gain": gain}})
            .to_string()
    });
    if presentation.publish(world, pos, TRACKING_DISTANCE, &snapshot) {
        *current = next;
    }
}
