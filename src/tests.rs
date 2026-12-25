use super::*;
use wire::{long, text};

fn play(v: u16, id: i32, mut bytes: Vec<u8>) -> (i32, Vec<u8>) {
    let mut extras = Vec::new();
    let target = play::translate(
        Version(v),
        id,
        &mut bytes,
        &mut extras,
        &mut entity::Tracker::default(),
    )
    .unwrap();
    assert!(extras.is_empty());
    (target, bytes)
}

fn string_tag(out: &mut Vec<u8>, key: &str, value: &str) {
    out.push(8);
    wire::name(out, key.as_bytes()).unwrap();
    wire::name(out, value.as_bytes()).unwrap();
}

#[test]
fn give_feedback_translates_nested_hover_items_in_any_field_order() {
    let feedback = |id: &str, fallback: bool| {
        let mut data = vec![10];
        string_tag(&mut data, "translate", "chat.type.admin");
        data.extend(b"\x09\0\x04with\x0a\0\0\0\x01");
        string_tag(&mut data, "translate", "commands.give.success.single");
        data.extend(b"\x09\0\x04with\x0a\0\0\0\x01");
        string_tag(&mut data, "translate", "item.minecraft.ice_ball");
        data.extend(b"\x0a\0\x0bhover_event");
        string_tag(&mut data, "id", id);
        data.extend(b"\x03\0\x05count\0\0\0\x01");
        if !fallback {
            data.extend(b"\x0a\0\x0acomponents\0");
        }
        string_tag(&mut data, "action", "show_item");
        if fallback {
            data.extend(b"\x0a\0\x0acomponents");
            string_tag(&mut data, "minecraft:item_name", "Ice Ball");
            data.push(0);
        }
        data.push(0);
        if fallback {
            string_tag(&mut data, "fallback", "Ice Ball");
        }
        data.extend([0, 0, 0, 1]);
        data
    };
    for id in ["ice_ball", "minecraft:ice_ball"] {
        let data = feedback(id, false);
        for v in 774..778 {
            assert_eq!(play(v, 125, data.clone()).1, feedback("snowball", true));
        }
        assert_eq!(play(778, 125, data.clone()).1, data);
    }
}

#[test]
fn golden_dandelion_only_needs_a_substitute_before_26_1() {
    let mut data = vec![10];
    string_tag(&mut data, "translate", "block.minecraft.golden_dandelion");
    data.extend(b"\x0a\0\x0bhover_event");
    string_tag(&mut data, "action", "show_item");
    string_tag(&mut data, "id", "golden_dandelion");
    data.extend([0, 0, 0]);
    let legacy = play(774, 125, data.clone()).1;
    assert!(legacy.windows(11).any(|w| w == b"\0\x09dandelion"));
    let mut tag = Reader::new(&legacy);
    assert_eq!(tag.byte(), Some(10));
    assert_eq!(tag.string_field(b"fallback", 0), Some("Golden Dandelion"));
    assert_eq!(play(775, 125, data.clone()).1, data);

    let mut slot = vec![0, 3, 0, 36, 1];
    var(&mut slot, 311);
    slot.extend([0, 0]);
    let old = play(774, 21, slot.clone()).1;
    assert_eq!(&old[..10], &[0, 3, 0, 36, 1, 229, 1, 1, 0, 9]);
    assert_eq!(play(775, 21, slot).1, [0, 3, 0, 36, 1, 230, 1, 0, 0]);
}

#[test]
fn one_inventory_has_different_names_for_each_recipient() {
    let mut packet = vec![0, 1, 5];
    for id in [311, 1164, 184, 1156, 310] {
        packet.push(1);
        var(&mut packet, id);
        packet.extend([0, 0]);
    }
    packet.push(0);
    let labels = [
        "Golden Dandelion",
        "Bucket of Sulfur Cube",
        "Poplar Log",
        "Ice Ball",
    ];
    for (version, known) in [(776, 2), (774, 0), (777, 3), (775, 1), (778, 4), (779, 4)] {
        let bytes = play(version, 19, packet.clone()).1;
        if known == 4 {
            assert_eq!(bytes, packet);
        }
        let mut r = Reader::new(&bytes);
        assert_eq!(r.take(3), Some(&[0, 1, 5][..]));
        for (i, label) in labels.iter().enumerate() {
            assert_eq!(r.var(), Some(1));
            r.var().unwrap();
            if i < known {
                assert_eq!(r.take(2), Some(&[0, 0][..]));
                continue;
            }
            let bucket = *label == "Bucket of Sulfur Cube";
            assert_eq!(r.var(), Some(if bucket { 2 } else { 1 }));
            assert_eq!(r.take(2), Some(&[0, 9][..]));
            let tag = r.tag().unwrap();
            assert_eq!(
                Reader::new(&tag[1..]).string_field(b"fallback", 1),
                Some(*label)
            );
            if bucket {
                assert_eq!(r.take(2), Some(&[1, 1][..]));
            }
        }
        assert_eq!(r.var(), Some(1));
        r.var().unwrap();
        assert_eq!(r.take(3), Some(&[0, 0, 0][..]));
        assert!(r.done());
    }
}

#[test]
fn only_substitutes_need_a_label_to_survive_a_creative_move() {
    let item_count = tables::ITEM[0].last().unwrap().0;
    for (protocol, creative, expected, sizes) in [
        (774, 55, 181, 20),
        (775, 56, 180, 20),
        (776, 56, 149, 18),
        (777, 57, 28, 1),
        (778, 57, 0, 0),
    ] {
        let v = Version(protocol);
        let mut labeled = 0;
        let mut resized = 0;
        for id in 1..item_count {
            let mut native = vec![1];
            var(&mut native, id);
            native.extend([0, 0]);
            let bytes = play(protocol, 99, native.clone()).1;
            let mut r = Reader::new(&bytes);
            assert_eq!(r.var(), Some(1));
            let shown = r.var().unwrap();
            let known = map(tables::TO_SERVER_ITEM[v.index()], shown) == Some(id);
            let mut request = vec![0, 44, 1];
            var(&mut request, shown);
            if known {
                assert_eq!(r.take(2), Some(&[0, 0][..]));
                request.extend([0, 0]);
            } else {
                let count = r.byte().unwrap();
                assert!(matches!(count, 1 | 2));
                assert_eq!(r.take(2), Some(&[0, 9][..]));
                let tag = r.tag().unwrap();
                let display = Reader::new(&tag[1..]).string_field(b"fallback", 1).unwrap();
                assert!(!display.is_empty());
                request.extend([count, 0, 9]);
                wire::blob(&mut request, tag);
                if count == 2 {
                    assert_eq!(r.var(), Some(1));
                    request.extend([1, 1, r.byte().unwrap()]);
                    resized += 1;
                }
                labeled += 1;
            }
            assert!(r.done());
            assert_eq!(
                serverbound::translate(v, creative, &mut request, false),
                Some(57)
            );
            assert_eq!(&request[2..], native, "protocol {protocol} item {id}");
        }
        assert_eq!(labeled, expected, "protocol {protocol}");
        assert_eq!(resized, sizes, "protocol {protocol}");
    }
}

#[test]
fn straw_bed_recipes_fit_four_beds_and_keep_an_explicit_limit_in_creative() {
    let mut recipe = vec![1, 3, 5];
    var(&mut recipe, 1259);
    recipe.extend([4, 0, 0, 0, 0]);
    for (version, bed) in [(775, 1091), (776, 1119), (777, 1235)] {
        let data = play(version, 65, recipe.clone()).1;
        let mut r = Reader::new(&data);
        assert_eq!(r.take(3), Some(&[1, 3, 5][..]));
        assert_eq!(r.var(), Some(bed));
        assert_eq!(r.var(), Some(4));
        if version == 777 {
            assert_eq!(&data[r.pos..], &[0, 0, 0, 0]);
            continue;
        }
        assert_eq!(r.take(3), Some(&[2, 0, 9][..]));
        let name = r.tag().unwrap();
        assert_eq!(
            Reader::new(&name[1..]).string_field(b"fallback", 1),
            Some("Straw Bed")
        );
        assert_eq!(&data[r.pos..], &[1, 16, 0, 0]);

        for size in [16, 8] {
            let mut request = vec![0, 44, 4];
            var(&mut request, bed);
            request.extend([2, 0, 1, 1, size, 9]);
            wire::blob(&mut request, name);
            assert_eq!(
                serverbound::translate(Version(version), 56, &mut request, false),
                Some(57)
            );
            let mut expected = vec![0, 44, 4];
            var(&mut expected, 1259);
            if size == 16 {
                expected.extend([0, 0]);
            } else {
                expected.extend([1, 0, 1, 1, 8]);
            }
            assert_eq!(request, expected);
        }
    }
    let mut custom = vec![4];
    var(&mut custom, 1259);
    custom.extend([1, 0, 1, 8]);
    let data = play(774, 99, custom).1;
    let mut r = Reader::new(&data);
    assert_eq!(r.var(), Some(4));
    assert_eq!(r.var(), Some(1090));
    assert_eq!(r.take(3), Some(&[2, 0, 9][..]));
    r.tag().unwrap();
    assert_eq!(&data[r.pos..], &[1, 8]);
}

#[test]
fn biome_spawns_use_entities_known_to_the_client() {
    let biome = |entity| {
        let mut data = Vec::new();
        text(&mut data, "minecraft:worldgen/biome");
        data.push(1);
        text(&mut data, "minecraft:snowy_plains");
        data.extend([1, 10]);
        for key in [
            "attributes",
            "minecraft:gameplay/natural_mob_spawns",
            "argument",
            "spawns_by_category",
        ] {
            data.push(10);
            wire::name(&mut data, key.as_bytes()).unwrap();
        }
        data.extend(b"\x09\0\x07monster\x0a\0\0\0\x02");
        string_tag(&mut data, "type", entity);
        data.push(0);
        string_tag(&mut data, "type", "minecraft:sulfur_cube");
        data.extend([0; 6]);
        data
    };
    let mut data = biome("minecraft:frostbite");
    assert_eq!(
        connection(Version(778), State::Config, 7, &mut data),
        Some(7)
    );
    assert_eq!(data, biome("minecraft:frostbite"));
    assert_eq!(
        connection(Version(777), State::Config, 7, &mut data),
        Some(7)
    );
    assert_eq!(data, biome("minecraft:zombie"));
    assert_eq!(
        connection(Version(776), State::Config, 7, &mut data),
        Some(7)
    );
    assert!(!data.windows(7).any(|w| w == b"monster"));
}

#[test]
fn block_only_translations_and_custom_tooltip_names_are_version_specific() {
    let mut potted = vec![10];
    string_tag(
        &mut potted,
        "translate",
        "block.minecraft.potted_golden_dandelion",
    );
    potted.extend([0, 0]);
    let legacy = play(774, 125, potted.clone()).1;
    assert_eq!(
        Reader::new(&legacy[1..]).string_field(b"fallback", 1),
        Some("Potted Golden Dandelion")
    );
    assert_eq!(play(775, 125, potted.clone()).1, potted);

    let tooltip = |id| {
        let mut data = vec![10];
        string_tag(&mut data, "text", "Look");
        data.extend(b"\x0a\0\x0bhover_event");
        string_tag(&mut data, "action", "show_item");
        string_tag(&mut data, "id", id);
        data.extend(b"\x0a\0\x0acomponents");
        string_tag(&mut data, "minecraft:custom_name", "Lucky");
        data.extend([0, 0, 0, 0]);
        data
    };
    assert_eq!(
        play(774, 125, tooltip("golden_dandelion")).1,
        tooltip("dandelion")
    );
    assert_eq!(
        play(775, 125, tooltip("golden_dandelion")).1,
        tooltip("golden_dandelion")
    );
}

#[test]
fn patched_items_keep_custom_names_and_round_trip_through_creative() {
    let mut native = vec![1];
    var(&mut native, 1156);
    native.extend([2, 1, 6, 8, 0, 4, b'C', b'o', b'l', b'd', 3, 5, 11]);
    let rendered = play(774, 99, native.clone()).1;
    let mut r = Reader::new(&rendered);
    assert_eq!(r.take(6), Some(&[1, 248, 7, 3, 1, 9][..]));
    let tag = r.tag().unwrap();
    assert_eq!(
        Reader::new(&tag[1..]).string_field(b"fallback", 1),
        Some("Ice Ball")
    );
    assert_eq!(&rendered[r.pos..], &native[5..]);

    let mut request = vec![0, 44, 1, 248, 7, 3, 1, 6];
    wire::blob(&mut request, b"\x08\0\x04Cold");
    request.push(9);
    wire::blob(&mut request, tag);
    request.extend([3, 1, 5, 11]);
    assert_eq!(
        serverbound::translate(Version(774), 55, &mut request, false),
        Some(57)
    );
    // Creative slot packets frame each top-level component, unlike inventory updates.
    let mut expected = vec![0, 44, 1];
    var(&mut expected, 1156);
    expected.extend([2, 1, 6]);
    wire::blob(&mut expected, b"\x08\0\x04Cold");
    expected.extend([3, 1, 5, 11]);
    assert_eq!(request, expected);

    for patch in [&b"\x01\0\x09\x08\0\x04Cold"[..], &b"\0\x01\x09"[..]] {
        let mut original = native[..3].to_vec();
        original.extend(patch);
        assert_eq!(&play(774, 99, original).1[3..], patch);
    }
}

#[test]
fn nested_items_and_recipe_icons_use_the_same_missing_item_name() {
    let mut bundle = vec![1];
    var(&mut bundle, 1177);
    bundle.extend([1, 0, 53, 1]);
    var(&mut bundle, 1017);
    bundle.extend([1, 0, 0]);
    let rendered = play(774, 99, bundle).1;
    let mut r = Reader::new(&rendered);
    assert_eq!(r.take(7), Some(&[1, 140, 8, 1, 0, 48, 1][..]));
    let contents = &rendered[r.pos..];
    assert_eq!(r.take(6), Some(&[1, 228, 6, 1, 0, 9][..]));
    let name = r.tag().unwrap();
    assert_eq!(
        Reader::new(&name[1..]).string_field(b"fallback", 1),
        Some("Poplar Boat with Chest")
    );
    assert!(r.done());
    let mut recipe = vec![1, 3, 4];
    var(&mut recipe, 1017);
    recipe.extend([0, 0]);
    let data = play(774, 65, recipe.clone()).1;
    assert_eq!(&data[..3], &[1, 3, 3]);
    assert_eq!(&data[3..data.len() - 2], contents);
    assert_eq!(play(777, 65, recipe).1[2], 4);

    let mut packet = vec![0, 44, 1, 140, 8, 1, 0, 48];
    let mut field = vec![1];
    field.extend_from_slice(contents);
    wire::blob(&mut packet, &field);
    assert_eq!(
        serverbound::translate(Version(774), 55, &mut packet, false),
        Some(57)
    );
    assert_eq!(packet, [0, 44, 1, 153, 9, 1, 0, 53, 6, 1, 249, 7, 1, 0, 0]);
}

#[test]
fn trade_costs_and_results_use_their_own_component_layouts() {
    let mut offer = vec![2, 1];
    var(&mut offer, 311);
    offer.extend([2, 0, 1]);
    var(&mut offer, 1156);
    offer.extend([0, 0, 1]);
    var(&mut offer, 310);
    offer.extend([1, 0]);
    let mut tail = vec![0; 25];
    tail.extend([3, 20, 1, 1]);
    offer.extend(&tail);
    for v in [774, 775] {
        let bytes = play(v, 54, offer.clone()).1;
        let mut r = Reader::new(&bytes);
        assert_eq!(r.take(2), Some(&[2, 1][..]));
        if v == 774 {
            assert_eq!(r.take(5), Some(&[229, 1, 2, 1, 9][..]));
            let label = r.tag().unwrap();
            assert_eq!(
                Reader::new(&label[1..]).string_field(b"fallback", 1),
                Some("Golden Dandelion")
            );
        } else {
            assert_eq!(r.take(4), Some(&[230, 1, 2, 0][..]));
        }
        assert_eq!(r.var(), Some(1));
        assert_eq!(r.var(), Some(if v == 774 { 1016 } else { 1017 }));
        assert_eq!(r.take(3), Some(&[1, 0, 9][..]));
        let label = r.tag().unwrap();
        assert_eq!(
            Reader::new(&label[1..]).string_field(b"fallback", 1),
            Some("Ice Ball")
        );
        assert_eq!(r.take(5), Some(&[1, 229, 1, 1, 0][..]));
        assert_eq!(&bytes[r.pos..], tail);
    }
}

#[test]
fn missing_entity_names_yield_to_real_names_and_return_on_clear() {
    for v in [774, 775, 776, 777, 778, 779] {
        let mut tracker = entity::Tracker::default();
        let mut extras = Vec::new();
        let mut spawn = vec![11];
        spawn.extend([0; 16]);
        var(&mut spawn, 135);
        spawn.extend([0; 29]);
        play::translate(Version(v), 1, &mut spawn, &mut extras, &mut tracker).unwrap();
        if v >= 776 {
            assert!(extras.is_empty());
            continue;
        }
        assert_eq!(extras.len(), 1);
        assert_eq!(extras[0].packet_id, if v == 774 { 97 } else { 99 });
        assert_eq!(
            extras[0].payload,
            b"\x0b\x02\x06\x01\x08\0\x0bSulfur Cube\xff"
        );
        let mut custom = b"\x0b\x02\x06\x01\x08\0\x03Bob\xff".to_vec();
        let original = custom.clone();
        play::translate(Version(v), 102, &mut custom, &mut extras, &mut tracker).unwrap();
        assert_eq!(custom, original);
        let mut clear = vec![11, 2, 6, 0, 255];
        play::translate(Version(v), 102, &mut clear, &mut extras, &mut tracker).unwrap();
        assert_eq!(clear, extras[0].payload);
    }
}

#[test]
fn entity_tooltips_keep_existing_fallback_and_uuid() {
    let hover = |id: &str| {
        let mut data = vec![10];
        string_tag(&mut data, "fallback", "Cold mob");
        string_tag(&mut data, "translate", "entity.minecraft.frostbite");
        data.extend(b"\x0a\0\x0bhover_event");
        string_tag(&mut data, "action", "show_entity");
        string_tag(&mut data, "uuid", "00000000-0000-0000-0000-000000000001");
        string_tag(&mut data, "id", id);
        if id == "zombie" {
            string_tag(&mut data, "name", "Frostbite");
        }
        data.extend([0, 0, 0]);
        data
    };
    assert_eq!(
        play(774, 125, hover("minecraft:frostbite")).1,
        hover("zombie")
    );
    assert_eq!(play(777, 125, hover("player")).1, hover("player"));
}

#[test]
fn creative_move_preserves_ice_ball_without_converting_ordinary_snowballs() {
    let mut stack = vec![1];
    var(&mut stack, 1156);
    stack.extend([0, 0]);
    for (v, substitute) in [(774, 1016), (775, 1017), (776, 1044), (777, 1132)] {
        let rendered = play(v, 99, stack.clone()).1;
        let mut r = Reader::new(&rendered);
        assert_eq!(r.var(), Some(1));
        assert_eq!(r.var(), Some(substitute));
        assert_eq!(r.take(3), Some(&[1, 0, 9][..]));
        let tag = r.tag().unwrap();
        assert!(r.done());
        assert_eq!(
            Reader::new(&tag[1..]).string_field(b"fallback", 1),
            Some("Ice Ball")
        );
        let mut packet = vec![0, 44, 1];
        var(&mut packet, substitute);
        let mut plain = packet.clone();
        packet.extend([1, 0, 9]);
        wire::blob(&mut packet, tag);
        let mut output = Vec::new();
        items::creative(&mut Reader::new(&packet), &mut output, Version(v)).unwrap();
        assert_eq!(&output[2..], stack.as_slice());
        plain.extend([0, 0]);
        output.clear();
        items::creative(&mut Reader::new(&plain), &mut output, Version(v)).unwrap();
        assert_eq!(Reader::new(&output[3..]).var(), Some(1155));
        assert_eq!(component::original_item(tag, 1, Version(v)), None);
    }
    assert_eq!(play(778, 99, stack.clone()).1, stack);
}

#[test]
fn pot_faces_follow_the_old_order_in_chunks_and_updates() {
    let mut pot = b"\x0a\x0a\0\x06sherds\x0a\0\x05front".to_vec();
    string_tag(&mut pot, "id", "minecraft:archer_pottery_sherd");
    pot.extend(b"\0\x0a\0\x04back");
    string_tag(&mut pot, "id", "minecraft:flow_pottery_sherd");
    pot.extend(b"\0\0\x03\0\x01y\xff\xff\xff\xdf\0");
    let mut legacy = b"\x0a\x09\0\x06sherds\x08\0\0\0\x04".to_vec();
    for item in [
        "minecraft:flow_pottery_sherd",
        "minecraft:brick",
        "minecraft:brick",
        "minecraft:archer_pottery_sherd",
    ] {
        wire::name(&mut legacy, item.as_bytes()).unwrap();
    }
    legacy.extend(b"\x03\0\x01y\xff\xff\xff\xdf\0");
    let mut update = vec![0; 8];
    update.push(41);
    update.extend(&pot);
    let mut chunk = vec![0; 9];
    wire::blob(&mut chunk, &[0; 8]);
    chunk.extend([1, 64, 255, 223, 41]);
    chunk.extend(&pot);
    chunk.extend([0; 6]);
    for (v, id) in [(774, 42), (775, 42), (776, 41), (777, 41)] {
        let expected = if v < 777 { &legacy } else { &pot };
        let data = play(v, 7, update.clone()).1;
        assert_eq!(data[8], id);
        assert_eq!(&data[9..], expected);
        let data = play(v, 47, chunk.clone()).1;
        let mut r = Reader::new(&data[9..]);
        r.blob().unwrap();
        assert_eq!(r.take(5), Some(&[1, 64, 255, 223, id][..]));
        assert_eq!(r.tag(), Some(expected.as_slice()));
        assert_eq!(r.take(6), Some(&[0; 6][..]));
        assert!(r.done());
    }
}

#[test]
fn jukebox_playlist_uses_the_same_27_slots_on_older_clients() {
    let data = vec![1, 8, 8, 0, 1, b'J'];
    for v in 774..778 {
        assert_eq!(play(v, 61, data.clone()).1, [1, 2, 8, 0, 1, b'J']);
    }
    assert_eq!(play(778, 61, data.clone()).1, data);
}

#[test]
fn recipe_previews_keep_the_base_item_and_inline_trim_description() {
    let input = vec![
        1, 3, 2, 4, 1, 7, 4, 1, 3, 4, 2, 9, 8, 4, 1, 4, 2, 0, 1, b'a', 8, 0, 1, b'b', 0,
    ];
    assert_eq!(
        play(774, 65, input.clone()).1,
        [
            1, 3, 2, 1, 2, 2, 5, 2, 1, 2, 2, 0, 1, b'a', 8, 0, 1, b'b', 0
        ]
    );
    for v in 775..778 {
        assert_eq!(play(v, 65, input.clone()).1, input);
    }
}

#[test]
fn serverbound_ids_list_every_client_packet() {
    for protocol in 774..779 {
        let v = Version(protocol);
        for &id in tables::SERVER[v.index()] {
            assert!((0..=68).contains(&id));
        }
    }
}

#[test]
fn login_and_configuration_cover_every_protocol() {
    for (protocol, trim, known_packs) in [
        (774, 17, 14),
        (775, 17, 14),
        (776, 1, 14),
        (777, 1, 15),
        (778, 0, 15),
    ] {
        let v = Version(protocol);
        let mut data = vec![1; 16];
        text(&mut data, "Player");
        data.push(0);
        data.extend([2; 16]);
        data.push(3);
        let n = data.len();
        assert_eq!(connection(v, State::Login, 2, &mut data), Some(2));
        assert_eq!(data.len(), n - trim);
        assert_eq!(
            connection(v, State::Config, 15, &mut Vec::new()),
            Some(known_packs)
        );
        assert_eq!(
            connection(v, State::Config, 21, &mut Vec::new()),
            (protocol == 778).then_some(21)
        );
        let mut registry = Vec::new();
        text(&mut registry, "minecraft:world_clock");
        registry.push(0);
        assert_eq!(
            connection(v, State::Config, 7, &mut registry),
            (protocol >= 775).then_some(7)
        );
    }
}

#[test]
fn loot_conditions_are_renamed_without_changing_effect_types() {
    let mut data = Vec::new();
    text(&mut data, "minecraft:enchantment");
    data.push(1);
    text(&mut data, "minecraft:test");
    data.extend([1, 10]);
    data.extend(b"\x0a\x00\x06effect\x08\x00\x04type\x00\x03add\x00");
    data.extend(b"\x0a\x00\x0crequirements\x08\x00\x04type\x00\x06all_of\x09\x00\x05terms\x0a\x00\x00\x00\x01\x08\x00\x04type\x00\x08inverted\x00\x00\x00");
    let original = data.clone();
    assert_eq!(
        connection(Version(777), State::Config, 7, &mut data),
        Some(7)
    );
    assert_eq!(data, original);
    assert_eq!(
        connection(Version(774), State::Config, 7, &mut data),
        Some(7)
    );
    let s = std::str::from_utf8(&data).unwrap();
    assert_eq!(s.matches("condition").count(), 2);
    assert_eq!(s.matches("type").count(), 1);
    assert!(s.contains("type\0\x03add"));
}

#[test]
fn filters_registry_groups_and_expands_flowing_fluids() {
    let mut src = vec![2];
    text(&mut src, "minecraft:block_sound_set");
    src.push(0);
    text(&mut src, "minecraft:fluid");
    src.push(1);
    text(&mut src, "minecraft:water");
    src.extend([1, 1]);
    for p in 774..778 {
        let mut result = src.clone();
        assert_eq!(
            connection(Version(p), State::Config, 14, &mut result),
            Some(if p == 777 { 14 } else { 13 })
        );
        let mut r = Reader::new(&result);
        assert_eq!(r.var(), Some(1));
        assert_eq!(r.text(), Some("minecraft:fluid"));
        assert_eq!(r.var(), Some(1));
        assert_eq!(r.text(), Some("minecraft:water"));
        assert_eq!(r.take(3), Some(&[2, 1, 2][..]));
        assert!(r.done());
    }
}

#[test]
fn join_and_respawn_rebuild_spawn_information() {
    let mut prefix = vec![0, 0, 0, 8, 0, 1];
    text(&mut prefix, "minecraft:overworld");
    prefix.extend([20, 4, 4, 0, 1, 0]);
    let mut world = vec![0];
    text(&mut world, "minecraft:overworld");
    let mut info = world.clone();
    info.extend([1, 0, 0, 0, 10, 63]);
    for (p, target) in [(774, 48), (775, 49), (776, 49), (777, 50), (778, 51)] {
        let mut expected = world.clone();
        if p != 778 {
            expected.extend([0; 8]);
        }
        expected.extend([1, if p < 777 { 255 } else { 0 }]);
        if p != 778 {
            expected.push(0);
        }
        expected.extend([0, 0, 10, 63]);
        let join = [prefix.as_slice(), info.as_slice(), &[1, 0]].concat();
        let tail: &[u8] = if p < 776 { &[0] } else { &[1, 0] };
        assert_eq!(
            play(p, 51, join),
            (target, [prefix.as_slice(), &expected, tail].concat())
        );
        let respawn = [info.as_slice(), &[3]].concat();
        expected.push(3);
        assert_eq!(play(p, 85, respawn).1, expected);
    }
}

#[test]
fn clock_sync_with_no_updates_preserves_pause_and_day_time() {
    for rate in [0f32, 1., 2.] {
        let mut tracker = entity::Tracker::default();
        let mut clock = 10i64.to_be_bytes().to_vec();
        clock.extend([1, 0]);
        long(&mut clock, 12345);
        clock.extend([0; 4]);
        clock.extend(rate.to_be_bytes());
        let mut sync = 30i64.to_be_bytes().to_vec();
        sync.push(0);
        for (mut input, ticks) in [(clock, 12345i64), (sync, 12345 + 20 * rate as i64)] {
            assert_eq!(
                play::translate(Version(774), 116, &mut input, &mut Vec::new(), &mut tracker),
                Some(111)
            );
            assert_eq!(&input[8..16], &ticks.to_be_bytes());
            assert_eq!(input[16], u8::from(rate > 0.));
        }
    }
}

#[test]
fn remaps_motion_and_head_yaw_separately() {
    let mut input = vec![17, 0];
    input.extend([0; 32]);
    input.extend(90f32.to_be_bytes());
    input.push(1);
    let mut extra = Vec::new();
    assert_eq!(
        play::translate(
            Version(774),
            36,
            &mut input,
            &mut extra,
            &mut entity::Tracker::default()
        ),
        Some(35)
    );
    assert_eq!(input.len(), 58);
    assert_eq!(input[57], 1);
    assert_eq!(extra.len(), 1);
    assert_eq!(extra[0].packet_id, 81);
    assert_eq!(extra[0].payload, [17, 64]);
    let path = vec![17, 5, 0, 1, 0, 2, 0, 3, 0, 4, 1, 0, 1, 0, 2, 0, 3, 66, 77];
    assert_eq!(play(774, 56, path).1, [17, 0, 3, 0, 5, 0, 7, 66, 77, 1]);
    assert_eq!(play(774, 58, vec![17, 1, 4, 8]).1, [17, 4, 8, 1]);
    assert_eq!(play(774, 124, vec![17, 1, 1, 6]), (2, vec![17, 3]));
}

#[test]
fn age_and_sound_fields_do_not_overrun_old_chicken_metadata() {
    let variant = vec![5, 18, 30, 1, 19, 31, 0, 255];
    assert_eq!(
        play(774, 102, variant.clone()),
        (97, vec![5, 17, 27, 1, 255])
    );
    assert_eq!(play(775, 102, variant.clone()).1, variant);
    let mut tracker = entity::Tracker::default();
    let mut add = vec![5];
    add.extend([0; 16]);
    add.push(26);
    add.extend([0; 29]);
    let mut metadata = vec![5, 16, 8, 1, 17, 8, 1, 18, 30, 0, 255];
    assert_eq!(
        play::translate(Version(774), 1, &mut add, &mut Vec::new(), &mut tracker),
        Some(1)
    );
    assert_eq!(
        play::translate(
            Version(774),
            102,
            &mut metadata,
            &mut Vec::new(),
            &mut tracker
        ),
        Some(97)
    );
    assert_eq!(metadata, [5, 16, 8, 1, 17, 27, 0, 255]);
}

#[test]
fn particle_arguments_follow_the_legacy_count() {
    let mut src = vec![40, 1, 0];
    src.extend([0; 36]);
    for _ in 0..3 {
        src.extend(2f32.to_be_bytes());
    }
    src.extend([10, 0]);
    let (id, data) = play(774, 49, src);
    assert_eq!(id, 46);
    assert_eq!(&data[..2], &[0, 1]);
    assert_eq!(&data[38..42], &2f32.to_be_bytes());
    assert_eq!(&data[42..], &[0, 0, 0, 10, 32]);
}

#[test]
fn operator_command_arguments_do_not_require_a_client_recipe_registry() {
    for protocol in 774..778 {
        for (src, registry, dst) in [
            (43, "minecraft:recipe", 47),
            (43, "minecraft:worldgen/template_pool", 47),
            (45, "minecraft:worldgen/structure", 45),
            (46, "minecraft:test_instance", 36),
            (43, "minecraft:enchantment", 46),
            (45, "minecraft:worldgen/biome", 44),
        ] {
            let mut input = vec![2, 0, 1, 1, 6, 0, 1, b'a', src];
            text(&mut input, registry);
            input.push(0);
            let mut expected = vec![2, 0, 1, 1, 6, 0, 1, b'a', dst];
            if dst != 36 {
                text(&mut expected, registry);
            }
            expected.push(0);
            assert_eq!(play(protocol, 17, input).1, expected);
        }
    }
}

#[test]
fn chicken_step_sound_exists_in_each_recipient_registry() {
    let mut input = Vec::new();
    text(&mut input, "minecraft:chicken_sound_variant");
    input.push(1);
    text(&mut input, "minecraft:picky");
    input.extend([1, 10]);
    input.extend(b"\x08\0\x0astep_sound");
    let name = b"minecraft:entity.chicken_picky.step";
    input.extend((name.len() as u16).to_be_bytes());
    input.extend(name);
    input.push(0);
    for protocol in 774..779 {
        let mut data = input.clone();
        let result = connection(Version(protocol), State::Config, 7, &mut data);
        if protocol == 774 {
            assert!(result.is_none());
            continue;
        }
        assert_eq!(result, Some(7));
        if protocol == 778 {
            assert_eq!(data, input);
            continue;
        }
        let mut r = Reader::new(&data);
        r.text().unwrap();
        r.take(1).unwrap();
        r.text().unwrap();
        r.take(3).unwrap();
        assert_eq!(r.name(), Some(b"step_sound".as_slice()));
        assert_eq!(r.name(), Some(b"minecraft:entity.chicken.step".as_slice()));
        assert_eq!(r.byte(), Some(0));
        assert!(r.done());
    }
}

#[test]
fn legacy_commands_get_a_string_mode_and_named_suggestions() {
    let mut src = vec![2, 0, 1, 1, 22, 0];
    text(&mut src, "message");
    src.extend([20, 4, 1]);
    text(&mut src, "hello");
    src.push(0);
    let mut expected = vec![2, 0, 1, 1, 22, 0];
    text(&mut expected, "message");
    expected.extend([5, 2]);
    text(&mut expected, "minecraft:ask_server");
    expected.push(0);
    assert_eq!(play(774, 17, src), (16, expected));
}

#[test]
fn advancements_move_coordinates_before_requirements_and_swap_template_order() {
    let mut src = vec![1, 1, 1, b'a', 0, 1, 8, 0, 0, 8, 0, 0];
    let mut expected = src.clone();
    var(&mut src, 1073);
    src.extend([1, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, b'x', 1]);
    src.extend([9; 8]);
    src.extend([0, 0, 1]);
    expected.push(1);
    var(&mut expected, 936);
    expected.extend([0; 7]);
    expected.extend([9; 8]);
    expected.extend([1, 1, 1, b'x', 1, 0, 0, 1]);
    assert_eq!(play(774, 134, src), (128, expected));
}

#[test]
fn inventory_click_and_creative_use_the_native_item_id() {
    for (p, sword, creative, click) in [
        (774, 936, 55, 17),
        (775, 937, 56, 18),
        (776, 964, 56, 18),
        (777, 1050, 57, 18),
        (778, 1073, 57, 18),
    ] {
        let mut stack = vec![1];
        var(&mut stack, 1073);
        stack.extend([1, 0, 3, 9]);
        let mut target = vec![1];
        var(&mut target, sword);
        target.extend([1, 0, 3, 9]);
        assert_eq!(play(p, 99, stack).1, target);
        let mut data = vec![0, 36, 1];
        var(&mut data, sword);
        data.extend([1, 0, 3, 1, 9]);
        assert_eq!(
            serverbound::translate(Version(p), creative, &mut data, false),
            Some(57)
        );
        assert_eq!(Reader::new(&data[3..]).var(), Some(1073));
        let mut data = vec![0, 1, 0, 9, 0, 0, 1, 0, 9, 1];
        var(&mut data, sword);
        data.extend([1, 1, 3, 1, 2, 3, 4, 0, 0]);
        assert_eq!(
            serverbound::translate(Version(p), click, &mut data, false),
            Some(18)
        );
        assert_eq!(Reader::new(&data[10..]).var(), Some(1073));
    }
}

#[test]
fn creative_container_converts_nested_templates_and_patch_lengths() {
    let mut payload = vec![0, 36, 1, 1, 3, 0, 73];
    let mut container = vec![2, 0, 1];
    var(&mut container, 936);
    container.extend([1, 0, 3, 8]);
    wire::blob(&mut payload, &container);
    payload.extend([18, 4, 0, 2, 73, 48, 40, 2, 1, 6]);
    assert_eq!(
        serverbound::translate(Version(774), 55, &mut payload, false),
        Some(57)
    );
    let mut expected = vec![0, 36, 1, 1, 4, 0, 78, 10, 2, 0, 1];
    var(&mut expected, 1073);
    expected.extend([
        1, 1, 0, 3, 8, 18, 5, 0, 0, 2, 78, 53, 40, 2, 1, 6, 41, 2, 1, 6,
    ]);
    assert_eq!(payload, expected);
    let mut stack = vec![1, 1, 4, 0, 78];
    stack.extend_from_slice(&expected[8..18]);
    stack.extend([18, 0, 0, 2, 78, 53, 40, 1, 6, 41, 1, 6]);
    let mut old = vec![1, 1, 3, 0, 73];
    old.extend_from_slice(&container);
    old.extend([18, 0, 2, 73, 48, 40, 1, 6]);
    assert_eq!(play(774, 99, stack).1, old);
}

#[test]
fn item_holders_and_optional_sounds_keep_following_fields_aligned() {
    let src = vec![
        1, 1, 5, 0, 8, 3, 105, 2, 67, 3, 24, 0, 0, 0, 0, 1, 0, 1, 0, 3, 8,
    ];
    for (v, chicken, jukebox) in [(774, 93, 62), (775, 97, 64), (776, 98, 64), (777, 104, 66)] {
        let mut expected = vec![1, 1, 5, 0];
        for (id, value) in [(8, 3), (chicken, 2), (jukebox, 3)] {
            expected.push(id);
            if v == 774 {
                expected.push(1);
            }
            expected.push(value);
        }
        expected.extend([24, 0, 0, 0, 0, 1, 0]);
        text(&mut expected, "minecraft:intentionally_empty");
        expected.extend([0, 1, 0, 3, 8]);
        assert_eq!(play(v, 99, src.clone()).1, expected);
    }
}

#[test]
fn creative_rejects_truncated_or_overlong_component_frames() {
    for frame in [&[0][..], &[2, 9], &[2, 9, 1]] {
        let mut data = vec![0, 36, 1, 1, 1, 0, 3];
        data.extend_from_slice(frame);
        let original = data.clone();
        assert_eq!(
            serverbound::translate(Version(774), 55, &mut data, false),
            None
        );
        assert_eq!(data, original);
    }
}

#[test]
fn old_interaction_actions_split_into_native_packets() {
    for (spectator, packet, value) in [(false, 1, 14), (true, 63, 15)] {
        let mut bytes = vec![14, 1, 0];
        assert_eq!(
            serverbound::translate(Version(774), 25, &mut bytes, spectator),
            Some(packet)
        );
        assert_eq!(bytes, [value]);
    }
    let mut bytes = vec![14, 2];
    bytes.extend([0; 12]);
    bytes.extend([1, 1]);
    assert_eq!(
        serverbound::translate(Version(774), 25, &mut bytes, false),
        Some(26)
    );
    assert_eq!(bytes, [14, 1, 0, 1]);
    assert_eq!(
        serverbound::translate(Version(774), 25, &mut vec![14, 0, 0, 1], false),
        None
    );
    assert_eq!(
        serverbound::translate(Version(774), 60, &mut vec![0], false),
        Some(46)
    );
}

#[test]
fn dig_swap_and_release_keep_position_and_sequence() {
    for (action, native) in [0, 2, 3, 4, 5, 6, 8, 9].into_iter().enumerate() {
        let mut packet = vec![action as u8];
        packet.extend([1; 9]);
        var(&mut packet, 300);
        let before = packet.clone();
        assert_eq!(
            serverbound::translate(Version(774), 40, &mut packet, false),
            Some(41)
        );
        assert_eq!(packet[0], native);
        assert_eq!(&packet[1..], &before[1..]);
    }
    for (old, native, size) in [
        (27, 28, 8),
        (30, 31, 33),
        (10, 11, 4),
        (12, 13, 0),
        (43, 44, 0),
    ] {
        let mut data = vec![0; size];
        assert_eq!(
            serverbound::translate(Version(774), old, &mut data, false),
            Some(native)
        );
        assert_eq!(data, vec![0; size]);
    }
}

#[test]
fn signs_and_game_rules_use_new_field_order() {
    let mut data = vec![0; 8];
    data.extend([1, 1, b'a', 0, 0, 0]);
    assert_eq!(
        serverbound::translate(Version(774), 59, &mut data, false),
        Some(62)
    );
    assert_eq!(&data[8..], &[1, b'a', 0, 0, 0, 1]);
    let mut data = vec![1];
    text(&mut data, "minecraft:keep_inventory");
    text(&mut data, "true");
    assert_eq!(
        serverbound::translate(Version(778), 58, &mut data, false),
        Some(58)
    );
    assert_eq!(data, b"\x01\x12\x04true");
}

#[test]
fn invalid_payloads_leave_original_bytes_unchanged() {
    for id in [1, 17, 19, 36, 47, 49, 51, 85, 99, 102, 134] {
        let mut data = vec![128; 3];
        assert_eq!(
            play::translate(
                Version(774),
                id,
                &mut data,
                &mut Vec::new(),
                &mut entity::Tracker::default()
            ),
            None
        );
        assert_eq!(data, [128; 3]);
    }
    assert!(map(tables::ITEM[0], -1).is_none());
    assert!(map(tables::ITEM[0], i32::MAX).is_none());
}
