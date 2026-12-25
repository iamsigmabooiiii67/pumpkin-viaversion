use crate::{Version, items, map, packet_id, rewrite, tables::*, wire::*};

fn vector(out: &mut Vec<u8>, xyz: [f32; 3]) -> Option<()> {
    if xyz.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let max = xyz.iter().map(|x| x.abs() as f64).fold(0., f64::max);
    if max < 1.0 / 32766.0 {
        out.push(0);
        return Some(());
    }
    if max > 17179869183.0 {
        return None;
    }
    let scale = max.ceil() as u64;
    let mut word = (scale & 3) | if scale > 3 { 4 } else { 0 };
    for (i, value) in xyz.into_iter().enumerate() {
        let q = ((1.0 + f64::from(value) / scale as f64) * 16383.0).round() as u64;
        word |= q << (3 + 15 * i);
    }
    out.extend_from_slice(&(word as u16).to_le_bytes());
    out.extend_from_slice(&((word >> 16) as u32).to_be_bytes());
    if scale > 3 {
        var(out, (scale >> 2) as i32);
    }
    Some(())
}

fn interact(r: &mut Reader, out: &mut Vec<u8>, id: &mut i32, spectator: bool) -> Option<()> {
    let entity = r.var()?;
    match r.var()? {
        // Vanilla sends interact_at first, followed by a second generic click.
        0 => None,
        1 => {
            r.flag()?;
            *id = if spectator { 63 } else { 1 };
            var(out, entity.checked_add(i32::from(spectator))?);
            Some(())
        }
        2 => {
            let pos = [r.float()?, r.float()?, r.float()?];
            var(out, entity);
            var(out, r.count(1)? as i32);
            vector(out, pos)?;
            out.push(r.flag()? as u8);
            Some(())
        }
        _ => None,
    }
}

fn item_hash(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let present = r.flag()?;
    out.push(present as u8);
    if !present {
        return Some(());
    }
    var(out, map(TO_SERVER_ITEM[v.index()], r.var()?)?);
    var(out, r.var()?);
    for size in [4, 0] {
        let count = r.count(256)?;
        var(out, count as i32);
        for _ in 0..count {
            var(
                out,
                map(TO_SERVER_DATA_COMPONENT_TYPE[v.index()], r.var()?)?,
            );
            r.copy(out, size)?;
        }
    }
    Some(())
}

fn click(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    var(out, r.var()?);
    var(out, r.var()?);
    r.copy(out, 3)?;
    var(out, r.var()?);
    let n = r.count(256)?;
    var(out, n as i32);
    for _ in 0..n {
        r.copy(out, 2)?;
        item_hash(r, out, v)?;
    }
    item_hash(r, out, v)
}

fn rules(r: &mut Reader, out: &mut Vec<u8>) -> Option<()> {
    let n = r.count(256)?;
    var(out, n as i32);
    for _ in 0..n {
        let key = r.text()?.trim_start_matches("minecraft:");
        let id = GAME_RULE.iter().position(|&name| name == key)?;
        let value = r.text()?;
        if value.len() > 64 {
            return None;
        }
        var(out, id as i32);
        text(out, value);
    }
    Some(())
}

pub fn translate(v: Version, src: i32, data: &mut Vec<u8>, spectator: bool) -> Option<i32> {
    let mut id = packet_id(SERVER[v.index()], src)?;
    match id {
        0 if v.0 < 777 => {
            let mut r = Reader::new(data);
            r.var()?;
            if !r.done() {
                return None;
            }
        }
        18 if v.0 < 778 => rewrite(data, |r, out| click(r, out, v))?,
        26 if v.0 == 774 => rewrite(data, |r, out| interact(r, out, &mut id, spectator))?,
        41 if v.0 < 778 => rewrite(data, |r, out| {
            let mut action = r.count(if v.0 < 777 { 7 } else { 8 })?;
            if v.0 < 777 && action >= 1 {
                action += 1;
            }
            if action >= 7 {
                action += 1;
            }
            var(out, action as i32);
            r.copy(out, 9)?;
            var(out, r.var()?);
            Some(())
        })?,
        46 if v.0 < 777 => {
            if data.as_slice() != [0] {
                return None;
            }
            data.clear();
        }
        57 if v.0 < 778 => rewrite(data, |r, out| items::creative(r, out, v))?,
        58 => rewrite(data, rules)?,
        62 if v.0 < 777 => rewrite(data, |r, out| {
            r.copy(out, 8)?;
            let front = r.flag()?;
            for _ in 0..4 {
                text(out, r.text()?);
            }
            var(out, front as i32);
            Some(())
        })?,
        63 if v.0 == 775 => rewrite(data, |r, out| {
            var(out, r.var()?.checked_add(1)?);
            Some(())
        })?,
        _ => (),
    }
    Some(id)
}
