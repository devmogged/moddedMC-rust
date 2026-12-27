use crate::abi;

pub(super) fn table() -> Option<&'static abi::SeededBlockBiomeV1> {
    // SAFETY: this exact published name and version declare the requested layout.
    unsafe { crate::require_interface::<abi::SeededBlockBiomeV1>(abi::SEEDED_BLOCK_BIOME, 1) }.ok()
}

pub(super) fn result(value: Option<i32>, raw: impl FnOnce() -> Option<bool>) -> Option<bool> {
    match value {
        None => raw(),
        Some(0) => Some(false),
        Some(1) => Some(true),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{abi, result};

    unsafe extern "C" fn probe(_: abi::WorldRef, pos: abi::Pos, _: abi::Str) -> i32 {
        pos.x
    }

    static FULL: abi::SeededBlockBiomeV1 = abi::SeededBlockBiomeV1 {
        size: size_of::<abi::SeededBlockBiomeV1>(),
        contains: probe,
    };

    #[test]
    fn no_usable_v1_uses_raw() {
        const ABSENT: &str = "test:seeded_biome_absent";
        const SHORT: &str = "test:seeded_biome_short";
        const V2_ONLY: &str = "test:seeded_biome_v2_only";
        static HEADER: usize = size_of::<usize>();
        let prefix = std::ptr::from_ref(&HEADER).cast();
        let full = std::ptr::from_ref(&FULL).cast();
        crate::cache_interface(SHORT, 1, prefix, HEADER);
        crate::cache_interface(V2_ONLY, 2, full, FULL.size);

        for key in [ABSENT, SHORT, V2_ONLY] {
            // SAFETY: these private test names have only the known static prefixes above.
            let found = unsafe { crate::require_interface::<abi::SeededBlockBiomeV1>(key, 1) };
            assert!(found.is_err());
            let value = found.ok().map(|_| unreachable!("no complete v1 table"));
            assert_eq!(result(value, || Some(true)), Some(true));
            assert_eq!(result(value, || None), None);
        }
    }

    #[test]
    fn complete_v1_distinguishes_match_mismatch_and_unavailable() {
        const PRESENT: &str = "test:seeded_biome_v1_present";
        assert_eq!(abi::SEEDED_BLOCK_BIOME, "moddedmc:seeded_block_biome");
        crate::cache_interface(PRESENT, 1, std::ptr::from_ref(&FULL).cast(), FULL.size);
        // SAFETY: PRESENT identifies our complete, immutable FULL table.
        let v1 = unsafe { crate::require_interface::<abi::SeededBlockBiomeV1>(PRESENT, 1) };
        let v1 = v1.expect("complete table is present");
        for (x, expected) in [(1, Some(true)), (0, Some(false)), (-1, None), (5, None)] {
            let pos = abi::Pos { x, y: 0, z: 0 };
            // SAFETY: the probe ignores the world and selector, and uses only the coordinate.
            let value = unsafe { (v1.contains)(std::ptr::null(), pos, "test:biome".into()) };
            assert_eq!(
                result(Some(value), || panic!("must not fall back")),
                expected
            );
        }
    }
}
