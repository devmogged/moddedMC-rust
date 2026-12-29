use super::*;
use crate::{Stack, fluid_storage, task::Ingredient};

fn connected_intermediates<'a>(
    root: usize,
    count: usize,
    layouts: impl Iterator<Item = &'a Layout<Resource>> + Clone,
) -> bool {
    super::connected_intermediates(root, count, layouts, |_, _| None, false, None)
}

fn fluid(id: &str) -> Resource {
    Resource::Fluid(fluid_storage::Resource::vanilla(id))
}
fn stage(input: Resource, output: Resource) -> Layout<Resource> {
    Layout {
        external: true,
        ingredients: vec![Ingredient {
            amount: 1,
            inputs: vec![input],
        }],
        outputs: vec![(output, 1)],
        byproducts: vec![],
    }
}

#[test]
fn admission_follows_a_component_preserving_item_between_measured_stages() {
    let marked = |variant| {
        use fastnbt::Value;
        let stack = Stack::of("minecraft:stick").unwrap();
        let mut nbt: crate::settings::Compound = fastnbt::from_bytes(&stack.raw).unwrap();
        nbt.insert(
            "components".into(),
            Value::Compound(std::collections::HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(std::collections::HashMap::from([(
                    "PatternSeal".into(),
                    Value::Int(variant),
                )])),
            )])),
        );
        Resource::Item(Stack::parse(&fastnbt::to_bytes(&nbt).unwrap()).unwrap())
    };
    let mut middle = stage(marked(11), fluid("minecraft:water"));
    let first = stage(fluid("minecraft:lava"), marked(11));
    let last = stage(
        fluid("minecraft:water"),
        Resource::Item(Stack::of("minecraft:water_bucket").unwrap()),
    );
    assert!(connected_intermediates(
        2,
        3,
        [&first, &middle, &last].into_iter()
    ));
    middle.ingredients[0].inputs[0] = marked(12);
    assert!(!connected_intermediates(
        2,
        3,
        [&first, &middle, &last].into_iter()
    ));
}

#[test]
fn links_three_external_providers_by_exact_intermediates_not_listing_order() {
    let water = fluid("minecraft:water");
    let lava = fluid("minecraft:lava");
    let honey = fluid("create:honey");
    let result = Resource::Item(Stack::of("minecraft:water_bucket").unwrap());
    let mut layouts = [
        stage(water.clone(), result),
        stage(honey, lava.clone()),
        stage(lava, water.clone()),
    ];
    assert!(connected_intermediates(0, 3, layouts.iter()));
    let Resource::Fluid(typed) = &mut layouts[0].ingredients[0].inputs[0] else {
        unreachable!()
    };
    typed
        .components
        .insert("test:variant".into(), fastnbt::Value::Int(1));
    assert!(!connected_intermediates(0, 3, layouts.iter()));
}

#[test]
fn competing_producers_fuzzy_links_and_cycles_are_not_paid() {
    let a = fluid("minecraft:water");
    let b = fluid("minecraft:lava");
    let stock = fluid("create:honey");
    let result = Resource::Item(Stack::of("minecraft:bucket").unwrap());
    let root = stage(a.clone(), result);
    let first = stage(stock.clone(), a.clone());
    let duplicate = stage(b.clone(), a.clone());
    assert!(!connected_intermediates(
        0,
        3,
        [&root, &first, &duplicate].into_iter()
    ));
    let mut alternative = root.clone();
    alternative.ingredients[0].inputs.push(stock.clone());
    assert!(!connected_intermediates(
        0,
        2,
        [&alternative, &first].into_iter()
    ));
    let cycle_a = stage(b.clone(), a.clone());
    let cycle_b = stage(a, b);
    assert!(!connected_intermediates(
        0,
        3,
        [&root, &cycle_a, &cycle_b].into_iter()
    ));
}

#[test]
fn selected_alternatives_can_split_between_initial_stock_and_a_typed_dependency() {
    let coal = Resource::Item(Stack::of("minecraft:coal").unwrap());
    let charcoal = Resource::Item(Stack::of("minecraft:charcoal").unwrap());
    let torch = Resource::Item(Stack::of("minecraft:torch").unwrap());
    let mut root = stage(coal.clone(), torch);
    root.external = false;
    root.ingredients[0].inputs.push(charcoal.clone());
    let child = stage(fluid("minecraft:lava"), charcoal.clone());
    let layouts = [&root, &child];
    let chosen = [(coal.clone(), 1), (charcoal.clone(), 1)];
    assert!(super::connected_intermediates(
        0,
        2,
        layouts.into_iter(),
        |consumer, index| (consumer == 0 && index == 0).then_some(chosen.as_slice()),
        false,
        None,
    ));
    // A permitted but unallocated output is not an edge.
    let unchosen = [(coal.clone(), 2)];
    assert!(!super::connected_intermediates(
        0,
        2,
        layouts.into_iter(),
        |consumer, index| (consumer == 0 && index == 0).then_some(unchosen.as_slice()),
        false,
        None,
    ));
    let absent = Resource::Item(Stack::of("minecraft:iron_ingot").unwrap());
    let wrong = [(coal, 1), (absent, 1)];
    assert!(!super::connected_intermediates(
        0,
        2,
        layouts.into_iter(),
        |consumer, index| (consumer == 0 && index == 0).then_some(wrong.as_slice()),
        false,
        None,
    ));
    assert!(!super::connected_intermediates(
        0,
        3,
        [&root, &child, &child].into_iter(),
        |consumer, index| (consumer == 0 && index == 0).then_some(chosen.as_slice()),
        false,
        None,
    ));
}

#[test]
fn two_independently_paid_returns_join_only_at_the_exact_root_pattern() {
    let water = fluid("minecraft:water");
    let lava = fluid("minecraft:lava");
    let seal = Resource::Item(Stack::of("minecraft:stick").unwrap());
    let mut root = stage(
        water.clone(),
        Resource::Item(Stack::of("minecraft:water_bucket").unwrap()),
    );
    root.ingredients.push(Ingredient {
        amount: 1,
        inputs: vec![seal.clone()],
    });
    let first = stage(fluid("create:honey"), seal);
    let second = stage(lava, water);
    assert!(connected_intermediates(
        1,
        3,
        [&first, &root, &second].into_iter()
    ));
}

struct CoproductGraph<const N: usize>([Layout<Resource>; N]);

impl<const N: usize> crate::task::Repository<Resource> for CoproductGraph<N> {
    fn by_output(&self, key: &Resource) -> Vec<usize> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(index, layout)| {
                output_amount(layout, key)
                    .is_some_and(|amount| amount > 0)
                    .then_some(index)
            })
            .collect()
    }

    fn layout(&self, pattern: usize) -> &Layout<Resource> {
        &self.0[pattern]
    }
}

fn coproduct_task() -> Result<(Task<Resource>, [Resource; 3]), &'static str> {
    let item = |id| Stack::of(id).map(Resource::Item).ok_or("item");
    let first_input = item("minecraft:iron_nugget")?;
    let second_input = item("minecraft:gold_nugget")?;
    let first_item = item("minecraft:amethyst_shard")?;
    let second_item = item("minecraft:quartz")?;
    let result = item("minecraft:emerald")?;
    let water = fluid("minecraft:water");
    let mut root = stage(first_item.clone(), result.clone());
    root.ingredients.extend([
        Ingredient {
            amount: 1,
            inputs: vec![second_item.clone()],
        },
        Ingredient {
            amount: 1_000,
            inputs: vec![water.clone()],
        },
        Ingredient {
            amount: 1_000,
            inputs: vec![water.clone()],
        },
    ]);
    let mut first = stage(first_input.clone(), first_item.clone());
    first.outputs.push((water.clone(), 1_000));
    let mut second = stage(second_input.clone(), second_item.clone());
    second.outputs.push((water.clone(), 1_000));
    let repo = CoproductGraph([root, first, second]);
    let mut stock = crate::task::List::default();
    stock.add(&first_input, 1);
    stock.add(&second_input, 1);
    let plan = crate::task::calculate_plan(&repo, &stock, &result, 1)
        .ok_or("both child patterns should be selected")?;
    Ok((Task::new(&repo, plan), [first_item, second_item, water]))
}

fn paid_child_for_unit(job: &mut Task<Resource>, key: &Resource) -> Option<()> {
    let pattern = job
        .patterns
        .iter_mut()
        .find(|pattern| !pattern.root && output_amount(&pattern.layout, key) == Some(1))?;
    let crate::task::Progress::External(work) = &mut pattern.progress else {
        return None;
    };
    // Model only the already-paid dispatch boundary; the Survival cases
    // observe the real machine input and the same saved receipts.
    work.iterations_to_send = 0;
    Some(())
}

#[test]
fn independently_required_children_share_only_dispatched_plain_water() -> Result<(), &'static str> {
    let (mut job, [first, second, water]) = coproduct_task()?;
    assert!(supports(&job));
    assert_eq!(job.before_insert(&water, 2_000), 0);

    paid_child_for_unit(&mut job, &first).ok_or("first child")?;
    assert_eq!(job.before_insert(&water, 2_000), 1_000);
    assert_eq!(job.before_insert(&water, 1_000), 0);
    assert_eq!(job.before_insert(&first, 1), 1);
    assert_eq!(job.before_insert(&first, 1), 0);
    assert_eq!(job.internal.get(&water), 1_000);

    paid_child_for_unit(&mut job, &second).ok_or("second child")?;
    assert_eq!(job.before_insert(&water, 1_000), 1_000);
    assert_eq!(job.before_insert(&second, 1), 1);
    assert_eq!(job.before_insert(&water, 1_000), 0);
    assert_eq!(job.internal.get(&water), 2_000);
    assert_eq!(job.internal.get(&first), 1);
    assert_eq!(job.internal.get(&second), 1);
    Ok(())
}

#[test]
fn shared_water_exception_refuses_initial_credit_or_inexact_allocation() -> Result<(), &'static str>
{
    let (job, [first, _, water]) = coproduct_task()?;
    assert!(supports(&job));
    let mut reserved = job.clone();
    reserved.initial_requirements.add(&water, 1);
    assert!(!supports(&reserved));
    let mut reserved = job.clone();
    reserved.initial_requirements.add(&first, 1);
    assert!(!supports(&reserved));
    let mut fuzzy = job.clone();
    let root = fuzzy
        .patterns
        .iter_mut()
        .find(|pattern| pattern.root)
        .ok_or("root")?;
    root.layout.ingredients[2]
        .inputs
        .push(fluid("minecraft:lava"));
    assert!(!supports(&fuzzy));
    let mut short = job;
    let root = short
        .patterns
        .iter_mut()
        .find(|pattern| pattern.root)
        .ok_or("root")?;
    root.ingredients
        .get_mut(&2)
        .ok_or("water allocation")?
        .remove(&water, 1);
    assert!(!supports(&short));
    Ok(())
}

fn marked_gold(mark: i32) -> Option<Resource> {
    use fastnbt::Value;
    let mut nbt: crate::settings::Compound =
        fastnbt::from_bytes(&Stack::of("minecraft:gold_nugget")?.raw).ok()?;
    nbt.insert(
        "components".into(),
        Value::Compound(std::collections::HashMap::from([(
            "minecraft:custom_data".into(),
            Value::Compound(std::collections::HashMap::from([(
                "SharedMark".into(),
                Value::Int(mark),
            )])),
        )])),
    );
    Stack::parse(&fastnbt::to_bytes(&nbt).ok()?).map(Resource::Item)
}

fn four_stage_marked(id: &str, mark: i32) -> Option<Resource> {
    use fastnbt::Value;
    let mut nbt: crate::settings::Compound = fastnbt::from_bytes(&Stack::of(id)?.raw).ok()?;
    nbt.insert(
        "components".into(),
        Value::Compound(std::collections::HashMap::from([(
            "minecraft:custom_data".into(),
            Value::Compound(std::collections::HashMap::from([(
                "CoProduct".into(),
                Value::Int(mark),
            )])),
        )])),
    );
    Stack::parse(&fastnbt::to_bytes(&nbt).ok()?).map(Resource::Item)
}

fn four_stage_task() -> Result<(Task<Resource>, [Resource; 4]), &'static str> {
    let item = |id, mark| four_stage_marked(id, mark).ok_or("marked item");
    let paid = item("minecraft:copper_ingot", 9631)?;
    let independent = item("minecraft:gold_nugget", 9602)?;
    let intermediate = item("minecraft:iron_nugget", 9601)?;
    let first_item = item("minecraft:amethyst_shard", 9611)?;
    let second_item = item("minecraft:quartz", 9612)?;
    let result = item("minecraft:emerald", 9621)?;
    let water = fluid("minecraft:water");
    let mut root = stage(first_item.clone(), result.clone());
    root.ingredients.extend([
        Ingredient {
            amount: 1,
            inputs: vec![second_item.clone()],
        },
        Ingredient {
            amount: 1_000,
            inputs: vec![water.clone()],
        },
        Ingredient {
            amount: 1_000,
            inputs: vec![water.clone()],
        },
    ]);
    let mut first = stage(intermediate.clone(), first_item.clone());
    first.outputs.push((water.clone(), 1_000));
    let mut second = stage(independent.clone(), second_item.clone());
    second.outputs.push((water.clone(), 1_000));
    let predecessor = stage(paid.clone(), intermediate.clone());
    let repo = CoproductGraph([second, root, predecessor, first]);
    let mut stock = crate::task::List::default();
    stock.add(&paid, 1);
    stock.add(&independent, 1);
    let plan = crate::task::calculate_plan(&repo, &stock, &result, 1)
        .ok_or("all four patterns should be selected")?;
    Ok((
        Task::new(&repo, plan),
        [intermediate, first_item, second_item, water],
    ))
}

#[test]
fn four_stage_water_join_requires_each_paid_exact_intermediate() -> Result<(), &'static str> {
    let (mut job, [intermediate, first, second, water]) = four_stage_task()?;
    assert_eq!(job.patterns.len(), 4);
    assert!(supports(&job));
    assert_eq!(job.initial_requirements.entries().len(), 2);
    assert_eq!(job.initial_requirements.get(&intermediate), 0);
    assert_eq!(job.before_insert(&intermediate, 1), 0);
    assert_eq!(job.before_insert(&water, 2_000), 0);

    paid_child_for_unit(&mut job, &intermediate).ok_or("predecessor")?;
    let wrong = four_stage_marked("minecraft:iron_nugget", 9632).ok_or("wrong mark")?;
    assert_eq!(job.before_insert(&wrong, 1), 0);
    assert_eq!(job.before_insert(&intermediate, 2), 1);
    assert_eq!(job.before_insert(&intermediate, 1), 0);
    assert_eq!(job.internal.get(&intermediate), 1);

    // Model the actual dispatch boundary as the existing three-stage test
    // does; the paired Survival fixtures must pay the real external machines.
    job.internal.remove(&intermediate, 1);
    paid_child_for_unit(&mut job, &first).ok_or("first child")?;
    assert_eq!(job.before_insert(&first, 1), 1);
    assert_eq!(job.before_insert(&water, 2_000), 1_000);
    assert_eq!(job.before_insert(&water, 1_000), 0);
    paid_child_for_unit(&mut job, &second).ok_or("second child")?;
    assert_eq!(job.before_insert(&water, 1_000), 1_000);
    assert_eq!(job.before_insert(&second, 1), 1);
    assert_eq!(job.internal.get(&intermediate), 0);
    assert_eq!(job.internal.get(&water), 2_000);
    Ok(())
}

#[test]
fn four_stage_water_join_refuses_other_allocations() -> Result<(), &'static str> {
    let (job, [intermediate, _, _, water]) = four_stage_task()?;
    assert!(supports(&job));
    let mut reserved = job.clone();
    reserved.initial_requirements.add(&intermediate, 1);
    assert!(!supports(&reserved));

    let mut wrong = job.clone();
    let predecessor = wrong
        .patterns
        .iter_mut()
        .find(|pattern| output_amount(&pattern.layout, &intermediate) == Some(1))
        .ok_or("predecessor")?;
    predecessor.layout.outputs[0].0 =
        four_stage_marked("minecraft:iron_nugget", 9632).ok_or("wrong mark")?;
    assert!(!supports(&wrong));

    let mut extra_water = job.clone();
    let predecessor = extra_water
        .patterns
        .iter_mut()
        .find(|pattern| output_amount(&pattern.layout, &intermediate) == Some(1))
        .ok_or("predecessor")?;
    predecessor.layout.outputs.push((water, 1_000));
    assert!(!supports(&extra_water));
    Ok(())
}

fn marked_coproduct_task(
    common: Resource,
) -> Result<(Task<Resource>, [Resource; 3]), &'static str> {
    let item = |id| Stack::of(id).map(Resource::Item).ok_or("item");
    let result = fluid("minecraft:water");
    let first_paid = item("minecraft:iron_nugget")?;
    let second_paid = item("minecraft:coal")?;
    let first_item = item("minecraft:amethyst_shard")?;
    let second_item = item("minecraft:quartz")?;
    let mut root = stage(first_item.clone(), result.clone());
    root.outputs[0].1 = 1_000;
    root.ingredients.extend([
        Ingredient {
            amount: 1,
            inputs: vec![second_item.clone()],
        },
        Ingredient {
            amount: 2,
            inputs: vec![common.clone()],
        },
    ]);
    let mut first = stage(first_paid.clone(), first_item.clone());
    first.outputs.push((common.clone(), 1));
    let mut second = stage(second_paid.clone(), second_item.clone());
    second.outputs.push((common.clone(), 1));
    let repo = CoproductGraph([root, first, second]);
    let mut stock = crate::task::List::default();
    stock.add(&first_paid, 1);
    stock.add(&second_paid, 1);
    let plan = crate::task::calculate_plan(&repo, &stock, &result, 1_000)
        .ok_or("both child patterns should be selected")?;
    Ok((Task::new(&repo, plan), [first_item, second_item, common]))
}

#[test]
fn measured_shared_marked_item_claims_only_dispatched_exact_components() -> Result<(), &'static str>
{
    let common = marked_gold(9311).ok_or("marked common")?;
    let decoy = marked_gold(9312).ok_or("different component")?;
    let (mut job, [first, second, common]) = marked_coproduct_task(common)?;
    assert!(supports(&job));
    assert_eq!(job.before_insert(&common, 2), 0);
    paid_child_for_unit(&mut job, &first).ok_or("first child")?;
    assert_eq!(job.before_insert(&common, 2), 1);
    assert_eq!(job.before_insert(&decoy, 1), 0);
    assert_eq!(job.before_insert(&common, 1), 0);
    assert_eq!(job.before_insert(&first, 1), 1);
    assert_eq!(job.internal.get(&common), 1);

    paid_child_for_unit(&mut job, &second).ok_or("second child")?;
    assert_eq!(job.before_insert(&common, 1), 1);
    assert_eq!(job.before_insert(&second, 1), 1);
    assert_eq!(job.before_insert(&common, 1), 0);
    assert_eq!(job.internal.get(&common), 2);
    assert_eq!(job.internal.get(&first), 1);
    assert_eq!(job.internal.get(&second), 1);
    assert_eq!(job.internal.get(&decoy), 0);
    assert!(uses_fluid(&job));
    // Retired children cannot switch a fluid result to the ordinary executor.
    job.patterns.retain(|pattern| pattern.root);
    assert!(uses_fluid(&job));
    Ok(())
}

#[test]
fn measured_shared_marked_item_refuses_other_shared_or_initial_allocations()
-> Result<(), &'static str> {
    let common = marked_gold(9311).ok_or("marked common")?;
    let (job, [first, second, common]) = marked_coproduct_task(common)?;
    assert!(supports(&job));
    let plain = Resource::Item(Stack::of("minecraft:gold_nugget").ok_or("plain")?);
    assert!(!supports(&marked_coproduct_task(plain)?.0));

    let mut reserved = job.clone();
    reserved.initial_requirements.add(&common, 1);
    assert!(!supports(&reserved));

    let mut fuzzy = job.clone();
    let root = fuzzy
        .patterns
        .iter_mut()
        .find(|pattern| pattern.root)
        .ok_or("root")?;
    root.layout.ingredients[2]
        .inputs
        .push(marked_gold(9312).ok_or("different component")?);
    assert!(!supports(&fuzzy));

    let mut short = job.clone();
    let root = short
        .patterns
        .iter_mut()
        .find(|pattern| pattern.root)
        .ok_or("root")?;
    root.ingredients
        .get_mut(&2)
        .ok_or("common allocation")?
        .remove(&common, 1);
    assert!(!supports(&short));

    let mut duplicate = job;
    let second = duplicate
        .patterns
        .iter_mut()
        .find(|pattern| !pattern.root && output_amount(&pattern.layout, &second) == Some(1))
        .ok_or("second child")?;
    second.layout.outputs.push((first, 1));
    assert!(!supports(&duplicate));
    Ok(())
}

#[test]
fn one_supplier_can_feed_two_consumers_but_the_root_cannot_supply_itself() {
    let water = fluid("minecraft:water");
    let lava = fluid("minecraft:lava");
    let honey = fluid("create:honey");
    let item = Resource::Item(Stack::of("minecraft:bucket").unwrap());
    let mut layouts = [
        stage(water.clone(), item.clone()),
        stage(honey, lava.clone()),
        stage(lava.clone(), water.clone()),
    ];
    layouts[0].ingredients.push(Ingredient {
        amount: 1,
        inputs: vec![lava],
    });
    assert!(connected_intermediates(0, 3, layouts.iter()));
    layouts[0].ingredients.pop();
    layouts[1].outputs.push((item.clone(), 1));
    layouts[2].ingredients.push(Ingredient {
        amount: 1,
        inputs: vec![item],
    });
    assert!(!connected_intermediates(0, 3, layouts.iter()));
}
