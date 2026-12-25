use crate::tables::*;
use crate::wire::{Reader, blob, name, var};
use crate::{Version, map};

fn pack(out: &mut Vec<u8>, values: &[u16], bits: usize) {
    for group in values.chunks(64 / bits) {
        let word = group
            .iter()
            .rev()
            .fold(0u64, |word, &v| (word << bits) | u64::from(v));
        out.extend_from_slice(&word.to_be_bytes());
    }
}

fn blocks(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let bits = r.byte()? as usize;
    let states = STATE[v.index()];
    match bits {
        0 => {
            out.push(0);
            var(out, map(states, r.var()?)?);
        }
        4..=8 => {
            let n = r.count(1 << bits)?;
            if n == 0 {
                return None;
            }
            out.push(bits as u8);
            var(out, n as i32);
            for _ in 0..n {
                var(out, map(states, r.var()?)?);
            }
            r.copy(out, 4096usize.div_ceil(64 / bits) * 8)?;
        }
        16 => {
            let dst = STATE_BITS[v.index()];
            out.push(dst as u8);
            // Pumpkin stores four u16s per word, least significant entry first.
            for word in r.take(8192)?.as_chunks::<8>().0 {
                let mut result = 0u64;
                for &pair in word.as_chunks::<2>().0 {
                    let state = u16::from_be_bytes(pair);
                    result = (result << dst) | map(states, state.into())? as u64;
                }
                out.extend_from_slice(&result.to_be_bytes());
            }
        }
        _ => return None,
    }
    Some(())
}

fn biome(r: &mut Reader, out: &mut Vec<u8>, global_bits: usize) -> Option<()> {
    let bits = r.byte()? as usize;
    if bits == 0 {
        out.push(0);
        var(out, r.count(255)? as i32);
        return Some(());
    }
    if bits > 8 {
        return None;
    }
    let n = r.count(1 << bits)?;
    let mut palette = [0u16; 256];
    for id in &mut palette[..n] {
        *id = r.count(255)? as u16;
    }
    let per_word = 64 / bits;
    let data = r.take(4096usize.div_ceil(per_word) * 8)?;
    let mut cells = [0u16; 64];
    let mut local = Vec::with_capacity(8);
    let mut indices = [0u16; 64];
    for (i, cell) in cells.iter_mut().enumerate() {
        // Sample the centre of every 4x4x4 cell. Both formats store X fastest, then Z and Y.
        let x = 4 * (i % 4) + 2;
        let z = 4 * ((i / 4) % 4) + 2;
        let y = 4 * (i / 16) + 2;
        let index = (y * 16 + z) * 16 + x;
        let offset = (index / per_word) * 8;
        let word = u64::from_be_bytes(data[offset..offset + 8].try_into().ok()?);
        let entry = ((word >> ((index % per_word) * bits)) & ((1 << bits) - 1)) as usize;
        *cell = *palette[..n].get(entry)?;
        if local.len() <= 8 {
            let slot = local.iter().position(|id| id == cell).unwrap_or_else(|| {
                local.push(*cell);
                local.len() - 1
            });
            indices[i] = slot as u16;
        }
    }
    match local.len() {
        1 => {
            out.push(0);
            var(out, local[0] as i32);
        }
        2..=8 => {
            let width = local.len().next_power_of_two().ilog2() as usize;
            out.push(width as u8);
            var(out, local.len() as i32);
            for id in local {
                var(out, id as i32);
            }
            pack(out, &indices, width);
        }
        _ => {
            let width = if cells.iter().any(|&id| id >= 128) {
                8
            } else {
                global_bits
            };
            out.push(width as u8);
            pack(out, &cells, width);
        }
    }
    Some(())
}

pub fn mask(r: &mut Reader, out: &mut Vec<u8>, old: bool) -> Option<usize> {
    let bytes = r.blob()?;
    if old {
        var(out, bytes.len().div_ceil(8) as i32);
        for part in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..part.len()].copy_from_slice(part);
            out.extend_from_slice(&u64::from_le_bytes(word).to_be_bytes());
        }
    } else {
        blob(out, bytes);
    }
    Some(bytes.iter().map(|b| b.count_ones() as usize).sum())
}

pub fn light(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let old = v.0 < 777;
    let sky = mask(r, out, old)?;
    let block = mask(r, out, old)?;
    mask(r, out, old)?;
    mask(r, out, old)?;
    let start = r.pos;
    for size in [sky, block] {
        if r.count(258)? != size {
            return None;
        }
        for _ in 0..size {
            if r.blob()?.len() != 2048 {
                return None;
            }
        }
    }
    out.extend_from_slice(&r.bytes[start..r.pos]);
    Some(())
}

fn sections(r: &mut Reader, out: &mut Vec<u8>, v: Version, biome_only: bool) -> Option<()> {
    let mut src = Reader::new(r.blob()?);
    let mut dst = Vec::with_capacity(src.bytes.len());
    let mut count = 0;
    while !src.done() {
        count += 1;
        if count > 256 {
            return None;
        }
        if !biome_only {
            let header = src.take(4)?;
            if header
                .as_chunks::<2>()
                .0
                .iter()
                .any(|&pair| u16::from_be_bytes(pair) > 4096)
            {
                return None;
            }
            dst.extend_from_slice(if v.0 == 774 { &header[..2] } else { header });
            blocks(&mut src, &mut dst, v)?;
        }
        biome(&mut src, &mut dst, crate::registry::biome_bits())?;
    }
    if count == 0 {
        return None;
    }
    blob(out, &dst);
    Some(())
}

pub fn biomes(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let count = r.count(65536)?;
    var(out, count as i32);
    for _ in 0..count {
        r.copy(out, 8)?;
        sections(r, out, v, true)?;
    }
    Some(())
}

fn pot_sherds(r: &mut Reader, out: &mut Vec<u8>) -> Option<()> {
    // Before 26.3 pot faces were a list of item names in this exact order.
    let faces = ["back", "left", "right", "front"];
    let mut items = ["minecraft:brick"; 4];
    loop {
        let kind = r.byte()?;
        if kind == 0 {
            break;
        }
        let key = r.name()?;
        if let Some(index) = faces.iter().position(|face| face.as_bytes() == key) {
            let id = match kind {
                8 => std::str::from_utf8(r.name()?).ok(),
                10 => r.string_field(b"id", 3),
                _ => None,
            };
            if let Some(id) = id {
                items[index] = id;
            }
            if kind == 8 {
                continue;
            }
        }
        r.skip_tag(kind, 2)?;
    }
    out.push(9);
    name(out, b"sherds")?;
    out.push(8);
    out.extend_from_slice(&4i32.to_be_bytes());
    for item in items {
        name(out, item.as_bytes())?;
    }
    Some(())
}

pub fn block_entity(tag: &[u8], out: &mut Vec<u8>, v: Version, kind: i32) -> Option<()> {
    if v.0 >= 777 || kind != DECORATED_POT || tag.first() != Some(&10) {
        out.extend_from_slice(tag);
        return Some(());
    }
    let mut r = Reader::new(tag);
    r.copy(out, 1)?;
    loop {
        let start = r.pos;
        let child = r.byte()?;
        if child == 0 {
            out.push(0);
            return Some(());
        }
        if r.name()? == b"sherds" && child == 10 {
            pot_sherds(&mut r, out)?;
        } else {
            r.skip_tag(child, 1)?;
            out.extend_from_slice(&tag[start..r.pos]);
        }
    }
}

pub fn chunk(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    r.take(8)?;
    for _ in 0..r.count(32)? {
        r.var()?;
        let len = r.count(256)?;
        r.take(len * 8)?;
    }
    out.extend_from_slice(&r.bytes[..r.pos]);
    sections(r, out, v, false)?;
    let mut entities = Vec::new();
    let mut count = 0;
    for _ in 0..r.count(65536)? {
        let pos = r.take(3)?;
        let kind = r.var()?;
        let tag = r.tag()?;
        if !matches!(tag.first(), Some(0 | 10)) {
            return None;
        }
        if let Some(id) = map(BLOCK_ENTITY_TYPE[v.index()], kind) {
            entities.extend_from_slice(pos);
            var(&mut entities, id);
            block_entity(tag, &mut entities, v, kind)?;
            count += 1;
        }
    }
    var(out, count);
    out.extend_from_slice(&entities);
    light(r, out, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_biomes(bits: usize, count: usize) -> Vec<u8> {
        let mut src = vec![bits as u8];
        var(&mut src, count as i32);
        for i in 0..count {
            var(&mut src, i as i32);
        }
        let mut samples = [0u16; 4096];
        for y in 0..4 {
            for z in 0..4 {
                for x in 0..4 {
                    samples[(4 * y + 2) * 256 + (4 * z + 2) * 16 + 4 * x + 2] =
                        ((16 * y + 4 * z + x) % count) as u16;
                }
            }
        }
        pack(&mut src, &samples, bits);
        src
    }

    #[test]
    fn single_biome_sections_and_single_sampled_values_collapse_to_one_id() {
        let mut data = Vec::new();
        let mut r = Reader::new(&[0, 130, 1, 0, 7]);
        biome(&mut r, &mut data, 8).unwrap();
        biome(&mut r, &mut data, 8).unwrap();
        assert_eq!(data, [0, 130, 1, 0, 7]);
        assert!(r.done());
        let mut src = vec![1, 2, 38, 13];
        src.extend([255; 512]);
        data.clear();
        biome(&mut Reader::new(&src), &mut data, 7).unwrap();
        assert_eq!(data, [0, 13]);
    }

    #[test]
    fn downsamples_every_pumpkin_palette_width() {
        for bits in 1..=8 {
            let n = 1 << bits;
            let src = source_biomes(bits, n);
            let mut r = Reader::new(&src);
            let mut data = Vec::new();
            biome(&mut r, &mut data, 7).unwrap();
            assert!(r.done());
            let mut dst = Reader::new(&data);
            let width = if bits > 3 { 7 } else { bits };
            assert_eq!(dst.byte(), Some(width as u8));
            if n <= 8 {
                assert_eq!(dst.var(), Some(n as i32));
                for i in 0..n {
                    assert_eq!(dst.var(), Some(i as i32));
                }
            }
            let mut word = 0;
            for i in 0..64 {
                if i % (64 / width) == 0 {
                    word = u64::from_be_bytes(dst.take(8).unwrap().try_into().unwrap());
                }
                assert_eq!(word & ((1 << width) - 1), (i % n) as u64);
                word >>= width;
            }
            assert!(dst.done());
        }
    }

    #[test]
    fn complete_overworld_chunk_with_mixed_biomes_and_light() {
        let mut src = vec![0; 8];
        src.push(3);
        for id in [1, 4, 5] {
            src.extend([id, 37]);
            src.extend([0; 296]);
        }
        let mut sections = Vec::new();
        for _ in 0..24 {
            sections.extend([16, 0, 0, 1, 4, 2, 0, 1]);
            sections.extend([17; 2048]);
            sections.extend(source_biomes(1, 2));
        }
        blob(&mut src, &sections);
        src.extend([1, 0, 0, 45, 1, 10, 0, 1, 2, 0, 1, 1, 0, 1]);
        blob(&mut src, &[255; 2048]);
        src.push(0);
        for protocol in 774..778 {
            let mut dst = Vec::new();
            let mut reader = Reader::new(&src);
            chunk(&mut reader, &mut dst, Version(protocol)).unwrap();
            assert!(reader.done());
            let mut result = Reader::new(&dst[903..]);
            let section_bytes = result.blob().unwrap();
            let length = if protocol == 774 { 2066 } else { 2068 };
            assert_eq!(section_bytes.len(), length * 24);
            assert_eq!(result.take(7), Some(&[1, 0, 0, 45, 1, 10, 0][..]));
            if protocol < 777 {
                assert_eq!(result.take(9), Some(&[1, 0, 0, 0, 0, 0, 0, 0, 2][..]));
                result.take(11).unwrap();
            } else {
                result.take(6).unwrap();
            }
            assert_eq!(result.var(), Some(1));
            assert_eq!(result.blob(), Some(&[255; 2048][..]));
            assert_eq!(result.var(), Some(0));
            assert!(result.done());
        }
        for end in [0, 9, 902, 906, 3000, src.len() - 1] {
            assert!(chunk(&mut Reader::new(&src[..end]), &mut Vec::new(), Version(774)).is_none());
        }
    }

    #[test]
    fn direct_blocks_change_width_without_swapping_entries() {
        let mut src = vec![16];
        for _ in 0..1024 {
            src.extend([0, 1, 0, 0, 0, 1, 0, 0]);
        }
        for p in 774..778 {
            let mut dst = Vec::new();
            blocks(&mut Reader::new(&src), &mut dst, Version(p)).unwrap();
            let bits = if p < 777 { 15 } else { 16 };
            assert_eq!(dst[0], bits);
            assert_eq!(dst.len(), 8193);
            assert_eq!(
                &dst[1..9],
                &((1u64 << bits) | (1u64 << (3 * bits))).to_be_bytes()
            );
        }
    }
}
