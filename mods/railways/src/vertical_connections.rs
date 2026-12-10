use std::collections::HashSet;

use moddedmc_api::{
    Pos,
    content::{self, BlockUpdate, Content, ContentEvent, World},
};

pub(super) const CONNECTIONS: [&str; 4] = ["", ",joined=both", ",joined=up", ",joined=down"];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Column<'a> {
    block: &'a str,
    orientation: &'a str,
    up: [i32; 3],
}

impl Column<'_> {
    fn describe(selector: &str) -> Option<Column<'_>> {
        let (block, properties) = selector.strip_suffix(']')?.split_once('[')?;
        if !block.starts_with("railways:")
            || !(block.ends_with("locometal_pillar") || block.ends_with("locometal_smokebox"))
        {
            return None;
        }
        let orientation = properties
            .split(',')
            .find(|property| property.starts_with("axis=") || property.starts_with("facing="))?;
        let up = match orientation {
            "axis=x" | "facing=east" => [1, 0, 0],
            "facing=west" => [-1, 0, 0],
            "axis=y" | "facing=up" => [0, 1, 0],
            "facing=down" => [0, -1, 0],
            "axis=z" | "facing=north" => [0, 0, -1],
            "facing=south" => [0, 0, 1],
            _ => return None,
        };
        Some(Column {
            block,
            orientation,
            up,
        })
    }

    fn neighbors(self, pos: Pos) -> [Pos; 2] {
        let [x, y, z] = self.up;
        [1, -1].map(|sign| Pos {
            x: pos.x.saturating_add(sign * x),
            y: pos.y.saturating_add(sign * y),
            z: pos.z.saturating_add(sign * z),
        })
    }

    fn update(
        self,
        world: World<'_>,
        content: Content,
        pos: Pos,
        current: u32,
    ) -> Option<BlockUpdate> {
        let mut neighbors = [content::UNLOADED_STATE; 2];
        let _ = world.read(&self.neighbors(pos), &mut neighbors);
        let [up, down] = neighbors.map(|state| {
            content
                .describe_state(state)
                .as_deref()
                .and_then(Column::describe)
                .is_some_and(|column| column == self)
        });
        let tile = match (up, down) {
            (false, false) => 0,
            (true, true) => 1,
            (true, false) => 2,
            (false, true) => 3,
        };
        let suffix = CONNECTIONS[tile];
        let state = content.state(&format!("{}[{}{suffix}]", self.block, self.orientation))?;
        (state != current).then_some(BlockUpdate {
            position: pos,
            state,
            flags: content::UPDATE_CLIENTS,
        })
    }
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Ok(content) = content::require() else {
        return;
    };
    let mut refresh = HashSet::new();
    for event in events {
        if !matches!(
            event.reason,
            content::STATE_CHANGED
                | content::MOVED_STATE_CHANGED
                | content::LOADED
                | content::UNLOADED
        ) {
            continue;
        }
        let before = (event.reason != content::LOADED && event.previous != event.state)
            .then(|| content.describe_state(event.previous))
            .flatten();
        let after = (event.reason != content::UNLOADED)
            .then(|| content.describe_state(event.state))
            .flatten();
        let before = before.as_deref().and_then(Column::describe);
        let after = after.as_deref().and_then(Column::describe);
        if before == after
            && matches!(
                event.reason,
                content::STATE_CHANGED | content::MOVED_STATE_CHANGED
            )
        {
            continue;
        }
        for column in before.into_iter().chain(after) {
            refresh.insert(event.position);
            refresh.extend(column.neighbors(event.position));
        }
    }
    let updates: Vec<_> = refresh
        .into_iter()
        .filter_map(|pos| {
            let mut state = [content::UNLOADED_STATE];
            if !world.read(&[pos], &mut state) {
                return None;
            }
            let name = content.describe_state(state[0])?;
            Column::describe(&name)?.update(world, content, pos, state[0])
        })
        .collect();
    if !updates.is_empty() {
        let _ = world.write(&updates);
    }
}

/// Compensate for the half turn applied to baked item-display geometry.
pub(super) fn display_orientation(x: i16, y: i16) -> [f32; 4] {
    let (sx, cx) = (-f32::from(x).to_radians() * 0.5).sin_cos();
    let (sy, cy) = (-f32::from(y).to_radians() * 0.5).sin_cos();
    [sy * sx, cy * cx, cy * sx, -sy * cx]
}
