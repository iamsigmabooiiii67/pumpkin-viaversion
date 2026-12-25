use crate::tables::*;
use crate::wire::{Reader, name, text, var};
use crate::{Version, map};
use std::sync::atomic::{AtomicUsize, Ordering};

// Pumpkin shares one biome registry across the server. We preserve its entry order.
static BIOME_BITS: AtomicUsize = AtomicUsize::new(7);

pub fn biome_bits() -> usize {
    BIOME_BITS.load(Ordering::Relaxed)
}

fn supported(v: Version, name: &str) -> bool {
    let since = match name.trim_start_matches("minecraft:") {
        "world_clock"
        | "cat_sound_variant"
        | "cow_sound_variant"
        | "pig_sound_variant"
        | "chicken_sound_variant" => 775,
        "sulfur_cube_archetype" => 776,
        "test_instance"
        | "test_environment"
        | "decorated_pot_pattern"
        | "block_transformer"
        | "worldgen/block_state_provider" => 777,
        "block_sound_set" | "dispense_behavior" => 778,
        _ => 774,
    };
    v.0 >= since
}

pub fn tags(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let mut data = Vec::with_capacity(r.bytes.len());
    let mut kept = 0;
    for _ in 0..r.count(4096)? {
        let registry = r.text()?;
        let keep = supported(v, registry);
        let table = match registry.trim_start_matches("minecraft:") {
            "item" => Some(ITEM[v.index()]),
            "block" => Some(BLOCK[v.index()]),
            "entity_type" => Some(ENTITY_TYPE[v.index()]),
            "game_event" => Some(GAME_EVENT[v.index()]),
            "fluid" => Some(FLUID[v.index()]),
            "potion" => Some(POTION[v.index()]),
            "mob_effect" => Some(MOB_EFFECT[v.index()]),
            "block_entity_type" => Some(BLOCK_ENTITY_TYPE[v.index()]),
            _ => None,
        };
        let n = r.count(65536)?;
        if keep {
            text(&mut data, registry);
            var(&mut data, n as i32);
            kept += 1;
        }
        for _ in 0..n {
            let name = r.text()?;
            let len = r.count(r.bytes.len())?;
            let mut entries = Vec::new();
            for _ in 0..len {
                let id = r.var()?;
                if !keep {
                    continue;
                }
                match table {
                    Some(t) => {
                        if let Some(mapped) = map(t, id) {
                            entries.push(mapped);
                        }
                        if registry == "minecraft:fluid" && v.0 < 778 && (1..=2).contains(&id) {
                            entries.push(id * 2 - 1);
                        }
                    }
                    None => entries.push(id),
                }
            }
            if !keep {
                continue;
            }
            let name = match (registry, name) {
                ("minecraft:entity_type", "minecraft:immune_to_freezing") => {
                    "minecraft:freeze_immune_entity_types"
                }
                ("minecraft:block", "minecraft:convertible_to_mud") if v.0 < 777 => {
                    "minecraft:convertable_to_mud"
                }
                ("minecraft:block", key) if v.0 == 774 => match key {
                    "minecraft:supports_dry_vegetation" => "minecraft:dry_vegetation_may_place_on",
                    "minecraft:supports_bamboo" => "minecraft:bamboo_plantable_on",
                    "minecraft:supports_small_dripleaf" => "minecraft:small_dripleaf_placeable",
                    "minecraft:supports_big_dripleaf" => "minecraft:big_dripleaf_placeable",
                    "minecraft:overrides_mushroom_light_requirement" => {
                        "minecraft:mushroom_grow_block"
                    }
                    "minecraft:support_override_snow_layer" => {
                        "minecraft:snow_layer_can_survive_on"
                    }
                    "minecraft:cannot_support_snow_layer" => {
                        "minecraft:snow_layer_cannot_survive_on"
                    }
                    _ => key,
                },
                _ => name,
            };
            text(&mut data, name);
            if table.is_some() {
                entries.sort_unstable();
                entries.dedup();
            }
            var(&mut data, entries.len() as i32);
            for id in entries {
                var(&mut data, id);
            }
        }
    }
    var(out, kept);
    out.extend_from_slice(&data);
    Some(())
}

fn string_field(out: &mut Vec<u8>, field: &str, value: &str) -> Option<()> {
    out.push(8);
    name(out, field.as_bytes())?;
    name(out, value.as_bytes())
}

fn provider(raw: &[u8], out: &mut Vec<u8>) -> Option<()> {
    let mut r = Reader::new(raw);
    let mut id = None;
    let mut props = None;
    loop {
        let kind = r.byte()?;
        if kind == 0 {
            break;
        }
        let key = r.name()?;
        match (kind, key) {
            (8, b"id") => id = Some(r.name()?),
            (10, b"properties") => {
                let start = r.pos;
                r.skip_tag(kind, 0)?;
                props = Some(&raw[start..r.pos]);
            }
            _ => {
                out.extend_from_slice(raw);
                return Some(());
            }
        }
    }
    string_field(out, "type", "minecraft:simple_state_provider")?;
    out.push(10);
    name(out, b"state")?;
    out.push(8);
    name(out, b"Name")?;
    name(out, id?)?;
    if let Some(data) = props {
        out.push(10);
        name(out, b"Properties")?;
        out.extend_from_slice(data);
    }
    out.extend([0, 0]);
    Some(())
}

fn transform(
    r: &mut Reader,
    out: &mut Vec<u8>,
    v: Version,
    registry: &str,
    parent: &str,
    kind: u8,
    depth: usize,
) -> Option<()> {
    if depth > 64 {
        return None;
    }
    if kind == 9 {
        let element = r.byte()?;
        let len = r.int()?;
        if len < 0 || len as usize > r.bytes.len() - r.pos || (element == 0 && len > 0) {
            return None;
        }
        out.push(element);
        out.extend_from_slice(&len.to_be_bytes());
        for _ in 0..len {
            transform(r, out, v, registry, parent, element, depth + 1)?;
        }
        return Some(());
    }
    if kind != 10 {
        let start = r.pos;
        r.skip_tag(kind, depth)?;
        out.extend_from_slice(&r.bytes[start..r.pos]);
        return Some(());
    }
    loop {
        let kind = r.byte()?;
        if kind == 0 {
            break;
        }
        let key = std::str::from_utf8(r.name()?).ok()?;
        if UNKNOWN_ENV[v.index()].contains(&key) || (v.0 == 774 && key == "default_clock") {
            r.skip_tag(kind, depth)?;
            continue;
        }
        if registry == "wolf_sound_variant" && v.0 == 774 && depth == 0 {
            if key == "adult_sounds" && kind == 10 {
                transform(r, out, v, registry, key, kind, depth + 1)?;
                out.pop();
            } else {
                r.skip_tag(kind, depth)?;
            }
            continue;
        }
        if registry == "trim_material" && v.0 < 777 && key == "palette_id" && kind == 8 {
            let palette = std::str::from_utf8(r.name()?).ok()?;
            string_field(out, "asset_name", palette.rsplit(['/', ':']).next()?)?;
            continue;
        }
        let legacy_enchantment = registry == "enchantment" && v.0 < 777;
        let mut target_key = key;
        if legacy_enchantment {
            // A loot condition and an effect both have a type. Only the former changed name.
            if key == "type" && matches!(parent, "requirements" | "terms" | "term") {
                target_key = "condition";
            }
            if v.0 < 776 && parent == "predicate" && key.starts_with("minecraft:") {
                target_key = match key {
                    "minecraft:entity_type" => "type",
                    "minecraft:type_specific/player" => {
                        r.skip_tag(kind, depth)?;
                        continue;
                    }
                    _ => key.trim_start_matches("minecraft:"),
                };
            }
            if key == "terms" && kind == 10 {
                out.push(9);
                name(out, b"terms")?;
                out.extend([10, 0, 0, 0, 1]);
                transform(r, out, v, registry, key, kind, depth + 1)?;
                continue;
            }
        }
        out.push(kind);
        name(out, target_key.as_bytes())?;
        if legacy_enchantment && key == "block_state" && kind == 10 {
            let start = r.pos;
            r.skip_tag(kind, depth)?;
            provider(&r.bytes[start..r.pos], out)?;
            continue;
        }
        if kind == 8 {
            let bytes = r.name()?;
            let Ok(value) = std::str::from_utf8(bytes) else {
                name(out, bytes)?;
                continue;
            };
            let replacement = match (key, value) {
                ("type", _) if registry == "worldgen/biome" && parent == "monster" => {
                    let entity = value.strip_prefix("minecraft:").unwrap_or(value);
                    if let Some(entry) = ENTITY_TYPE_NAMES.named(v, entity) {
                        name(out, format!("minecraft:{}", entry.substitute).as_bytes())?;
                        continue;
                    }
                    value
                }
                ("id", _) if legacy_enchantment && parent == "tags" => {
                    value.trim_start_matches('#')
                }
                ("modifier", "append" | "overlay") if v.0 < 777 => "override",
                (_, "minecraft:entity.chicken_picky.step") if v.0 < 778 => {
                    "minecraft:entity.chicken.step"
                }
                (_, "minecraft:music_disc.flurry") if v.0 < 778 => "minecraft:music_disc.cat",
                (_, "minecraft:music_disc.bounce") if v.0 < 776 => "minecraft:music_disc.cat",
                (_, "minecraft:music.overworld.sulfur_caves") if v.0 < 776 => {
                    "minecraft:music.overworld.dripstone_caves"
                }
                ("asset_id", _)
                    if v.0 == 774
                        && matches!(
                            registry,
                            "pig_variant"
                                | "cow_variant"
                                | "frog_variant"
                                | "chicken_variant"
                                | "cat_variant"
                        ) =>
                {
                    let animal = registry.strip_suffix("_variant")?;
                    if let Some((base, suffix)) = value.rsplit_once(&format!("/{animal}_")) {
                        let asset = if animal == "cat" {
                            format!("{base}/{suffix}")
                        } else {
                            format!("{base}/{suffix}_{animal}")
                        };
                        name(out, asset.as_bytes())?;
                        continue;
                    }
                    value
                }
                _ => value,
            };
            name(out, replacement.as_bytes())?;
            continue;
        }
        transform(r, out, v, registry, key, kind, depth + 1)?;
    }
    out.push(0);
    Some(())
}

pub fn data(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let registry = r.text()?;
    if !supported(v, registry) {
        return None;
    }
    let n = r.count(65536)?;
    text(out, registry);
    var(out, n as i32);
    let key = registry.trim_start_matches("minecraft:");
    if key == "worldgen/biome" {
        BIOME_BITS.store(if n > 128 { 8 } else { 7 }, Ordering::Relaxed);
    }
    if !matches!(
        key,
        "worldgen/biome"
            | "dimension_type"
            | "timeline"
            | "enchantment"
            | "wolf_sound_variant"
            | "trim_material"
            | "jukebox_song"
            | "cat_variant"
            | "cow_variant"
            | "pig_variant"
            | "chicken_variant"
            | "chicken_sound_variant"
            | "frog_variant"
    ) {
        r.rest(out);
        return Some(());
    }
    for _ in 0..n {
        text(out, r.text()?);
        let present = r.flag()?;
        out.push(present as u8);
        if present {
            let kind = r.byte()?;
            out.push(kind);
            transform(r, out, v, key, "", kind, 0)?;
        }
    }
    Some(())
}
