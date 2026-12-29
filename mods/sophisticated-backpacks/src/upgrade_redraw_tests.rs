use super::*;

#[test]
fn opened_linked_child_protects_the_canonical_bank_from_closed_ticks() -> Result<(), &'static str> {
    let mut store = Store::default();
    let group: linked::Group = serde_json::from_value(serde_json::json!({
        "owner": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
        "primary": 1,
        "endpoints": [1, 3],
        "generation": 1,
    }))
    .map_err(|_| "linked group")?;
    store.groups.insert(7, group);
    let wearer = Owner {
        entity: 10,
        uuid: [1; 16],
    };
    let guest = Owner {
        entity: 20,
        uuid: [2; 16],
    };
    let child = Context {
        bag: 3,
        owner: guest,
        tier: 4,
        page: processing::cooking_tab(crafting::CookingKind::Smoking).0,
        menu: 8,
        slots: 3,
        inception: false,
        infinity: 0,
        admin: false,
        parent: Some(Parent {
            bag: 4,
            tier: 2,
            slot: 0,
            link: None,
        }),
        link: Some(store.group_view(3, 0).ok_or("linked child")?),
        placed: None,
        guest_holder: Some(wearer),
    };
    assert_eq!(child.root().0, 4);
    assert_eq!(store.canonical(child.root().0), 4);
    assert_eq!(store.canonical(child.bag), 1);
    assert!(guest_linked_child(child));
    assert!(guest_medicine(child));
    assert!(guest_cooking_edit(child, processing::COOK_INPUT_GHOST));
    assert!(!guest_resources(child));
    assert!(guest_resource_page(child, xp::FIRST_PAGE));
    assert!(!guest_resource_page(child, tank::FIRST_PAGE));
    assert!(guest_resource_page(child, battery::FIRST_PAGE));
    assert!(guest_linked_battery(child, battery::FIRST_PAGE));
    assert!(!guest_linked_battery(child, tank::FIRST_PAGE));
    assert!(!guest_pump_page(child, pump::FIRST_PAGE));
    let ordinary_guest_child = Context {
        link: None,
        ..child
    };
    assert!(guest_pump_page(ordinary_guest_child, pump::FIRST_PAGE));
    assert!(!guest_pump_page(ordinary_guest_child, battery::FIRST_PAGE));
    let ordinary_guest_root = Context {
        parent: None,
        ..ordinary_guest_child
    };
    assert!(guest_pump_page(ordinary_guest_root, pump::FIRST_PAGE));
    let pump_editor = Context {
        page: pump::FIRST_PAGE,
        ..ordinary_guest_child
    };
    assert!(guest_pump_edit(pump_editor, pump::OPEN + u64::from(MAX_UPGRADES)));
    assert!(!guest_pump_edit(pump_editor, pump::OPEN));
    assert!(guest_destination_supported(
        Context {
            page: UPGRADES,
            ..ordinary_guest_child
        },
        Destination::Page(pump::FIRST_PAGE),
    ));
    assert!(guest_destination_supported(
        pump_editor,
        Destination::Page(UPGRADES),
    ));
    let upgrades = Context {
        page: UPGRADES,
        ..child
    };
    assert!(guest_destination_supported(
        upgrades,
        Destination::Page(xp::FIRST_PAGE)
    ));
    assert!(!guest_destination_supported(
        upgrades,
        Destination::Page(tank::FIRST_PAGE)
    ));
    assert!(guest_destination_supported(
        upgrades,
        Destination::Page(battery::FIRST_PAGE)
    ));
    let linked_parent = Context {
        parent: child.parent.map(|parent| Parent {
            link: child.link,
            ..parent
        }),
        ..child
    };
    assert!(!guest_linked_child(linked_parent));
    assert!(!guest_resource_page(linked_parent, xp::FIRST_PAGE));
    assert!(!guest_resource_page(linked_parent, battery::FIRST_PAGE));
    assert!(!guest_medicine(linked_parent));
    assert!(!guest_cooking_edit(
        linked_parent,
        processing::COOK_INPUT_GHOST
    ));
    let no_guest = Context {
        guest_holder: None,
        ..child
    };
    assert!(!guest_linked_child(no_guest));
    assert!(!guest_resource_page(no_guest, xp::FIRST_PAGE));
    assert!(!guest_resource_page(no_guest, battery::FIRST_PAGE));
    let infinite = Context {
        infinity: 1,
        ..child
    };
    assert!(!guest_linked_battery(infinite, battery::FIRST_PAGE));
    let admin = Context {
        admin: true,
        ..child
    };
    assert!(!guest_linked_battery(admin, battery::FIRST_PAGE));
    store.bags.insert(4, Bag::new(2));
    let parent_settings = &mut store.bags.get_mut(&4).ok_or("ordinary parent")?.settings;
    parent_settings.another_player_can_open = false;
    assert!(!guest_linked_child_consent(&store, child));
    let parent_settings = &mut store.bags.get_mut(&4).ok_or("ordinary parent")?.settings;
    parent_settings.another_player_can_open = true;
    assert!(guest_linked_child_consent(&store, child));
    assert!(store.any_view_uses_bank(1, [child]));
    assert!(store.any_view_uses_bank(4, [child]));
    assert!(!store.any_view_uses_bank(9, [child]));
    let ordinary = Context {
        bag: 9,
        parent: None,
        link: None,
        guest_holder: None,
        ..child
    };
    assert!(!store.any_view_uses_bank(1, [ordinary]));
    let primary = Context {
        bag: 1,
        parent: None,
        link: store.group_view(1, 4),
        guest_holder: None,
        owner: wearer,
        ..child
    };
    assert!(store.any_view_uses_bank(1, [primary]));
    assert!(!store.any_view_uses_bank(1, []));
    Ok(())
}

fn sample(id: &str, count: i32, mark: i32) -> Vec<u8> {
    fastnbt::to_bytes(&HashMap::from([
        ("id".to_owned(), Value::String(id.to_owned())),
        ("count".to_owned(), Value::Int(count)),
        (
            "components".to_owned(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".to_owned(),
                Value::Compound(HashMap::from([("Mark".to_owned(), Value::Int(mark))])),
            )])),
        ),
    ]))
    .unwrap()
}

#[test]
fn only_direct_canonical_linked_upgrade_view_can_defer() -> Result<(), &'static str> {
    let mut store = Store::default();
    let group: linked::Group = serde_json::from_value(serde_json::json!({
        "owner": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
        "primary": 1,
        "endpoints": [1, 3],
        "generation": 7,
    }))
    .map_err(|_| "linked group")?;
    store.groups.insert(2, group);
    store.bags.insert(1, Bag::new(4));
    store.bags.insert(3, Bag::new(0));
    let owner = Owner {
        entity: 10,
        uuid: [1; 16],
    };
    let link = store.group_view(1, 4).ok_or("primary link")?;
    let primary = Context {
        bag: 1,
        owner,
        tier: 4,
        page: UPGRADES,
        menu: 9,
        slots: 5,
        inception: false,
        infinity: 0,
        admin: false,
        parent: None,
        link: Some(link),
        placed: None,
        guest_holder: None,
    };
    assert!(store.valid_context(primary));
    assert!(primary.can_defer_upgrade_redraw());
    assert!(primary.direct_linked_primary_redraw());
    let ordinary = Context {
        link: None,
        ..primary
    };
    assert!(ordinary.can_defer_upgrade_redraw());
    assert!(!ordinary.direct_linked_primary_redraw());
    let alias = Context {
        bag: 3,
        link: store.group_view(3, 0),
        ..primary
    };
    assert!(!alias.can_defer_upgrade_redraw());
    let wrong_tier = Context {
        link: Some(linked::View {
            carrier_tier: 3,
            ..link
        }),
        ..primary
    };
    assert!(!wrong_tier.can_defer_upgrade_redraw());
    assert!(!store.valid_context(wrong_tier));
    let stale_epoch = Context {
        link: Some(linked::View {
            generation: 6,
            ..link
        }),
        ..primary
    };
    assert!(!store.valid_context(stale_epoch));
    assert!(!Context { page: 0, ..primary }.can_defer_upgrade_redraw());
    assert!(
        !Context {
            admin: true,
            ..primary
        }
        .can_defer_upgrade_redraw()
    );
    assert!(
        !Context {
            infinity: 1,
            ..primary
        }
        .can_defer_upgrade_redraw()
    );
    assert!(
        !Context {
            infinity: 2,
            ..primary
        }
        .can_defer_upgrade_redraw()
    );
    assert!(
        !Context {
            guest_holder: Some(owner),
            ..primary
        }
        .can_defer_upgrade_redraw()
    );
    assert!(
        !Context {
            parent: Some(Parent {
                bag: 4,
                tier: 2,
                slot: 0,
                link: None
            }),
            ..primary
        }
        .can_defer_upgrade_redraw()
    );
    assert!(
        !Context {
            placed: Some(placed_transfer::Session {
                position: [1, 2, 3],
                state: 4,
                incarnation: 5
            }),
            ..primary
        }
        .can_defer_upgrade_redraw()
    );
    Ok(())
}

#[test]
fn only_one_registered_singleton_removal_defers() {
    let inception = Some(sample(INCEPTION, 1, 1113));
    let feeding = Some(sample("sophisticatedbackpacks:feeding_upgrade", 1, 1114));
    let both = [inception.clone(), feeding.clone()];
    assert!(single_upgrade_removed(&both, &[None, feeding.clone()]));
    assert!(single_upgrade_removed(&both, &[inception.clone(), None]));
    assert!(!single_upgrade_removed(&both, &both));
    assert!(!single_upgrade_removed(&both, &[None, None]));
    assert!(!single_upgrade_removed(&[None, feeding.clone()], &both));
    assert!(!single_upgrade_removed(&both, &[feeding.clone(), None]));
    assert!(!single_upgrade_removed(
        &both,
        &[
            None,
            Some(sample("sophisticatedbackpacks:feeding_upgrade", 1, 1115)),
        ],
    ));
    assert!(!single_upgrade_removed(
        &[Some(sample(INCEPTION, 2, 1113))],
        &[None],
    ));
    assert!(!single_upgrade_removed(
        &[Some(sample("minecraft:diamond", 1, 1113))],
        &[None],
    ));
    assert!(!single_upgrade_removed(&[Some(vec![0])], &[None]));
    assert!(!single_upgrade_removed(&both, &[None]));
}

#[test]
fn guest_mob_release_stays_on_finite_ordinary_worn_root() {
    let guest = Owner {
        entity: 20,
        uuid: [2; 16],
    };
    let holder = Owner {
        entity: 10,
        uuid: [1; 16],
    };
    let context = Context {
        bag: 1,
        owner: guest,
        tier: 2,
        page: UPGRADES,
        menu: 9,
        slots: 2,
        inception: false,
        infinity: 0,
        admin: false,
        parent: None,
        link: None,
        placed: None,
        guest_holder: Some(holder),
    };
    assert!(matches!(
        guest_navigation(context, u64::from(mob_catcher::MENU), false),
        Some(Destination::Page(page)) if page == mob_catcher::MENU
    ));
    assert!(!guest_destination_supported(
        context,
        Destination::Page(mob_catcher::MENU + 1)
    ));
    let captured = Context {
        page: mob_catcher::MENU,
        ..context
    };
    assert!(guest_mob_release(captured, mob_catcher::RELEASE));
    assert!(!guest_mob_release(
        captured,
        mob_catcher::RELEASE + PAGE_SIZE as u64
    ));
    assert!(guest_destination_supported(
        captured,
        Destination::Page(UPGRADES)
    ));
    for denied in [
        Context {
            admin: true,
            ..captured
        },
        Context {
            infinity: 1,
            ..captured
        },
        Context {
            inception: true,
            ..captured
        },
        Context {
            guest_holder: None,
            ..captured
        },
    ] {
        assert!(!guest_mob_release(denied, mob_catcher::RELEASE));
    }
}
