//! Adult Cindervane's original flight and bite tracks key different bones.
use super::AnimationLayers;

fn steady(clip: &'static str) -> bool {
    matches!(clip, "flap" | "sprint_flap" | "fly_idle" | "glide")
}

/// Keep the same flight controller active before, during and after an airborne bite.
/// Other poses (including takeoff, landing, swimming and sleeping) keep their old path.
pub(super) fn active(
    primary: &'static str,
    base_flight: impl FnOnce() -> Option<&'static str>,
) -> Option<AnimationLayers> {
    let bite = matches!(primary, "bite_air" | "double_bite_air");
    if !bite && !steady(primary) {
        return None;
    }
    let flight = base_flight().filter(|base| steady(base))?;
    Some(AnimationLayers {
        flight: Some(if bite { flight } else { primary }),
        action: bite.then_some(primary),
        ..AnimationLayers::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn airborne_bite_does_not_replace_or_restart_the_flight_clip() {
        let flight = || Some("flap");
        let before = active("flap", flight).unwrap();
        let during = active("bite_air", flight).unwrap();
        let after = active("flap", flight).unwrap();
        assert_eq!(before, after);
        assert_eq!(before.flight, Some("flap"));
        assert_eq!(during.flight, before.flight);
        assert_eq!(before.action, None);
        assert_eq!(during.action, Some("bite_air"));
        assert_eq!(during.movement, None);
        assert_eq!(during.interaction, None);
        assert_eq!(
            active("double_bite_air", || Some("glide")).unwrap().flight,
            Some("glide")
        );
    }

    #[test]
    fn passive_falling_ground_bites_and_non_flight_states_keep_existing_behavior() {
        for pose in [
            "bite",
            "double_bite",
            "sleep",
            "sit",
            "swim",
            "takeoff",
            "landing",
            "falling",
            "magma_volley",
        ] {
            assert_eq!(
                active(pose, || panic!("must not query flight for {pose}")),
                None
            );
        }
        for base in [
            None,
            Some("falling"),
            Some("takeoff"),
            Some("landing"),
            Some("swim"),
        ] {
            assert_eq!(active("bite_air", || base), None);
        }
    }
    #[test]
    fn display_stack_preserves_flight_and_layers_each_air_bite_and_interaction() {
        use crate::appearance::Appearance;
        use crate::visuals::{RigLink, body_stack, layered_interaction};
        use fastnbt::Value;
        use std::collections::HashMap;

        fn custom(clip: &'static str, interaction: Option<&'static str>) -> HashMap<String, Value> {
            let animation = layered_interaction(
                "cindervane",
                clip,
                active(clip, || Some("flap")),
                interaction,
            );
            let link = RigLink {
                owner: 7,
                mount: 7,
                sneak_descends: false,
                dying: false,
                pitch_key: None,
                dive_hold: None,
                bank: None,
                beaming: false,
                beam_energy: None,
                meters: None,
            };
            let bytes = body_stack(
                "cindervane",
                animation,
                &Appearance::default(),
                link,
                false,
                0,
            );
            let stack: HashMap<String, Value> = fastnbt::from_bytes(&bytes).unwrap();
            let Value::Compound(components) = &stack["components"] else {
                panic!("no components")
            };
            let Value::Compound(data) = &components["minecraft:custom_data"] else {
                panic!("no rig metadata")
            };
            data.clone()
        }

        fn tracks(data: &HashMap<String, Value>) -> &HashMap<String, Value> {
            let Value::Compound(clips) = &data["moddedmc:rig_clips"] else {
                panic!("no controller tracks")
            };
            clips
        }
        let name = |clip: &str| Value::String(format!("animation.cindervane.{clip}"));
        let cruise = custom("flap", None);
        assert_eq!(
            tracks(&cruise),
            &HashMap::from([("flight".to_owned(), name("flap"))])
        );
        for bite in ["bite_air", "double_bite_air"] {
            let bite_data = custom(bite, None);
            assert_eq!(
                tracks(&bite_data),
                &HashMap::from([
                    ("flight".to_owned(), name("flap")),
                    ("cindervaneAction".to_owned(), name(bite)),
                ])
            );
            assert_eq!(bite_data["moddedmc:rig_clip"], name(bite));
            let with_hurt = custom(bite, Some("hurt"));
            assert_eq!(tracks(&with_hurt)["interaction"], name("hurt"));
            assert_eq!(tracks(&with_hurt)["flight"], name("flap"));
            assert_eq!(tracks(&with_hurt)["cindervaneAction"], name(bite));
        }
        assert_eq!(tracks(&custom("flap", None)), tracks(&cruise));
        let grounded = custom("bite", None);
        assert_eq!(
            tracks(&grounded),
            &HashMap::from([("movement".to_owned(), name("bite"))])
        );
    }
}
