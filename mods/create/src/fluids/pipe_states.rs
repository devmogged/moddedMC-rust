//! Connection-state logic from Create 6.0.10 FluidPipeBlock.updateBlockState
//! and FluidPropagator.getStraightPipeAxis.

/// Vanilla direction order: down, up, north, south, west, east.
pub type OpenFaces = [bool; 6];

/// Recompute the directional properties of a regular fluid pipe.
/// The caller obtains the neighboring connectivity from the loaded world.
/// A bracketed pipe never changes its connections automatically.
pub fn update_block_state(
    previous: OpenFaces,
    preferred_direction: u8,
    ignored_direction: Option<u8>,
    can_connect: OpenFaces,
    has_bracket: bool,
) -> OpenFaces {
    if has_bracket {
        return previous;
    }

    let previous_count = previous.iter().filter(|&&open| open).count();
    let mut updated = previous;
    for face in 0..6u8 {
        if ignored_direction != Some(face) {
            updated[usize::from(face)] = can_connect[usize::from(face)];
        }
    }

    let mut connected_direction = None;
    for face in 0..6u8 {
        if !updated[usize::from(face)] {
            continue;
        }
        if connected_direction.is_some() {
            return updated;
        }
        connected_direction = Some(face);
    }

    if let Some(only_face) = connected_direction {
        updated[usize::from(only_face ^ 1)] = true;
        return updated;
    }

    if previous_count == 2 {
        return previous;
    }

    if preferred_direction < 6 {
        updated[usize::from(preferred_direction)] = true;
        updated[usize::from(preferred_direction ^ 1)] = true;
    }
    updated
}

/// FluidPropagator.getStraightPipeAxis: only *exactly* two open
/// opposite faces form a straight pipe. Indices are x=0, y=1, z=2.
pub fn straight_pipe_axis(open: OpenFaces) -> Option<u8> {
    if open.iter().filter(|&&v| v).count() != 2 {
        return None;
    }
    for (axis, face) in [(0u8, 4usize), (1, 0), (2, 2)] {
        if open[face] && open[face ^ 1] {
            return Some(axis);
        }
    }
    None
}
