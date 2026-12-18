use super::*;

pub(super) fn item(id: &str) -> Compound {
    Compound::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
    ])
}

#[test]
fn mixed_profile_and_all_supported_layouts() {
    assert_eq!(ADVANCED_JUKEBOX_UPGRADE, (12, 4));
    assert_eq!(parse_config(br#"{}"#), Some((12, 4)));
    assert_eq!(parse_config(br#"{"size":2,"slotsInRow":1}"#), Some((2, 1)));
    for bad in [
        r#"{"size":0}"#,
        r#"{"size":17}"#,
        r#"{"slotsInRow":7}"#,
        r#"{"slotsInRow":true}"#,
    ] {
        assert_eq!(parse_config(bad.as_bytes()), None);
    }
    let normal = Tier::Advanced.layout();
    assert_eq!(
        &normal.slots[..12],
        &[9, 10, 11, 12, 18, 19, 20, 21, 27, 28, 29, 30]
    );
    assert_eq!(normal.size, 36);
    for size in 1..=16 {
        for width in 1..=6 {
            let mut layout = Layout::new(size, width, 16);
            assert!(layout.size <= 54);
            layout.slots.sort_unstable();
            layout.slots.dedup();
            assert_eq!(layout.slots.len(), 16);
            assert!(layout.slots.iter().all(|&i| (9..layout.size).contains(&i)));
        }
    }
}

#[test]
fn only_single_resolved_records_enter_and_explicit_removal_wins() {
    let mut record = item("minecraft:music_disc_cat");
    let raw = fastnbt::to_bytes(&record).unwrap();
    assert!(Tier::Basic.accepts(9, &raw));
    assert!(!Tier::Basic.accepts(10, &raw));
    assert_eq!(Tier::Basic.route(&raw), 1 << 9);
    assert_eq!(Tier::Advanced.route(&raw).count_ones(), 12);
    let cat = song(&record).unwrap();
    assert_eq!(
        (cat.sound.as_str(), cat.ticks),
        ("minecraft:music_disc.cat", 3700)
    );
    record.insert("count".into(), Value::Int(2));
    assert_eq!(song(&record), None);
    record.insert("count".into(), Value::Int(1));
    let patch = filters::make_compound(&mut record, "components").unwrap();
    patch.insert(
        "!minecraft:jukebox_playable".into(),
        Value::Compound(Compound::new()),
    );
    assert_eq!(song(&record), None);
    let mut custom = item("minecraft:paper");
    assert_eq!(song(&custom), None);
    let patch = filters::make_compound(&mut custom, "components").unwrap();
    patch.insert(
        "minecraft:jukebox_playable".into(),
        Value::Compound(Compound::from([
            ("sound_event".into(), Value::String("example:record".into())),
            ("length_in_seconds".into(), Value::Double(0.255)),
        ])),
    );
    assert_eq!(song(&custom).unwrap().ticks, 6);
    let patch = filters::make_compound(&mut custom, "components").unwrap();
    patch.insert(
        "minecraft:jukebox_playable".into(),
        Value::String("other:unresolved".into()),
    );
    assert_eq!(song(&custom), None);
}

#[test]
fn physical_upgrade_and_disc_preserve_markers_and_refuse_duplicate_saved_slots() {
    let mut upgrade = item("sophisticatedstorage:advanced_jukebox_upgrade");
    links::tool_data(&mut upgrade)
        .unwrap()
        .insert("owner".into(), Value::Int(5));
    let mut state = State::read(&upgrade, Tier::Advanced).unwrap();
    let mut disc = item("minecraft:music_disc_11");
    links::tool_data(&mut disc)
        .unwrap()
        .insert("mark".into(), Value::Int(79));
    state.discs[11] = Some(disc);
    state.shuffle = true;
    state.repeat = Repeat::One;
    state.write(&mut upgrade).unwrap();
    let mut copy = decode_stack(&fastnbt::to_bytes(&upgrade).unwrap()).unwrap();
    assert_eq!(State::read(&copy, Tier::Advanced).unwrap(), state);
    assert!(State::read(&copy, Tier::Basic).is_none());
    let data = links::tool_data(&mut copy).unwrap();
    assert_eq!(data.get("owner"), Some(&Value::Int(5)));
    let saved = filters::make_compound(data, DATA).unwrap();
    if let Some(Value::List(items)) = saved.get_mut("Items") {
        items.push(items[0].clone());
    }
    assert!(State::read(&copy, Tier::Advanced).is_none());
}

#[test]
fn downsizing_keeps_older_slots_take_only_and_rejects_stale_preimages() {
    let small = Layout::new(1, 1, 16);
    let mut state = State::read(
        &item("sophisticatedstorage:advanced_jukebox_upgrade"),
        Tier::Advanced,
    )
    .unwrap();
    let disc = item("minecraft:music_disc_cat");
    let raw = fastnbt::to_bytes(&disc).unwrap();
    state.discs[15] = Some(disc);
    let old = small.slots[15];
    let empty = vec![None; small.size];
    let mut before = empty.clone();
    before[old] = Some(raw.as_slice());
    assert!(state.replace(&small, &empty, &empty).is_none());
    let next = fastnbt::to_bytes(&item("minecraft:music_disc_11")).unwrap();
    let mut after = before.clone();
    after[old] = Some(next.as_slice());
    assert!(state.replace(&small, &before, &after).is_none());
    state.replace(&small, &before, &empty).unwrap();
    assert!(state.discs.iter().all(Option::is_none));
    // A second viewer can still have the old take-only slot on screen.
    assert!(state.replace(&small, &before, &empty).is_none());
}
