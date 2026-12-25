use crate::{
    RawPacket, Version, chunk, component, entity, items, map, registry, rewrite, tables::*,
    transfer, wire::*,
};

fn spawn_info(r: &mut Reader, out: &mut Vec<u8>, v: Version, login: bool) -> Option<()> {
    if login {
        r.take(5)?;
        for _ in 0..r.count(65536)? {
            r.blob()?;
        }
        for _ in 0..3 {
            r.var()?;
        }
        r.take(3)?;
    }
    r.var()?;
    r.blob()?;
    out.extend_from_slice(&r.bytes[..r.pos]);
    out.extend([0; 8]);
    let mode = r.count(3)?;
    let previous = r.count(4)?;
    out.push(mode as u8);
    out.push(if v.0 < 777 {
        (previous as u8).wrapping_sub(1)
    } else {
        previous as u8
    });
    out.push(0);
    let start = r.pos;
    r.flag()?;
    if r.flag()? {
        r.blob()?;
        r.take(8)?;
    }
    r.var()?;
    r.var()?;
    out.extend_from_slice(&r.bytes[start..r.pos]);
    if login {
        let online = r.flag()?;
        if v.0 >= 776 {
            out.push(online as u8);
        }
    }
    r.copy(out, 1)
}

fn clock(r: &mut Reader, out: &mut Vec<u8>, tracker: &mut entity::Tracker) -> Option<()> {
    let age = i64::from_be_bytes(r.take(8)?.try_into().ok()?);
    out.extend_from_slice(&age.to_be_bytes());
    let mut chosen = None;
    for _ in 0..r.count(1024)? {
        let id = r.var()?;
        let ticks = r.long()?;
        r.take(4)?;
        let rate = r.float()?;
        if id == 0 || chosen.is_none() {
            chosen = Some((ticks, rate));
        }
    }
    // Periodic game-time syncs have no clock entries. Advance the last day time
    // by the elapsed game ticks, respecting frozen and accelerated clocks.
    let (ticks, rate) = if let Some((ticks, rate)) = chosen {
        tracker.clock = Some((age, ticks, rate));
        (ticks, rate)
    } else if let Some((last, ticks, rate)) = tracker.clock {
        let elapsed = age.saturating_sub(last) as f64 * f64::from(rate);
        (ticks.saturating_add(elapsed as i64), rate)
    } else {
        (age, 1.)
    };
    out.extend_from_slice(&ticks.to_be_bytes());
    out.push((rate > 0.) as u8);
    Some(())
}

fn commands(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let n = r.count(262144)?;
    var(out, n as i32);
    for _ in 0..n {
        let flags = r.byte()?;
        out.push(flags);
        let start = r.pos;
        for _ in 0..r.count(n)? {
            r.count(n.checked_sub(1)?)?;
        }
        if flags & 8 != 0 {
            r.var()?;
        }
        if flags & 3 != 0 {
            r.blob()?;
        }
        out.extend_from_slice(&r.bytes[start..r.pos]);
        if flags & 3 != 2 {
            continue;
        }
        let parser = r.var()?;
        // 26.4 merged resource keys with registry-backed arguments. Older
        // clients throw during command tree construction for server-only registries.
        let registry = if matches!(parser, 43 | 45 | 46) {
            Some(r.text()?)
        } else {
            None
        };
        let mapped = match (parser, registry.map(|s| s.trim_start_matches("minecraft:"))) {
            (_, None)
            | (
                _,
                Some(
                    "block" | "item" | "entity_type" | "attribute" | "mob_effect" | "particle_type"
                    | "sound_event" | "enchantment" | "damage_type" | "worldgen/biome" | "potion",
                ),
            ) => map(COMMAND_ARGUMENT_TYPE[v.index()], parser)?,
            (43, _) => 47, // resource_key
            (45, _) => 45, // resource_or_tag_key
            _ => 36,       // resource_location
        };
        var(out, mapped);
        match parser {
            11 | 15 | 24 | 29 | 58 => {
                let bounds = r.count_byte_flags(3)?;
                if parser == 58 {
                    let min = if bounds & 1 != 0 { r.int()? } else { i32::MIN };
                    if bounds & 2 != 0 {
                        r.int()?;
                    }
                    out.extend_from_slice(&min.to_be_bytes());
                } else {
                    let width = if matches!(parser, 11 | 29) { 8 } else { 4 };
                    out.push(bounds);
                    r.copy(out, width * bounds.count_ones() as usize)?;
                }
            }
            12 | 48 => r.copy(out, 1)?,
            60 | 61 => {
                r.flag()?;
            }
            41 => {
                r.text()?;
                if r.flag()? {
                    r.tag()?;
                }
            }
            43 | 45 | 46 => {
                if mapped != 36 {
                    text(out, registry?);
                }
            }
            7 | 8 | 30..=32 | 50 => {
                r.var()?;
            }
            _ => (),
        }
        if mapped == 5 {
            var(
                out,
                match parser {
                    62 => 0,
                    20 => 2,
                    _ => 1,
                },
            );
        }
        if flags & 16 != 0 {
            let name = COMMAND_SUGGESTION_TYPE.get(r.var()? as usize)?;
            if *name == "literal" {
                for _ in 0..r.count(65536)? {
                    r.blob()?;
                }
            }
            let key = match *name {
                "literal" => "ask_server",
                "post_effects" if v.0 < 777 => "ask_server",
                s => s,
            };
            text(out, &format!("minecraft:{key}"));
        }
    }
    var(out, r.count(n.checked_sub(1)?)? as i32);
    Some(())
}

fn team(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    text(out, r.text()?);
    let action = r.byte()?;
    out.push(action);
    if matches!(action, 0 | 2) {
        component::write(r, out, v)?;
        let mut labels = Vec::new();
        component::write(r, &mut labels, v)?;
        component::write(r, &mut labels, v)?;
        if v.0 >= 776 {
            out.extend_from_slice(&labels);
            r.rest(out);
            return Some(());
        }
        let visibility = r.var()?;
        let collision = r.var()?;
        let color = if r.flag()? { r.var()? } else { 15 };
        out.push(r.byte()?);
        for id in [visibility, collision, color] {
            var(out, id);
        }
        out.extend_from_slice(&labels);
    }
    if matches!(action, 0 | 3 | 4) {
        let n = r.count(65536)?;
        var(out, n as i32);
        for _ in 0..n {
            text(out, r.text()?);
        }
    }
    Some(())
}

fn statistics(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let mut stats = Vec::new();
    let mut kept = 0;
    for _ in 0..r.count(65536)? {
        let category = r.var()?;
        let table = match category {
            0 => BLOCK,
            1..=5 => ITEM,
            6 | 7 => ENTITY_TYPE,
            8 => CUSTOM_STAT,
            _ => return None,
        };
        let stat = map(table[v.index()], r.var()?);
        let value = r.var()?;
        if let Some(stat) = stat {
            for field in [category, stat, value] {
                var(&mut stats, field);
            }
            kept += 1;
        }
    }
    var(out, kept);
    out.extend_from_slice(&stats);
    Some(())
}

fn chat(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    r.var()?;
    r.take(16)?;
    r.var()?;
    if r.flag()? {
        r.take(256)?;
    }
    r.blob()?;
    r.take(16)?;
    for _ in 0..r.count(20)? {
        if r.var()? == 0 {
            r.take(256)?;
        }
    }
    out.extend_from_slice(&r.bytes[..r.pos]);
    component::optional(r, out, v)?;
    let filter = r.copy_var(out)?;
    if filter == 2 {
        chunk::mask(r, out, v.0 < 777)?;
    }
    chat_names(r, out, v)
}

fn chat_names(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    r.copy_var(out)?;
    component::write(r, out, v)?;
    component::optional(r, out, v)
}

fn block_change(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    r.copy(out, 8)?;
    let n = r.count(4096)?;
    var(out, n as i32);
    for _ in 0..n {
        let raw = r.long()?;
        let state = map(STATE[v.index()], i32::try_from(raw >> 12).ok()?)?;
        long(out, (i64::from(state) << 12) | (raw & 4095));
    }
    Some(())
}

fn map_data(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    var(out, r.var()?);
    r.copy(out, 2)?;
    let icons = r.flag()?;
    out.push(icons as u8);
    if icons {
        let n = r.count(65536)?;
        var(out, n as i32);
        for _ in 0..n {
            var(
                out,
                map(MAP_DECORATION_TYPE[v.index()], r.var()?).unwrap_or(0),
            );
            r.copy(out, 3)?;
            component::optional(r, out, v)?;
        }
    }
    r.rest(out);
    Some(())
}

pub fn translate(
    v: Version,
    id: i32,
    data: &mut Vec<u8>,
    extras: &mut Vec<RawPacket>,
    tracker: &mut entity::Tracker,
) -> Option<i32> {
    if v.0 >= 778 {
        return Some(id);
    }
    let target = v.client(if id == 2 { 37 } else { id })?;
    rewrite(data, |r, out| {
        match id {
            1..=3 | 36 | 37 | 49 | 55 | 56 | 58 | 79 | 80 | 102 | 119 | 120 | 124 | 135 | 136 => {
                tracker.translate(r, out, v, id, extras)?
            }
            4 => statistics(r, out, v)?,
            7..=9 => {
                let (len, table) = match id {
                    7 => (8, BLOCK_ENTITY_TYPE),
                    8 => (10, BLOCK),
                    _ => (8, STATE),
                };
                r.copy(out, len)?;
                let kind = r.var()?;
                var(out, map(table[v.index()], kind)?);
                if id == 7 {
                    chunk::block_entity(r.tag()?, out, v, kind)?;
                }
            }
            10 => {
                r.copy(out, 16)?;
                if matches!(r.copy_var(out)?, 0 | 3) {
                    component::write(r, out, v)?;
                }
                r.rest(out);
            }
            14 => chunk::biomes(r, out, v)?,
            16 => {
                for _ in 0..3 {
                    r.copy_var(out)?;
                }
                for _ in 0..r.copy_count(out, 65536)? {
                    blob(out, r.blob()?);
                    component::optional(r, out, v)?;
                }
            }
            17 => commands(r, out, v)?,
            19 | 21 | 54 | 65 | 76 | 99 | 105 | 111 | 134 | 137 => items::translate(r, out, v, id)?,
            33 | 90 | 115 | 117 => component::write(r, out, v)?,
            34 => {
                component::write(r, out, v)?;
                chat_names(r, out, v)?;
            }
            47 => chunk::chunk(r, out, v)?,
            48 => {
                let event = r.int()?;
                out.extend_from_slice(&event.to_be_bytes());
                r.copy(out, 8)?;
                let value = r.int()?;
                let value = if event == 2001 {
                    map(STATE[v.index()], value)?
                } else {
                    value
                };
                out.extend_from_slice(&value.to_be_bytes());
                r.copy(out, 1)?;
            }
            50 if v.0 < 777 => {
                var(out, r.var()?);
                var(out, r.var()?);
                chunk::light(r, out, v)?;
            }
            51 | 85 => {
                spawn_info(r, out, v, id == 51)?;
                if id == 51 {
                    tracker.login(Reader::new(out).int()?);
                } else {
                    tracker.respawn();
                }
            }
            53 => map_data(r, out, v)?,
            61 => {
                var(out, r.var()?);
                var(out, map(MENU[v.index()], r.var()?)?);
                component::write(r, out, v)?;
            }
            67 => chat(r, out, v)?,
            70 => {
                r.copy_var(out)?;
                component::write(r, out, v)?;
            }
            87 => block_change(r, out, v)?,
            89 => {
                component::write(r, out, v)?;
                r.rest(out);
            }
            112 => team(r, out, v)?,
            116 if v.0 == 774 => clock(r, out, tracker)?,
            125 => {
                component::write(r, out, v)?;
                r.copy(out, 1)?;
            }
            126 => {
                component::write(r, out, v)?;
                component::write(r, out, v)?;
            }
            133 => transfer(r, out)?,
            138 => registry::tags(r, out, v)?,
            _ => r.rest(out),
        }
        Some(())
    })?;
    Some(target)
}
