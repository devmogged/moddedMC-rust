//! CMR uses its release-specific stack encoder to compile shared component ingredient guards.
use super::processing_output::ProcessingOutput;
use moddedmc_api::stacks::ItemStacks;
use moddedmc_processing_ingredients::ItemInput as Shared;
use serde_json::Value as Json;
use std::collections::HashSet;

fn encode(raw: &Json, stacks: ItemStacks) -> Option<Vec<u8>> {
    ProcessingOutput::parse(raw)?.encode(stacks)
}
pub(super) struct ItemInput(Shared);
impl ItemInput {
    pub fn parse(
        raw: &Json,
        tags: &impl Fn(&str) -> Option<Vec<String>>,
        stacks: ItemStacks,
    ) -> Option<Self> {
        Shared::parse_with(
            raw,
            tags,
            stacks,
            encode,
            moddedmc_processing_ingredients::unchanged_component,
        )
        .map(Self)
    }
    pub fn matches(&self, id: &str, saved: &[u8], stacks: ItemStacks) -> bool {
        self.0.matches(id, saved, stacks)
    }
    pub fn matching_defaults(&self, stacks: ItemStacks) -> Option<HashSet<String>> {
        self.0.matching_defaults(stacks, encode)
    }
}
