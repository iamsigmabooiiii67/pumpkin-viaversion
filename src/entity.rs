use crate::{Map, RawPacket, Version, items, map, tables::*, wire::*};
use std::{cell::RefCell, collections::HashMap};

type PlayerId = (u64, u64);

#[derive(Default)]
pub struct Tracker {
    player: Option<i32>,
    kinds: HashMap<i32, i32>,
    pub clock: Option<(i64, i64, f32)>,
}

thread_local! {
    static PLAYERS: RefCell<HashMap<PlayerId,Tracker>> = RefCell::default();
}

pub fn with_player<T>(id: PlayerId, f: impl FnOnce(&mut Tracker) -> T) -> T {
    PLAYERS.with_borrow_mut(|players| f(players.entry(id).or_default()))
}

pub fn forget(id: PlayerId) {
    PLAYERS.with_borrow_mut(|players| players.remove(&id));
}

impl Tracker {
    pub fn login(&mut self, id: i32) {
        self.player = Some(id);
        self.respawn();
    }

    pub fn respawn(&mut self) {
        self.kinds.clear();
        self.clock = None;
        if let Some(id) = self.player {
            self.kinds.insert(id, 161);
        }
    }

    pub fn translate(
        &mut self,
        r: &mut Reader,
        out: &mut Vec<u8>,
        v: Version,
        id: i32,
        extras: &mut Vec<RawPacket>,
    ) -> Option<()> {
        match id {
            1 => {
                let entity = r.copy_var(out)?;
                r.copy(out, 16)?;
                let kind = r.var()?;
                var(out, map(ENTITY_TYPE[v.index()], kind)?);
                r.copy(out, 24)?;
                out.extend_from_slice(r.lp_vector()?);
                r.copy(out, 3)?;
                let data = r.var()?;
                var(
                    out,
                    match kind {
                        52 => map(STATE[v.index()], data)?,
                        33 if v.0 < 777 => 1,
                        _ => data,
                    },
                );
                self.kinds.insert(entity, kind);
                if let Some(entry) = ENTITY_TYPE_NAMES.get(v, kind) {
                    let mut payload = Vec::with_capacity(entry.display.len() + 12);
                    var(&mut payload, entity);
                    payload.extend([2, 6, 1, 8]);
                    name(&mut payload, entry.display.as_bytes())?;
                    payload.push(255);
                    extras.push(RawPacket {
                        packet_id: v.client(102)?,
                        payload,
                    });
                }
            }
            2 => {
                if Some(r.var()?) != self.player {
                    return None;
                }
                knockback(r, out, v)?;
            }
            3 if v.0 < 777 => {
                r.copy_var(out)?;
                out.push(*[2, 4, 5].get(r.byte()? as usize)?);
            }
            36 => sync(r, out, v, extras)?,
            37 => explosion(r, out, v)?,
            49 => particles(r, out, v)?,
            55 | 56 | 58 => movement(r, out, v, id)?,
            79 => {
                for _ in 0..r.copy_count(out, 65536)? {
                    self.kinds.remove(&r.copy_var(out)?);
                }
            }
            80 | 136 => {
                r.copy_var(out)?;
                var(out, map(MOB_EFFECT[v.index()], r.var()?)?);
                r.rest(out);
            }
            102 => {
                let entity = r.copy_var(out)?;
                let kind = self.kinds.get(&entity).copied().unwrap_or(-1);
                metadata(r, out, v, kind)?;
            }
            119 | 120 => {
                sound(r, out, v)?;
                r.rest(out);
            }
            124 if v.0 < 777 => {
                r.copy_var(out)?;
                let hand = r.count(1)?;
                r.var()?;
                r.var()?;
                out.push(if hand == 0 { 0 } else { 3 });
            }
            135 => attributes(r, out, v)?,
            _ => r.rest(out),
        }
        Some(())
    }
}

fn movement(r: &mut Reader, out: &mut Vec<u8>, v: Version, id: i32) -> Option<()> {
    r.copy_var(out)?;
    let flags = r.count(8193)?;
    let steps = flags >> 1;
    if v.0 == 777 {
        var(out, flags as i32);
    }
    if id != 58 {
        if steps == 0 {
            r.copy(out, 6)?;
        } else {
            r.flag()?;
            let start = r.pos;
            let mut delta = [0i16; 3];
            for _ in 0..steps {
                r.var()?;
                for value in &mut delta {
                    *value = value.wrapping_add(i16::from_be_bytes(r.take(2)?.try_into().ok()?));
                }
            }
            if v.0 == 777 {
                out.extend_from_slice(&r.bytes[start..r.pos]);
            } else {
                for value in delta {
                    out.extend_from_slice(&value.to_be_bytes());
                }
            }
        }
    }
    if id != 55 {
        r.copy(out, 2)?;
    }
    if v.0 < 777 {
        out.push((flags & 1) as u8);
    }
    Some(())
}

fn sync(r: &mut Reader, out: &mut Vec<u8>, v: Version, extras: &mut Vec<RawPacket>) -> Option<()> {
    let id = r.copy_var(out)?;
    let start = r.pos;
    let stepped = r.flag()?;
    let steps = if stepped { r.count(4096)? } else { 1 };
    if steps == 0 {
        return None;
    }
    let mut xyz = [0.; 3];
    let mut previous = xyz;
    let mut ticks = 0;
    for _ in 0..steps {
        previous = xyz;
        xyz = [r.double()?, r.double()?, r.double()?];
        if stepped {
            ticks = r.var()?;
        }
    }
    if v.0 == 777 {
        out.extend_from_slice(&r.bytes[start..r.pos]);
    } else {
        for coord in xyz {
            out.extend_from_slice(&coord.to_be_bytes());
        }
        for i in 0..3 {
            let velocity = if steps > 1 && ticks > 0 {
                (xyz[i] - previous[i]) / f64::from(ticks)
            } else {
                0.
            };
            out.extend_from_slice(&velocity.to_be_bytes());
        }
    }
    if stepped {
        r.flag()?;
    }
    r.copy(out, 8)?;
    let head = r.float()?;
    r.copy(out, 1)?;
    let mut payload = Vec::new();
    var(&mut payload, id);
    payload.push((head.rem_euclid(360.) * 256. / 360.).floor() as u8);
    extras.push(RawPacket {
        packet_id: v.client(86)?,
        payload,
    });
    Some(())
}

pub fn silent(out: &mut Vec<u8>) {
    out.push(0);
    text(out, "minecraft:intentionally_empty");
    out.push(0);
}

fn sound(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    sound_holder(r, out, SOUND_EVENT[v.index()])
}

pub fn sound_holder(r: &mut Reader, out: &mut Vec<u8>, table: Map) -> Option<()> {
    let holder = r.var()?;
    if holder == 0 {
        out.push(0);
        text(out, r.text()?);
        let range = r.flag()?;
        out.push(range as u8);
        if range {
            r.copy(out, 4)?;
        }
    } else if let Some(id) = map(table, holder.checked_sub(1)?) {
        var(out, id + 1);
    } else {
        silent(out);
    }
    Some(())
}

fn knockback(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let packed = r.lp_vector()?;
    if packed.len() < 6 {
        return None;
    }
    let low = u16::from_le_bytes(packed[..2].try_into().ok()?);
    let high = u32::from_be_bytes(packed[2..6].try_into().ok()?);
    let word = u64::from(low) | (u64::from(high) << 16);
    let mut scale = word & 3;
    if word & 4 != 0 {
        scale |= u64::from(Reader::new(&packed[6..]).var()? as u32) << 2;
    }
    // Older clients only support additive velocity in an explosion packet.
    out.extend([0; 8]);
    out.extend_from_slice(&20000f64.to_be_bytes());
    out.extend([0; 16]);
    out.push(1);
    for shift in [3, 18, 33] {
        let q = ((word >> shift) & 32767u64).min(32766);
        let value = (q as f64 / 16383. - 1.) * scale as f64;
        out.extend_from_slice(&value.to_be_bytes());
    }
    out.extend([1, 0]);
    silent(out);
    out.push(0);
    if v.0 == 777 {
        out.push(0);
    }
    Some(())
}

fn explosion(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    r.copy(out, 32)?;
    out.push(0);
    if r.flag()? {
        particle(r, out, v)?;
    } else {
        out.extend([1, 0]);
    }
    let has_sound = r.flag()?;
    if has_sound {
        sound(r, out, v)?;
    } else {
        silent(out);
    }
    for _ in 0..r.copy_count(out, 65536)? {
        particle(r, out, v)?;
        r.copy(out, 8)?;
        r.copy_var(out)?;
    }
    if v.0 == 777 {
        out.push(has_sound as u8);
    }
    Some(())
}

fn particles(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let mut options = Vec::new();
    particle(r, &mut options, v)?;
    if v.0 == 777 {
        out.extend_from_slice(&options);
        r.rest(out);
        return Some(());
    }
    let flags = r.take(2)?;
    out.extend([flags[1], flags[0]]);
    r.copy(out, 24)?;
    let offset = r.take(12)?;
    let speed = [r.float()?, r.float()?, r.float()?];
    let count = r.var()?;
    r.var()?;
    if count == 0 {
        for value in speed {
            out.extend_from_slice(&value.to_be_bytes());
        }
        out.extend_from_slice(&1f32.to_be_bytes());
    } else {
        out.extend_from_slice(offset);
        out.extend_from_slice(&speed[0].to_be_bytes());
    }
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&options);
    Some(())
}

fn particle(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let id = r.count(127)?;
    let start = out.len();
    let mapped = map(PARTICLE_TYPE[v.index()], id as i32);
    var(out, mapped.unwrap_or(0));
    match id {
        1 | 2 | 37 | 121 | 125 => var(out, map(STATE[v.index()], r.var()?)?),
        7 | 10 | 15 | 28 | 47 | 49 | 53 => r.copy(out, 4)?,
        8 | 9 | 21 | 23 | 57 => r.copy(out, 8)?,
        22 => r.copy(out, 12)?,
        58 => items::template(r, out, v)?,
        59 => {
            match r.copy_var(out)? {
                0 => r.copy(out, 8)?,
                1 => {
                    r.copy_var(out)?;
                    r.copy(out, 4)?;
                }
                _ => return None,
            }
            r.copy_var(out)?;
        }
        60 => {
            r.copy(out, 28)?;
            r.copy_var(out)?;
        }
        83 | 84 => {
            r.take(4)?;
        }
        115 => {
            r.copy_var(out)?;
        }
        _ => (),
    }
    if mapped.is_none() {
        out.truncate(start);
        var(out, map(PARTICLE_TYPE[v.index()], 11)?);
    }
    Some(())
}

fn attributes(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    r.copy_var(out)?;
    let mut rows = Vec::new();
    let mut kept = 0;
    for _ in 0..r.count(1024)? {
        let id = map(ATTRIBUTE[v.index()], r.var()?);
        let start = r.pos;
        r.take(8)?;
        for _ in 0..r.count(65536)? {
            r.blob()?;
            r.take(9)?;
        }
        if let Some(id) = id {
            kept += 1;
            var(&mut rows, id);
            rows.extend_from_slice(&r.bytes[start..r.pos]);
        }
    }
    var(out, kept);
    out.extend_from_slice(&rows);
    Some(())
}

fn field(v: Version, kind: i32, mut slot: u8, mut ty: i32) -> Option<(u8, i32)> {
    // Pumpkin may queue tracked values before the entity's spawn is observed.
    // The variant serializers identify their mob even in an isolated update.
    let kind = match ty {
        21 | 22 => 21,
        23 | 24 => 30,
        25 | 26 => 154,
        27 => 56,
        28 | 29 => 103,
        30 | 31 => 26,
        32 => 158,
        _ => kind,
    };
    if kind < 0 && slot >= 16 && v.0 < 777 {
        return None;
    }
    if matches!(kind, 39 | 57 | 69 | 156 | 159 | 160) {
        if slot == 19 {
            return None;
        }
        if slot > 19 {
            slot -= 1;
        }
    }
    if v.0 < 777 && (ty == 43 || kind == 33 && slot > 7) {
        return None;
    }
    if v.0 < 776 && matches!(kind, 83 | 122 | 135) {
        if matches!(slot, 16 | 17) || kind == 135 && slot >= 19 {
            return None;
        }
        if slot > 17 {
            slot -= 2;
        }
    }
    if v.0 == 774 {
        for removed in [31, 29, 24, 22] {
            if ty == removed {
                return None;
            }
            if ty > removed {
                ty -= 1;
            }
        }
        if matches!(
            (kind, slot),
            (21, 24) | (26 | 30, 19) | (103 | 145, 20) | (159, 21)
        ) {
            return None;
        }
        let ageable = matches!(kind, 4 | 7 | 11 | 19..=21 | 26 | 30 | 36 | 37 | 55 | 56 | 60 | 63 | 64 | 66 | 68 | 81 | 89..=91 | 94 | 99 | 101 | 103 | 107 | 113 | 116 | 121 | 124 | 132 | 134 | 136 | 140 | 143 | 145 | 147 | 154 | 157 | 158);
        if ageable && slot == 17 {
            return None;
        }
        if ageable && slot > 17 {
            slot -= 1;
        }
    }
    Some((slot, ty))
}

fn metadata(r: &mut Reader, out: &mut Vec<u8>, v: Version, kind: i32) -> Option<()> {
    loop {
        let slot = r.byte()?;
        if slot == 255 {
            out.push(255);
            return Some(());
        }
        let ty = r.var()?;
        let start = out.len();
        let mapped = field(v, kind, slot, ty);
        if let Some((index, target)) = mapped {
            out.push(index);
            var(out, target);
        }
        match ty {
            0 | 8 => r.copy(out, 1)?,
            1 | 12 | 19..=32 | 35..=38 | 42 | 43 => {
                r.copy_var(out)?;
            }
            2 => long(out, r.long()?),
            3 => r.copy(out, 4)?,
            4 => blob(out, r.blob()?),
            5 => crate::component::write(r, out, v)?,
            6 | 11 | 13 | 33 => {
                let present = r.flag()?;
                if !present
                    && slot == 2
                    && ty == 6
                    && let Some(entry) = ENTITY_TYPE_NAMES.get(v, kind)
                {
                    out.extend([1, 8]);
                    name(out, entry.display.as_bytes())?;
                } else if present {
                    out.push(1);
                    match ty {
                        6 => crate::component::write(r, out, v)?,
                        11 => r.copy(out, 8)?,
                        13 => r.copy(out, 16)?,
                        _ => {
                            blob(out, r.blob()?);
                            r.copy(out, 8)?;
                        }
                    }
                } else {
                    out.push(0);
                }
            }
            7 => items::stack(r, out, v)?,
            9 | 39 => r.copy(out, 12)?,
            10 => r.copy(out, 8)?,
            14 | 15 => var(out, map(STATE[v.index()], r.var()?)?),
            16 => particle(r, out, v)?,
            17 => {
                for _ in 0..r.copy_count(out, 1024)? {
                    particle(r, out, v)?;
                }
            }
            18 => {
                r.copy_var(out)?;
                var(out, map(VILLAGER_PROFESSION[v.index()], r.var()?)?);
                r.copy_var(out)?;
            }
            34 => {
                if r.copy_var(out)? <= 0 {
                    return None;
                }
            }
            40 => r.copy(out, 16)?,
            41 => items::profile(r, out)?,
            _ => return None,
        }
        if mapped.is_none() {
            out.truncate(start);
        }
    }
}
