//! Locate real cargo pages for the ordinary remembered search. Existing
//! physical slots and paid page transactions remain authoritative.
use super::{Bag, Context, Owner, PAGE_SIZE, UPGRADES, World, item_id, processing, templates};
use sophisticated_template_data::SearchSettings;

#[derive(Clone, Copy)]
enum Term<'a> {
    Name(&'a str),
    Namespace(&'a str),
    Tooltip(&'a str),
}

pub(super) fn ordinary_context(ctx: Context) -> bool {
    ctx.page < UPGRADES
        && ctx.parent.is_none()
        && ctx.link.is_none()
        && ctx.placed.is_none()
        && ctx.guest_holder.is_none()
        && ctx.infinity == 0
        && !ctx.admin
}

fn ordinary_bag(bag: &Bag) -> bool {
    bag.valid()
        && bag.items.len() > PAGE_SIZE
        && bag.infinity() == 0
        && !bag.has_inception()
        && bag.captured_mobs.is_empty()
        && bag.pending_void.is_empty()
        && bag.pending_compact.is_empty()
        && !processing::has_void(bag)
        && !processing::has_insert_compaction(bag)
}

// The original screen combines all space-separated hover-name, namespace and
// visible-tooltip terms. Route only bounded ASCII queries using the existing
// en_us native resolver; unsupported or unresolved terms retain local search.
fn pages_with<T>(
    items: &[Option<T>],
    phrase: &str,
    mut matches: impl FnMut(&T, &[Term<'_>]) -> Option<bool>,
) -> Option<Vec<u8>> {
    if !SearchSettings::valid(phrase) || !phrase.is_ascii() {
        return None;
    }
    let count = u8::try_from(items.len().div_ceil(PAGE_SIZE)).ok()?;
    if count > UPGRADES {
        return None;
    }
    let normalized = phrase.trim_matches(' ').to_ascii_lowercase();
    if normalized.is_empty() {
        return Some((0..count).collect());
    }
    let terms: Vec<_> = normalized
        .split(' ')
        .filter(|term| !term.is_empty())
        .map(|term| {
            if let Some(namespace) = term.strip_prefix('@') {
                Term::Namespace(namespace)
            } else if let Some(tooltip) = term.strip_prefix('#') {
                Term::Tooltip(tooltip)
            } else {
                Term::Name(term)
            }
        })
        .collect();
    let mut pages = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let Some(item) = item else { continue };
        if matches(item, &terms)? {
            let page = u8::try_from(index / PAGE_SIZE).ok()?;
            if pages.last() != Some(&page) {
                pages.push(page);
            }
        }
    }
    Some(pages)
}

fn matches_with(
    terms: &[Term<'_>],
    mut namespace: impl FnMut() -> Option<String>,
    mut text: impl FnMut(bool) -> Option<String>,
) -> Option<bool> {
    let (mut name, mut details, mut ns) = (None, None, None);
    for term in terms {
        let yes = match *term {
            Term::Name(needle) => {
                if name.is_none() {
                    name = Some(text(false)?.to_lowercase());
                }
                name.as_ref()?.contains(needle)
            }
            Term::Namespace(needle) => {
                if needle.is_empty() {
                    true
                } else {
                    if ns.is_none() {
                        ns = Some(namespace()?);
                    }
                    ns.as_ref()?.contains(needle)
                }
            }
            Term::Tooltip(needle) => {
                if details.is_none() {
                    details = Some(text(true)?.to_lowercase());
                }
                details.as_ref()?.lines().any(|line| line.contains(needle))
            }
        };
        if !yes {
            return Some(false);
        }
    }
    Some(true)
}

pub(super) fn eligible(bag: &Bag, world: World<'_>, owner: Owner) -> bool {
    ordinary_bag(bag)
        && bag
            .settings
            .search
            .remembers(|| templates::remember_for(world, owner.uuid))
}

pub(super) fn remembered(bag: &Bag, world: World<'_>, owner: Owner) -> Option<Vec<u8>> {
    if !eligible(bag, world, owner) {
        return None;
    }
    let text = moddedmc_api::text_localization::require_stack_text().ok();
    pages_with(&bag.items, &bag.settings.search.phrase, |raw, terms| {
        matches_with(
            terms,
            || item_id(raw)?.split_once(':').map(|(ns, _)| ns.to_owned()),
            |details| text?.resolve(raw, details),
        )
    })
}

pub(super) fn first(bag: &Bag, world: World<'_>, owner: Owner) -> Option<u8> {
    remembered(bag, world, owner).map(|pages| pages.first().copied().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered_terms_select_real_page_indices_without_compacting_slots() {
        let mut items = vec![None; 120];
        items[2] = Some(("minecraft", "Route Gem A", "Warm proof"));
        items[46] = Some(("minecraft", "Decoy Iron", "Wrong color"));
        items[92] = Some(("minecraft", "Route Gem B", "Warm proof"));
        let before = items.clone();
        let pages = |phrase| {
            pages_with(&items, phrase, |item, terms| {
                matches_with(
                    terms,
                    || Some(item.0.to_owned()),
                    |details| Some((if details { item.2 } else { item.1 }).to_owned()),
                )
            })
        };
        assert_eq!(pages("Gem B"), Some(vec![2]));
        assert_eq!(pages(" ROUTE  @mine #warm "), Some(vec![0, 2]));
        assert_eq!(pages("Decoy"), Some(vec![1]));
        assert_eq!(pages("Route #wrong"), Some(vec![]));
        assert_eq!(pages(""), Some(vec![0, 1, 2]));
        assert_eq!(pages("Routé"), None);
        assert_eq!(items, before);
    }

    #[test]
    fn unresolved_text_or_out_of_range_query_keeps_existing_local_search() {
        let mut items = vec![None; 120];
        items[93] = Some(());
        assert_eq!(pages_with(&items, "gem", |_, _| None), None);
        assert_eq!(
            pages_with(&items, &"a".repeat(257), |_, _| Some(true)),
            None
        );
        assert_eq!(pages_with(&items, " ", |_, _| None), Some(vec![0, 1, 2]));
    }
}
