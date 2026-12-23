//! The two authored cannon parts, posed around the separate original pivots.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{Pos, content::World, stacks::ItemDisplay};

use crate::{
    display_model::ModelDisplay,
    steam_engine::{compose, rotate_vector, spin},
};

use super::storage::Feed;

const CONNECTOR: &str = "create:moddedmc/parts/schematicannon/connector";
const PIPE: &str = "create:moddedmc/parts/schematicannon/pipe";
const HALF_TURN: f32 = std::f32::consts::PI;

#[derive(Default)]
struct Barrel {
    idle_yaw: f32,
    connector: ModelDisplay,
    pipe: ModelDisplay,
    last_connector: Option<ItemDisplay>,
    last_pipe: Option<ItemDisplay>,
}

type Barrels = HashMap<(usize, Pos), Barrel>;
static BARRELS: LazyLock<Mutex<Barrels>> = LazyLock::new(Mutex::default);

pub(super) fn placement_yaw(yaw: f32, sneaking: bool) -> f32 {
    let facing = yaw + if sneaking { 180.0 } else { 0.0 };
    let step = (facing * 16.0 / 360.0 + 0.5).floor() as i32;
    (step.wrapping_neg() & 15) as f32 * 22.5
}

fn angles(cannon: Pos, target: Option<[i32; 3]>, idle_yaw: f32) -> [f32; 2] {
    let Some([x, y, z]) = target else {
        return [idle_yaw, 40.0];
    };
    let [x, y, z] = [
        f64::from(x) - f64::from(cannon.x),
        f64::from(y) - f64::from(cannon.y),
        f64::from(z) - f64::from(cannon.z),
    ];
    let horizontal = (x.mul_add(x, z * z) as f32).sqrt();
    [
        x.atan2(z).to_degrees() as f32,
        (f64::from(horizontal)
            .atan2(3.0 * y + f64::from(2.0 * horizontal))
            .to_degrees()
            + 10.0) as f32,
    ]
}

fn recoil_ticks(now: i64, feed: &Feed) -> i64 {
    feed.flights
        .iter()
        .filter(|shot| now < shot.arrives.saturating_sub(1))
        .map(|shot| {
            11_i64
                .saturating_sub(now.saturating_sub(shot.launched))
                .clamp(0, 11)
        })
        .max()
        .unwrap_or_default()
}

fn poses(cannon: Pos, [yaw, pitch]: [f32; 2], recoil: i64) -> [ItemDisplay; 2] {
    let center = [cannon.x, cannon.y, cannon.z].map(|v| f64::from(v) + 0.5);
    let turn = spin(1, (yaw + 90.0).to_radians());
    let lift = spin(2, pitch.to_radians());
    let pipe = compose(turn, lift);
    // Models arrive centered on the item origin. The connector pivots on
    // the central Y axis; the pipe pitches around the higher hinge at 15/16.
    let hinge = 7.0 / 16.0;
    let displaced = rotate_vector(pipe, [0.0, -hinge - recoil as f32 / 100.0, 0.0]);
    let connector = ItemDisplay {
        position: center,
        rotation: compose(turn, spin(1, HALF_TURN)),
        scale: 1.0,
        context: 0,
        interpolation: 1,
    };
    let mut position = std::array::from_fn(|i| center[i] + f64::from(displaced[i]));
    position[1] += f64::from(hinge);
    [
        connector,
        ItemDisplay {
            position,
            rotation: compose(pipe, spin(1, HALF_TURN)),
            ..connector
        },
    ]
}

fn show_part(
    world: World<'_>,
    id: &str,
    actor: &mut ModelDisplay,
    last: &mut Option<ItemDisplay>,
    pose: ItemDisplay,
) {
    if *last != Some(pose) {
        actor.show_exterior_interpolated(world, id, &pose, 1);
        *last = actor.entity_id().map(|_| pose);
    }
}

impl Barrel {
    fn draw(&mut self, world: World<'_>, pos: Pos, now: i64, feed: &Feed) {
        let [connector, pipe] = poses(
            pos,
            angles(pos, feed.aim, self.idle_yaw),
            recoil_ticks(now, feed),
        );
        show_part(
            world,
            CONNECTOR,
            &mut self.connector,
            &mut self.last_connector,
            connector,
        );
        show_part(world, PIPE, &mut self.pipe, &mut self.last_pipe, pipe);
    }
}

pub(super) fn loaded(world: World<'_>, pos: Pos, yaw: f32, now: i64, feed: &Feed) {
    let mut all = BARRELS.lock().unwrap_or_else(PoisonError::into_inner);
    let barrel = all.entry((world.id(), pos)).or_default();
    barrel.idle_yaw = yaw;
    barrel.draw(world, pos, now, feed);
}

pub(super) fn draw(world: World<'_>, pos: Pos, now: i64, feed: &Feed) {
    if let Some(barrel) = BARRELS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_mut(&(world.id(), pos))
    {
        barrel.draw(world, pos, now, feed);
    }
}

pub(super) fn clear(world: World<'_>, pos: Pos) {
    if let Some(mut barrel) = BARRELS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(world.id(), pos))
    {
        barrel.connector.clear(world);
        barrel.pipe.clear(world);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANNON: Pos = Pos {
        x: 14,
        y: 151,
        z: 12,
    };

    #[test]
    fn placement_rounds_to_the_nearest_sixteenth_then_flips_when_sneaking() {
        for (yaw, idle, flipped) in [
            (45.0, 315.0, 135.0),
            (-45.0, 45.0, 225.0),
            (11.24, 0.0, 180.0),
            (11.25, 337.5, 157.5),
        ] {
            assert_eq!(placement_yaw(yaw, false), idle);
            assert_eq!(placement_yaw(yaw, true), flipped);
        }
    }

    #[test]
    fn pipe_recoils_down_its_aim_without_moving_the_connector() {
        let aim = angles(CANNON, Some([14, 151, 41]), 315.0);
        assert!((aim[1] - 36.565_05).abs() < 1e-4);
        let [connector, rested] = poses(CANNON, aim, 0);
        let [fixed, fired] = poses(CANNON, aim, 11);
        assert_eq!(connector, fixed);
        assert_eq!(rested.rotation, fired.rotation);
        let dx = fired.position[0] - rested.position[0];
        let dy = fired.position[1] - rested.position[1];
        let dz = fired.position[2] - rested.position[2];
        assert!(dz < 0.0 && dy < 0.0 && dx.abs() < 1e-6);
        assert!((dx.hypot(dy).hypot(dz) - 0.11).abs() < 1e-6);
    }
}
