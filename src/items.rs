use crate::{
    Map, Version,
    entity::{silent, sound_holder},
    map,
    tables::*,
    wire::*,
};

#[derive(Clone, Copy)]
struct Codec {
    version: Version,
    to_server: bool,
}

impl Codec {
    fn client(version: Version) -> Self {
        Self {
            version,
            to_server: false,
        }
    }

    fn table(self, to_client: &[Map; 5], to_server: &[Map; 5]) -> Map {
        let tables = if self.to_server { to_server } else { to_client };
        tables[self.version.index()]
    }

    fn item(self, id: i32) -> Option<i32> {
        map(self.table(&ITEM, &TO_SERVER_ITEM), id)
    }

    fn component(self, id: i32) -> Option<i32> {
        map(
            self.table(&DATA_COMPONENT_TYPE, &TO_SERVER_DATA_COMPONENT_TYPE),
            id,
        )
    }

    fn sound(self, r: &mut Reader, out: &mut Vec<u8>) -> Option<()> {
        sound_holder(r, out, self.table(&SOUND_EVENT, &TO_SERVER_SOUND_EVENT))
    }

    fn text(self, r: &mut Reader, out: &mut Vec<u8>) -> Option<()> {
        if self.to_server {
            out.extend_from_slice(r.tag()?);
            return Some(());
        }
        crate::component::write(r, out, self.version)
    }

    fn equip_or_consume_sound(self, r: &mut Reader, out: &mut Vec<u8>) -> Option<()> {
        if self.to_server {
            out.push(1);
        } else if !r.flag()? {
            silent(out);
            return Some(());
        }
        self.sound(r, out)
    }
}

fn optional(r: &mut Reader, out: &mut Vec<u8>) -> Option<bool> {
    let value = r.flag()?;
    out.push(value as u8);
    Some(value)
}

fn id_set(r: &mut Reader, out: &mut Vec<u8>, table: Map) -> Option<()> {
    let size = r.copy_count(out, 65536)?;
    if size == 0 {
        blob(out, r.blob()?);
    }
    for _ in 1..size {
        var(out, map(table, r.var()?)?);
    }
    Some(())
}

pub fn stack(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    if r.copy_count(out, 255)? == 0 {
        return Some(());
    }
    let id = r.var()?;
    patch(r, out, Codec::client(v), 0, id, Layout::Stack)
}

pub fn creative(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    r.copy(out, 2)?;
    if r.copy_count(out, 127)? == 0 {
        return Some(());
    }
    let codec = Codec {
        version: v,
        to_server: true,
    };
    let id = r.var()?;
    patch(r, out, codec, 0, id, Layout::Stack)
}

pub fn template(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    nested(r, out, Codec::client(v), 0)
}

fn nested(r: &mut Reader, out: &mut Vec<u8>, codec: Codec, depth: usize) -> Option<()> {
    let (item, count) = if codec.to_server && codec.version.0 == 774 {
        let count = r.count(127)? as i32;
        (r.var()?, count)
    } else {
        (r.var()?, r.var()?)
    };
    if count <= 0 {
        return None;
    }
    patch(r, out, codec, depth, item, Layout::Template(count))
}

#[derive(Clone, Copy)]
enum Layout {
    Stack,
    Template(i32),
    Cost(i32),
}

impl Layout {
    fn header(self, out: &mut Vec<u8>, codec: Codec, id: i32) {
        match self {
            Self::Stack => var(out, id),
            Self::Template(n) if !codec.to_server && codec.version.0 == 774 => {
                var(out, n.min(127));
                var(out, id);
            }
            Self::Template(n) | Self::Cost(n) => {
                var(out, id);
                var(out, n);
            }
        }
    }
}

const MAX_STACK_SIZE: i32 = 1;
const ITEM_NAME: i32 = 9;

fn patch_header(
    out: &mut Vec<u8>,
    added: i32,
    removed: Option<i32>,
    label: Option<&crate::component::Name>,
    limit: Option<u8>,
) -> Option<()> {
    var(
        out,
        added + i32::from(label.is_some()) + i32::from(limit.is_some()),
    );
    if let Some(removed) = removed {
        var(out, removed);
    }
    if let Some(entry) = label {
        var(out, ITEM_NAME);
        crate::component::write_label(out, entry)?;
    }
    if let Some(size) = limit {
        out.extend([MAX_STACK_SIZE as u8, size]);
    }
    Some(())
}

fn patch(
    r: &mut Reader,
    out: &mut Vec<u8>,
    codec: Codec,
    depth: usize,
    source: i32,
    layout: Layout,
) -> Option<()> {
    if depth > 16 {
        return None;
    }
    let cost = matches!(layout, Layout::Cost(_));
    let mut item = codec.item(source)?;
    let mut label = if codec.to_server {
        None
    } else {
        ITEM_NAMES.get(codec.version, source)
    };
    let mut limit = label.and_then(|entry| entry.stack_size);
    let add = r.count(256)?;
    let remove = if cost { 0 } else { r.count(256 - add)? };
    if add + remove == 0 {
        layout.header(out, codec, item);
        return patch_header(out, 0, (!cost).then_some(0), label, limit);
    }
    // The creative packet frames each top-level component. Templates inside it
    // still use the ordinary unframed patch encoding.
    let framed = codec.to_server && depth == 0;
    let mut buf = Vec::new();
    let mut added = 0;
    let mut removed = 0;
    let mut value = Vec::new();
    let mut returned_limit = None;
    for i in 0..add + remove {
        let id = r.var()?;
        let mapped = codec.component(id);
        let native = if codec.to_server { mapped } else { Some(id) };
        // Explicit item_name changes and removals take precedence. A custom_name
        // still overrides the display name on the client, as it does in vanilla.
        if native == Some(ITEM_NAME) {
            label = None;
        } else if native == Some(MAX_STACK_SIZE) {
            limit = None;
        }
        value.clear();
        if i < add {
            if framed {
                let mut field = Reader::new(r.blob()?);
                let Some(native) = native else { continue };
                if !component(&mut field, &mut value, codec, native, depth)? {
                    continue;
                }
                if !field.done() {
                    return None;
                }
            } else if !component(r, &mut value, codec, native?, depth)? {
                continue;
            }
            if codec.to_server
                && native == Some(ITEM_NAME)
                && let Some(original) =
                    crate::component::original_item(&value, source, codec.version)
            {
                item = original;
                continue;
            }
        }
        let Some(mapped) = mapped else { continue };
        let start = buf.len();
        let split = codec.to_server && codec.version.0 < 777 && mapped == 40;
        for key in mapped..=mapped + i32::from(split) {
            var(&mut buf, key);
            if i >= add {
                removed += 1;
            } else {
                added += 1;
                if framed {
                    blob(&mut buf, &value);
                } else {
                    buf.extend_from_slice(&value);
                }
            }
        }
        if codec.to_server
            && mapped == MAX_STACK_SIZE
            && let [size] = value.as_slice()
        {
            returned_limit = Some((start..buf.len(), *size));
        }
    }
    // Creative may return the size before the label that identifies the real item.
    if let Some((range, size)) = returned_limit
        && let Some(entry) = ITEM_NAMES.get(codec.version, item)
        && entry.stack_size == Some(size)
    {
        buf.drain(range);
        added -= 1;
    }
    layout.header(out, codec, item);
    patch_header(out, added, (!cost).then_some(removed), label, limit)?;
    out.extend_from_slice(&buf);
    Some(())
}

fn firework(r: &mut Reader, out: &mut Vec<u8>) -> Option<()> {
    r.copy_var(out)?;
    for _ in 0..2 {
        let n = r.copy_count(out, 65536)?;
        r.copy(out, n * 4)?;
    }
    r.copy(out, 2)
}

fn effects(r: &mut Reader, out: &mut Vec<u8>, codec: Codec) -> Option<()> {
    for _ in 0..r.copy_count(out, 1024)? {
        var(
            out,
            map(codec.table(&MOB_EFFECT, &TO_SERVER_MOB_EFFECT), r.var()?)?,
        );
        loop {
            r.copy_var(out)?;
            r.copy_var(out)?;
            r.copy(out, 3)?;
            if !optional(r, out)? {
                break;
            }
        }
    }
    Some(())
}

pub fn profile(r: &mut Reader, out: &mut Vec<u8>) -> Option<()> {
    let start = r.pos;
    if r.flag()? {
        r.take(16)?;
        r.blob()?;
    } else {
        if r.flag()? {
            r.blob()?;
        }
        if r.flag()? {
            r.take(16)?;
        }
    }
    for _ in 0..r.count(1024)? {
        r.blob()?;
        r.blob()?;
        if r.flag()? {
            r.blob()?;
        }
    }
    for _ in 0..3 {
        if r.flag()? {
            r.blob()?;
        }
    }
    if r.flag()? {
        r.flag()?;
    }
    out.extend_from_slice(&r.bytes[start..r.pos]);
    Some(())
}

fn predicates(r: &mut Reader, out: &mut Vec<u8>, codec: Codec) -> Option<()> {
    for _ in 0..r.copy_count(out, 1024)? {
        if optional(r, out)? {
            id_set(r, out, codec.table(&BLOCK, &TO_SERVER_BLOCK))?;
        }
        if optional(r, out)? {
            for _ in 0..r.copy_count(out, 1024)? {
                blob(out, r.blob()?);
                if optional(r, out)? {
                    blob(out, r.blob()?);
                } else {
                    for _ in 0..2 {
                        if optional(r, out)? {
                            blob(out, r.blob()?);
                        }
                    }
                }
            }
        }
        if optional(r, out)? {
            out.extend_from_slice(r.tag()?);
        }
        // Pumpkin emits empty exact and partial component matcher lists.
        r.copy_count(out, 0)?;
        r.copy_count(out, 0)?;
    }
    Some(())
}

fn damage_set(r: &mut Reader, out: &mut Vec<u8>, codec: Codec) -> Option<bool> {
    if codec.version.0 == 774 && codec.to_server {
        out.push(0);
        blob(out, r.blob()?);
        return Some(true);
    }
    let n = r.count(65536)?;
    if codec.version.0 != 774 {
        var(out, n as i32);
    }
    if n == 0 {
        blob(out, r.blob()?);
    }
    for _ in 1..n {
        r.copy_var(out)?;
    }
    Some(codec.version.0 != 774 || n == 0)
}

fn weapon(r: &mut Reader, out: &mut Vec<u8>, codec: Codec, id: i32) -> Option<()> {
    match id {
        37 => {
            r.copy(out, 8)?;
            for _ in 0..r.copy_count(out, 256)? {
                r.copy(out, 4)?;
                if optional(r, out)? {
                    let n = r.copy_count(out, 65536)?;
                    if n == 0 {
                        blob(out, r.blob()?);
                    }
                    for _ in 1..n {
                        r.copy_var(out)?;
                    }
                }
                r.copy(out, 8)?;
            }
            r.copy(out, 12)?;
            let start = out.len();
            if optional(r, out)? && !damage_set(r, out, codec)? {
                out.truncate(start);
                out.push(0);
            }
        }
        38 => r.copy(out, 2)?,
        _ => {
            r.copy_var(out)?;
            r.copy_var(out)?;
            for _ in 0..3 {
                if optional(r, out)? {
                    r.copy_var(out)?;
                    r.copy(out, 8)?;
                }
            }
            r.copy(out, 8)?;
        }
    }
    for _ in 0..2 {
        if optional(r, out)? {
            codec.sound(r, out)?;
        }
    }
    Some(())
}

fn pot(r: &mut Reader, out: &mut Vec<u8>, codec: Codec, depth: usize) -> Option<()> {
    if codec.version.0 >= 777 {
        for _ in 0..4 {
            if optional(r, out)? {
                nested(r, out, codec, depth + 1)?;
            }
        }
    } else if codec.to_server {
        let n = r.count(4)?;
        for i in 0..4 {
            let item = if i < n { codec.item(r.var()?)? } else { 0 };
            if item == 0 {
                out.push(0);
            } else {
                out.push(1);
                var(out, item);
                out.extend([1, 0, 0]);
            }
        }
    } else {
        out.push(4);
        for _ in 0..4 {
            let id = if r.flag()? {
                let id = r.var()?;
                let count = r.var()?;
                patch(
                    r,
                    &mut Vec::new(),
                    codec,
                    depth + 1,
                    id,
                    Layout::Template(count),
                )?;
                id
            } else {
                BRICK
            };
            var(out, codec.item(id)?);
        }
    }
    Some(())
}

fn component(
    r: &mut Reader,
    out: &mut Vec<u8>,
    codec: Codec,
    id: i32,
    depth: usize,
) -> Option<bool> {
    let v = codec.version;
    match id {
        6 | 9 => codec.text(r, out)?,
        0 | 22 | 45 | 62 | 82 => out.extend_from_slice(r.tag()?),
        1..=3
        | 12
        | 19
        | 31
        | 42..=44
        | 47
        | 49
        | 51
        | 66
        | 76
        | 89..=104
        | 106
        | 108..=118
        | 122 => {
            r.copy_var(out)?;
        }
        4 | 20 | 34 | 121 => (),
        // These four Pumpkin codecs have zero-byte stubs; vanilla expects NBT.
        50 | 60 | 69 | 83 => {
            if codec.to_server {
                r.tag()?;
            }
            return Some(false);
        }
        5 => r.copy(out, 6)?,
        7 | 48 | 55 => r.copy(out, 4)?,
        8 | 64 | 65 | 67 | 105 | 107 => {
            if v.0 == 774 {
                if codec.to_server {
                    if !r.flag()? {
                        r.blob()?;
                        return Some(false);
                    }
                } else {
                    out.push(1);
                }
            }
            if r.copy_var(out)? == 0 && matches!(id, 64 | 65 | 67) {
                return None;
            }
        }
        10 | 35 | 74 => blob(out, r.blob()?),
        11 => {
            for _ in 0..r.copy_count(out, 256)? {
                codec.text(r, out)?;
            }
        }
        13 | 46 | 56 => {
            for _ in 0..r.copy_count(out, 65536)? {
                let key = r.var()?;
                var(
                    out,
                    if id == 56 {
                        map(codec.table(&MOB_EFFECT, &TO_SERVER_MOB_EFFECT), key)?
                    } else {
                        key
                    },
                );
                r.copy_var(out)?;
            }
        }
        14 | 15 => predicates(r, out, codec)?,
        16 => {
            for _ in 0..r.copy_count(out, 256)? {
                var(
                    out,
                    map(codec.table(&ATTRIBUTE, &TO_SERVER_ATTRIBUTE), r.var()?)?,
                );
                blob(out, r.blob()?);
                r.copy(out, 8)?;
                r.copy_var(out)?;
                r.copy_var(out)?;
                if r.copy_var(out)? == 2 {
                    codec.text(r, out)?;
                }
            }
        }
        17 => {
            for width in [4, 1, 0, 4] {
                let n = r.copy_count(out, 65536)?;
                if width > 0 {
                    r.copy(out, n * width)?;
                } else {
                    for _ in 0..n {
                        blob(out, r.blob()?);
                    }
                }
            }
        }
        18 => {
            if codec.to_server {
                out.push(0);
            } else {
                r.flag()?;
            }
            r.copy(out, 1)?;
            let mut hidden = Vec::new();
            for _ in 0..r.count(256)? {
                if let Some(key) = codec.component(r.var()?) {
                    hidden.push(key);
                }
            }
            var(out, hidden.len() as i32);
            for key in hidden {
                var(out, key);
            }
        }
        21 => r.copy(out, 1)?,
        23 => {
            r.copy_var(out)?;
            r.copy(out, 5)?;
        }
        24 | 36 => {
            if id == 24 {
                r.copy(out, 4)?;
                r.copy_var(out)?;
                codec.equip_or_consume_sound(r, out)?;
                r.copy(out, 1)?;
            }
            for _ in 0..r.copy_count(out, 1024)? {
                match r.copy_var(out)? {
                    0 => {
                        effects(r, out, codec)?;
                        r.copy(out, 4)?;
                    }
                    1 => id_set(r, out, codec.table(&MOB_EFFECT, &TO_SERVER_MOB_EFFECT))?,
                    2 => (),
                    3 => {
                        r.copy(out, 4)?;
                        if v.0 >= 777 {
                            if codec.to_server {
                                r.flag()?;
                            } else {
                                out.push(0);
                            }
                        }
                    }
                    4 => codec.sound(r, out)?,
                    _ => return None,
                }
            }
        }
        25 | 81 => nested(r, out, codec, depth + 1)?,
        26 => {
            r.copy(out, 4)?;
            if optional(r, out)? {
                blob(out, r.blob()?);
            }
        }
        27 => return damage_set(r, out, codec),
        28 => {
            for _ in 0..r.copy_count(out, 65536)? {
                id_set(r, out, codec.table(&BLOCK, &TO_SERVER_BLOCK))?;
                if optional(r, out)? {
                    r.copy(out, 4)?;
                }
                if optional(r, out)? {
                    r.copy(out, 1)?;
                }
            }
            r.copy(out, 4)?;
            r.copy_var(out)?;
            r.copy(out, 1)?;
        }
        29 => {
            r.copy_var(out)?;
            r.copy(out, 4)?;
        }
        30 => r.copy(out, 24)?,
        32 => {
            r.copy_var(out)?;
            codec.equip_or_consume_sound(r, out)?;
            for _ in 0..2 {
                if optional(r, out)? {
                    blob(out, r.blob()?);
                }
            }
            if optional(r, out)? {
                id_set(r, out, codec.table(&ENTITY_TYPE, &TO_SERVER_ENTITY_TYPE))?;
            }
            r.copy(out, 5)?;
            codec.equip_or_consume_sound(r, out)?;
        }
        33 => id_set(r, out, codec.table(&ITEM, &TO_SERVER_ITEM))?,
        37..=39 => weapon(r, out, codec, id)?,
        40 | 41 | 59 => {
            r.copy_var(out)?;
            r.copy_var(out)?;
        }
        52 | 53 | 78 => {
            for _ in 0..r.copy_count(out, 65536)? {
                if id == 78 {
                    let present = if codec.to_server && v.0 == 774 {
                        if *r.bytes.get(r.pos)? == 0 {
                            r.byte()?;
                            false
                        } else {
                            true
                        }
                    } else {
                        r.flag()?
                    };
                    if codec.to_server || v.0 != 774 || !present {
                        out.push(present as u8);
                    }
                    if !present {
                        continue;
                    }
                }
                nested(r, out, codec, depth + 1)?;
            }
        }
        54 => {
            if optional(r, out)? {
                var(out, map(codec.table(&POTION, &TO_SERVER_POTION), r.var()?)?);
            }
            if optional(r, out)? {
                r.copy(out, 4)?;
            }
            effects(r, out, codec)?;
            if optional(r, out)? {
                blob(out, r.blob()?);
            }
        }
        57 | 58 => {
            if id == 58 {
                blob(out, r.blob()?);
                if optional(r, out)? {
                    blob(out, r.blob()?);
                }
                blob(out, r.blob()?);
                r.copy_var(out)?;
            }
            for _ in 0..r.copy_count(out, 1024)? {
                if id == 57 {
                    blob(out, r.blob()?);
                    if optional(r, out)? {
                        blob(out, r.blob()?);
                    }
                } else {
                    codec.text(r, out)?;
                    if optional(r, out)? {
                        codec.text(r, out)?;
                    }
                }
            }
            if id == 58 {
                r.copy(out, 1)?;
            }
        }
        61 | 63 => {
            let table = if id == 61 {
                codec.table(&ENTITY_TYPE, &TO_SERVER_ENTITY_TYPE)
            } else {
                codec.table(&BLOCK_ENTITY_TYPE, &TO_SERVER_BLOCK_ENTITY_TYPE)
            };
            let kind = r.var()?;
            var(out, map(table, kind)?);
            if id == 63 && !codec.to_server {
                crate::chunk::block_entity(r.tag()?, out, v, kind)?;
            } else {
                out.extend_from_slice(r.tag()?);
            }
        }
        68 => {
            // Pumpkin's tag-only encoding predates the 26.1 holder set.
            if v.0 > 774 {
                if codec.to_server {
                    if r.var()? != 0 {
                        return None;
                    }
                } else {
                    out.push(0);
                }
            }
            blob(out, r.blob()?);
        }
        70 => {
            if optional(r, out)? {
                blob(out, r.blob()?);
                r.copy(out, 8)?;
            }
            r.copy(out, 1)?;
        }
        71 => firework(r, out)?,
        72 => {
            r.copy_var(out)?;
            for _ in 0..r.copy_count(out, 256)? {
                firework(r, out)?;
            }
        }
        73 => profile(r, out)?,
        75 => {
            for _ in 0..r.copy_count(out, 1024)? {
                if r.copy_var(out)? == 0 {
                    blob(out, r.blob()?);
                    blob(out, r.blob()?);
                }
                r.copy_var(out)?;
            }
        }
        77 => pot(r, out, codec, depth)?,
        79 => {
            for _ in 0..r.copy_count(out, 1024)? {
                blob(out, r.blob()?);
                blob(out, r.blob()?);
            }
        }
        80 => {
            for _ in 0..r.copy_count(out, 1024)? {
                var(
                    out,
                    map(codec.table(&ENTITY_TYPE, &TO_SERVER_ENTITY_TYPE), r.var()?)?,
                );
                out.extend_from_slice(r.tag()?);
                r.copy_var(out)?;
                r.copy_var(out)?;
            }
        }
        84 => codec.sound(r, out)?,
        85..=87 => {
            for _ in 0..if id == 85 { 1 } else { 2 } {
                if optional(r, out)? {
                    r.copy(out, 4)?;
                } else {
                    blob(out, r.blob()?);
                }
            }
        }
        88 => {
            id_set(r, out, codec.table(&ENTITY_TYPE, &TO_SERVER_ENTITY_TYPE))?;
            r.copy(out, 4)?;
        }
        119 | 120 => {
            for _ in 0..4 {
                codec.text(r, out)?;
            }
            if optional(r, out)? {
                for _ in 0..4 {
                    codec.text(r, out)?;
                }
            }
            r.copy_var(out)?;
            r.copy(out, 1)?;
        }
        _ => return None,
    }
    Some(true)
}

fn slot(r: &mut Reader, out: &mut Vec<u8>, v: Version, depth: usize) -> Option<()> {
    if depth > 16 {
        return None;
    }
    let kind = r.var()?;
    let start = out.len();
    let mapped = map(SLOT_DISPLAY[v.index()], kind);
    if let Some(id) = mapped {
        var(out, id);
    } else if !matches!(kind, 2 | 3 | 7) {
        return None;
    }
    match kind {
        0 | 1 => (),
        // 1.21.11 displays the underlying item without the potion, filter or dye preview.
        2 => slot(r, out, v, depth + 1)?,
        3 => {
            let source = out.len();
            slot(r, out, v, depth + 1)?;
            let component = map(DATA_COMPONENT_TYPE[v.index()], r.var()?);
            if let (Some(_), Some(id)) = (mapped, component) {
                var(out, id);
            } else {
                out.drain(start..source);
            }
        }
        4 => {
            let item = r.var()?;
            let target = map(ITEM[v.index()], item)?;
            if let Some(entry) = ITEM_NAMES.get(v, item) {
                // A bare recipe icon has no component patch. Promote it to an item stack.
                out.truncate(start);
                var(out, map(SLOT_DISPLAY[v.index()], 5)?);
                Layout::Template(1).header(out, Codec::client(v), target);
                patch_header(out, 0, Some(0), Some(entry), entry.stack_size)?;
            } else {
                var(out, target);
            }
        }
        5 => template(r, out, v)?,
        6 => blob(out, r.blob()?),
        7 => {
            slot(r, out, v, depth + 1)?;
            if mapped.is_none() {
                out.truncate(start);
            }
            slot(r, out, v, depth + 1)?;
        }
        8 => {
            slot(r, out, v, depth + 1)?;
            slot(r, out, v, depth + 1)?;
            if r.copy_var(out)? == 0 {
                blob(out, r.blob()?);
                crate::component::write(r, out, v)?;
                out.push(r.flag()? as u8);
            }
        }
        9 | 10 => {
            let n = if kind == 9 {
                2
            } else {
                r.copy_count(out, 65536)?
            };
            for _ in 0..n {
                slot(r, out, v, depth + 1)?;
            }
        }
        _ => return None,
    }
    Some(())
}

fn display(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let kind = r.copy_var(out)?;
    let slots = match kind {
        0 | 1 => {
            if kind == 1 {
                r.copy_var(out)?;
                r.copy_var(out)?;
            }
            r.copy_count(out, 1024)? + 2
        }
        2 => 4,
        3 => 3,
        4 => 5,
        _ => return None,
    };
    for _ in 0..slots {
        slot(r, out, v, 0)?;
    }
    if kind == 2 {
        r.copy_var(out)?;
        r.copy(out, 4)?;
    }
    Some(())
}

fn recipes(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    for _ in 0..r.copy_count(out, 262144)? {
        r.copy_var(out)?;
        display(r, out, v)?;
        r.copy_var(out)?;
        var(out, map(RECIPE_BOOK_CATEGORY[v.index()], r.var()?)?);
        if optional(r, out)? {
            for _ in 0..r.copy_count(out, 1024)? {
                id_set(r, out, ITEM[v.index()])?;
            }
        }
        r.copy(out, 1)?;
    }
    r.copy(out, 1)
}

fn advances(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    r.copy(out, 1)?;
    for _ in 0..r.copy_count(out, 262144)? {
        blob(out, r.blob()?);
        if optional(r, out)? {
            blob(out, r.blob()?);
        }
        let visible = optional(r, out)?;
        if visible {
            crate::component::write(r, out, v)?;
            crate::component::write(r, out, v)?;
            template(r, out, v)?;
            r.copy_var(out)?;
            let flags = r.int()?;
            out.extend_from_slice(&flags.to_be_bytes());
            if flags & 1 != 0 {
                blob(out, r.blob()?);
            }
        }
        let start = r.pos;
        for _ in 0..r.count(65536)? {
            for _ in 0..r.count(65536)? {
                r.blob()?;
            }
        }
        r.flag()?;
        let requirements = &r.bytes[start..r.pos];
        let pos = r.take(8)?;
        if v.0 < 777 && visible {
            out.extend_from_slice(pos);
        }
        out.extend_from_slice(requirements);
        if v.0 == 777 {
            out.extend_from_slice(pos);
        }
    }
    let start = r.pos;
    for _ in 0..r.count(262144)? {
        r.blob()?;
    }
    for _ in 0..r.count(262144)? {
        r.blob()?;
        for _ in 0..r.count(65536)? {
            r.blob()?;
            if r.flag()? {
                r.take(8)?;
            }
        }
    }
    r.flag()?;
    out.extend_from_slice(&r.bytes[start..r.pos]);
    Some(())
}

fn cost(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let item = r.var()?;
    let count = r.var()?;
    patch(r, out, Codec::client(v), 0, item, Layout::Cost(count))
}

pub fn translate(r: &mut Reader, out: &mut Vec<u8>, v: Version, id: i32) -> Option<()> {
    match id {
        19 | 21 => {
            r.copy_var(out)?;
            r.copy_var(out)?;
            if id == 19 {
                for _ in 0..r.copy_count(out, 65536)? {
                    stack(r, out, v)?;
                }
            } else {
                r.copy(out, 2)?;
            }
            stack(r, out, v)?;
        }
        54 => {
            r.copy_var(out)?;
            for _ in 0..r.copy_count(out, 65536)? {
                cost(r, out, v)?;
                stack(r, out, v)?;
                if optional(r, out)? {
                    cost(r, out, v)?;
                }
                r.copy(out, 25)?;
            }
            r.copy_var(out)?;
            r.copy_var(out)?;
            r.copy(out, 2)?;
        }
        65 => {
            r.copy_var(out)?;
            display(r, out, v)?;
        }
        76 => recipes(r, out, v)?,
        99 => stack(r, out, v)?,
        105 => {
            r.copy_var(out)?;
            loop {
                let slot = r.byte()?;
                out.push(slot);
                stack(r, out, v)?;
                if slot & 128 == 0 {
                    break;
                }
            }
        }
        111 => {
            r.copy_var(out)?;
            stack(r, out, v)?;
        }
        134 => advances(r, out, v)?,
        137 => {
            for _ in 0..r.copy_count(out, 65536)? {
                blob(out, r.blob()?);
                for _ in 0..r.copy_count(out, 65536)? {
                    var(out, map(ITEM[v.index()], r.var()?)?);
                }
            }
            for _ in 0..r.copy_count(out, 65536)? {
                id_set(r, out, ITEM[v.index()])?;
                slot(r, out, v, 0)?;
            }
        }
        _ => return None,
    }
    Some(())
}
