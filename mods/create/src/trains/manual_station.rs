//! The driver's held-key approach is an ephemeral navigation route, not a timetable.
use super::{
    carriage::Train,
    graph::TrackGraph,
    railway,
    save::RailwayData,
    schedule::Route,
    schedule_route,
    signal::SignalPlan,
    targeting::{Selection, directed_edge},
};
use moddedmc_api::{
    content::{Content, World},
    lifecycle,
};
use serde_json::json;
use std::collections::HashMap;

pub(super) struct Platforms<'a> {
    pub names: &'a HashMap<Selection, String>,
    pub docked: &'a HashMap<Selection, i32>,
}

struct Selected {
    stop: Selection,
    route: Route,
    forward: bool,
    revision: u64,
}

#[derive(Default)]
pub(super) struct DriverApproach {
    held: Option<Selected>,
    offered: Option<Selection>,
    next_offer: u64,
}
impl DriverApproach {
    /// One-ended trains approach forward even when reversing; a double-ended
    /// cab uses input, then its actual motion, then the controlling cab's facing.
    pub fn direction(
        &self,
        double_ended: bool,
        throttle: f64,
        speed: f64,
        cab_forward: bool,
    ) -> bool {
        self.held.as_ref().map_or_else(
            || {
                !double_ended
                    || if throttle != 0.0 {
                        throttle > 0.0
                    } else if speed != 0.0 {
                        speed > 0.0
                    } else {
                        cab_forward
                    }
            },
            |s| s.forward,
        )
    }
    pub fn cancel(&mut self) {
        if self.held.take().is_some() {
            self.next_offer = 0;
        }
    }
    pub fn route(&self, forward: bool) -> Option<&Route> {
        self.held
            .as_ref()
            .filter(|s| s.forward == forward)
            .map(|s| &s.route)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        world: World<'_>,
        content: Content,
        network: &RailwayData,
        graph: &TrackGraph,
        train: &Train,
        platforms: &Platforms<'_>,
        signals: &SignalPlan<'_>,
        forward: bool,
        braking: f64,
        rider: Option<i32>,
        held: bool,
    ) -> Option<(Selection, f64)> {
        let wheel = train.end_wheel(forward)?;
        if let Some(s) = &self.held {
            if held
                && s.forward == forward
                && s.revision == railway::revision()
                && platforms.names.contains_key(&s.stop)
                && s.route.admitted(graph, wheel, signals)
                && let Some(left) = s.route.remaining(graph, wheel)
            {
                return Some((s.stop.clone(), left));
            }
            self.cancel();
        }
        let now = world.game_time()?.max(0) as u64;
        if !held && now < self.next_offer {
            return None;
        }
        self.next_offer = now.saturating_add(5);
        let origin = wheel.directed(graph, !forward)?;
        let max = (1.5 * braking).max(32.0);
        let center = wheel.location(graph)?;
        let mut free: Vec<_> = platforms
            .names
            .keys()
            .filter(|s| !platforms.docked.contains_key(*s))
            .filter(|s| {
                // For a straight target its rail point is centered in this X/Z
                // block to within locate's 1/64 tolerance. Chords never exceed
                // travelled length. Curved stations are resolved from their segment.
                s.curve.is_some()
                    || (f64::from(s.target[0]) + 0.5 - center.x).abs() <= max + 1.0 / 64.0
                        && (f64::from(s.target[2]) + 0.5 - center.z).abs() <= max + 1.0 / 64.0
            })
            .filter_map(|s| Some((s, directed_edge(network, world, content, s)?)))
            .collect();
        free.sort_unstable_by_key(|(s, _)| {
            (s.target, s.front, s.curve.map(|c| (c.end, c.segment)))
        });
        let candidates: Vec<_> = free.iter().map(|(_, point)| *point).collect();
        let gauges = train.pathfinding_gauges();
        let bounds = signals.navigation_boundaries();
        let result = schedule_route::nearest_within(
            graph,
            origin,
            &candidates,
            |edge| super::runtime::permits_pathfinding(content, &edge.material, gauges),
            0,
            &|edge, a, b, _| {
                if bounds.cost(edge, a, b, &mut 0).is_finite() {
                    0.0
                } else {
                    f64::INFINITY
                }
            },
            (0.75 * braking)..=max,
        );
        let chosen = result.as_ref().map(|r| free[r.dest].0);
        if self.offered.as_ref() != chosen || (!held && now.is_multiple_of(40) && chosen.is_some())
        {
            announce(world, rider, chosen.and_then(|s| platforms.names.get(s)));
            self.offered = chosen.cloned();
        }
        let result = result.filter(|_| held)?;
        let (station, (_, end)) = free[result.dest];
        let left = result.cost;
        self.held = Some(Selected {
            stop: station.clone(),
            forward,
            revision: railway::revision(),
            route: Route::directed(result, end, !forward),
        });
        Some((station.clone(), left))
    }
}

fn announce(world: World<'_>, rider: Option<i32>, station: Option<&String>) {
    let (Some(rider), Some(entities), Ok(chat)) =
        (rider, crate::ENTITIES.get(), lifecycle::require())
    else {
        return;
    };
    entities.with_entity(world, rider, |entity| {
        let Some(player) = entity.as_player() else { return };
        let component = station.map_or_else(|| json!({"text":""}), |name|
          json!({"translate":"create.contraption.controls.approach_station","fallback":"Hold %1$s to approach %2$s",
              "with":[{"keybind":"key.jump"},{"text": name}]}));
        chat.send_component(player, &component.to_string(), true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trains::{graph::TrackNodeLocation, math::Vec3};

    #[test]
    fn approach_uses_actual_wheel_distance_including_both_braking_window_edges() {
        let mut graph = TrackGraph::default();
        let [a, b] = [0., 20.].map(|x| {
            TrackNodeLocation::from_world("minecraft:overworld", Vec3 { x, y: 64., z: 0. }, 0)
        });
        for node in [&a, &b] {
            graph.create_node_if_absent(
                node.clone(),
                Vec3 {
                    x: 0.,
                    y: 1.,
                    z: 0.,
                },
            );
        }
        assert!(graph.connect_nodes_with_curve(&a, &b, "create:track", None));
        let edge = graph.edge(&a, &b).unwrap();
        let search = |points: &[(&_, f64)]| {
            schedule_route::nearest_within(
                &graph,
                (edge, 2.),
                points,
                |_| true,
                0,
                &|_, _, _, _| 0.,
                3.0..=12.0,
            )
            .map(|r| (r.dest, r.cost))
        };
        assert_eq!(
            search(&[(edge, 2.99), (edge, 5.), (edge, 14.)]),
            Some((1, 3.))
        );
        assert_eq!(
            search(&[(edge, 4.99), (edge, 14.), (edge, 14.01)]),
            Some((1, 12.))
        );
        assert_eq!(search(&[(edge, 4.99), (edge, 14.01)]), None);
    }

    #[test]
    fn reverse_approach_requires_a_double_ended_body_and_uses_the_cab_at_rest() {
        let cab = DriverApproach::default();
        assert!(cab.direction(false, -1., -0.2, false));
        assert!(!cab.direction(true, -1., 0.2, true));
        assert!(!cab.direction(true, 0., -0.2, true));
        assert!(!cab.direction(true, 0., 0., false));
        assert!(cab.direction(true, 1., -0.2, false));
    }
}
