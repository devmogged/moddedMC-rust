//! Basin heat requirements, including cold sources supplied by add-ons.
use moddedmc_api::{
    Pos,
    content::{self, World},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Heat {
    None,
    Heated,
    Superheated,
    Cooled,
    Frozen,
}

impl Heat {
    pub(crate) const fn allows(self, required: Self) -> bool {
        match required {
            Self::None => true,
            Self::Heated => matches!(self, Self::Heated | Self::Superheated),
            Self::Superheated => matches!(self, Self::Superheated),
            Self::Cooled => matches!(self, Self::Cooled | Self::Frozen),
            Self::Frozen => matches!(self, Self::Frozen),
        }
    }
}

pub(crate) fn at(world: World<'_>, pos: Pos) -> Heat {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut state) {
        return Heat::None;
    }
    use moddedmc_api::services::create_heat::Heat as Shared;
    if let Some(heat) = crate::addon_heat::declared_heat(state[0]) {
        return match heat {
            Shared::None | Shared::Smouldering => Heat::None,
            Shared::Fading | Shared::Kindled => Heat::Heated,
            Shared::Seething => Heat::Superheated,
            Shared::Cooled => Heat::Cooled,
            Shared::Frozen => Heat::Frozen,
        };
    }
    match crate::blaze_burner::heat_for_state(state[0]) {
        Some(crate::blaze_burner::Heat::Seething) => Heat::Superheated,
        Some(crate::blaze_burner::Heat::None | crate::blaze_burner::Heat::Smouldering) | None => {
            Heat::None
        }
        Some(_) => Heat::Heated,
    }
}

#[cfg(test)]
mod tests {
    use super::Heat;

    #[test]
    fn basin_heat_requirements_separate_hot_and_cold() {
        assert!(Heat::Superheated.allows(Heat::Heated));
        assert!(Heat::Frozen.allows(Heat::Cooled));
        assert!(Heat::Frozen.allows(Heat::Frozen));
        assert!(!Heat::Cooled.allows(Heat::Frozen));
        assert!(!Heat::Heated.allows(Heat::Cooled));
        assert!(!Heat::Cooled.allows(Heat::Heated));
        assert!(Heat::None.allows(Heat::None));
        assert!(Heat::Frozen.allows(Heat::None));
    }
}
