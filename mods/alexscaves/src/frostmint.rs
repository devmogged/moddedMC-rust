//! State predicates shared by Frostmint block behaviors.
use std::sync::OnceLock;

static MINT: OnceLock<[Option<u32>; 5]> = OnceLock::new();

pub(crate) fn is_mint(state: u32) -> bool {
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    MINT.get_or_init(|| {
        [
            "alexscaves:frostmint[type=bottom,waterlogged=false]",
            "alexscaves:frostmint[type=bottom,waterlogged=true]",
            "alexscaves:frostmint[type=top,waterlogged=false]",
            "alexscaves:frostmint[type=top,waterlogged=true]",
            "alexscaves:frostmint[type=double,waterlogged=false]",
        ]
        .map(|selector| content.state(selector))
    })
    .contains(&Some(state))
}
