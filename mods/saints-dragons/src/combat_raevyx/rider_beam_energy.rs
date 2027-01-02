#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RiderBeamEnergy(u32, bool);

impl RiderBeamEnergy {
    pub(crate) fn observed(
        registered: Option<i32>,
        seated: Option<i32>,
        unit: f32,
    ) -> Option<Self> {
        // A detached/stale owner or missing data must not produce a fake full or empty HUD.
        if registered.is_none() || registered != seated || !(0.0..=1.0).contains(&unit) {
            return None;
        }
        Some(Self(
            if unit == 0.0 {
                0.0_f32.to_bits()
            } else {
                unit.to_bits()
            },
            false,
        ))
    }

    pub(crate) fn with_secondary(self, secondary: bool) -> Self {
        Self(self.0, secondary)
    }

    pub(crate) fn secondary(self) -> bool {
        self.1
    }

    pub(crate) fn unit(self) -> f32 {
        f32::from_bits(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::RiderBeamEnergy;

    #[test]
    fn actual_seated_owner_gets_exact_server_fraction_including_full_and_empty() {
        for bits in [
            0.0_f32.to_bits(),
            1.0_f32.to_bits(),
            0.217_f32.to_bits(),
            0.999_1_f32.to_bits(),
        ] {
            let x = f32::from_bits(bits);
            assert_eq!(
                RiderBeamEnergy::observed(Some(9), Some(9), x)
                    .unwrap()
                    .unit()
                    .to_bits(),
                bits
            );
        }
        assert_eq!(
            RiderBeamEnergy::observed(Some(9), Some(9), -0.0),
            RiderBeamEnergy::observed(Some(9), Some(9), 0.0)
        );
    }

    #[test]
    fn handed_off_mode_is_canonical_and_does_not_change_energy() {
        let sample = RiderBeamEnergy::observed(Some(5), Some(5), 0.5).unwrap();
        assert!(!sample.secondary());
        let secondary = sample.with_secondary(true);
        assert!(secondary.secondary());
        assert_eq!(secondary.unit().to_bits(), sample.unit().to_bits());
        assert_ne!(sample, secondary); // changing mode causes a body metadata refresh even at constant energy
    }

    #[test]
    fn wrong_or_missing_rider_and_invalid_fraction_are_absent_instead_of_guessing() {
        for pair in [
            (None, None),
            (Some(9), None),
            (None, Some(9)),
            (Some(8), Some(9)),
        ] {
            assert!(RiderBeamEnergy::observed(pair.0, pair.1, 1.0).is_none());
        }
        for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.01, 1.01] {
            assert!(RiderBeamEnergy::observed(Some(9), Some(9), x).is_none());
        }
    }
}
