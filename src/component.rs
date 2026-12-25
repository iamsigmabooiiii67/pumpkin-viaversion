use crate::{
    Version, map,
    tables::{BLOCK_NAMES, ENTITY_TYPE_NAMES, ITEM, ITEM_NAMES},
    wire::{Reader, name},
};

pub struct Name {
    id: i32,
    key: &'static str,
    pub substitute: &'static str,
    pub display: &'static str,
    pub stack_size: Option<u8>,
}

impl Name {
    pub const fn new(
        id: i32,
        key: &'static str,
        substitute: &'static str,
        display: &'static str,
    ) -> Self {
        Self {
            id,
            key,
            substitute,
            display,
            stack_size: None,
        }
    }

    pub const fn with_stack_size(mut self, size: u8) -> Self {
        self.stack_size = Some(size);
        self
    }
}

pub struct Catalog {
    pub entries: &'static [Name],
    pub by_version: [&'static [u8]; 5],
}

impl Catalog {
    // The generated index is one-based. Zero means the client has the real item.
    pub fn get(&self, v: Version, id: i32) -> Option<&'static Name> {
        let index = *self.by_version.get(v.index())?.get(id as usize)?;
        self.entries.get(usize::from(index.checked_sub(1)?))
    }

    pub fn named(&self, v: Version, key: &str) -> Option<&'static Name> {
        let index = self
            .entries
            .binary_search_by(|entry| entry.key.cmp(key))
            .ok()?;
        self.get(v, self.entries[index].id)
    }
}

const ITEM_PREFIX: &str = "pumpkin.viaversion.item.";

pub fn write_label(out: &mut Vec<u8>, entry: &Name) -> Option<()> {
    out.extend([10, 8]);
    name(out, b"translate")?;
    let size = u16::try_from(ITEM_PREFIX.len() + entry.key.len()).ok()?;
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(ITEM_PREFIX.as_bytes());
    out.extend_from_slice(entry.key.as_bytes());
    out.push(8);
    name(out, b"fallback")?;
    name(out, entry.display.as_bytes())?;
    out.push(0);
    Some(())
}

// Creative sends the whole stack back when a player moves it. The label is only
// meaningful for the specific substitute the client received on this protocol.
pub fn original_item(label: &[u8], substitute: i32, v: Version) -> Option<i32> {
    let mut r = Reader::new(label);
    if r.byte()? != 10 {
        return None;
    }
    let key = r.string_field(b"translate", 1)?.strip_prefix(ITEM_PREFIX)?;
    let entry = ITEM_NAMES.named(v, key)?;
    if map(ITEM[v.index()], entry.id)? != substitute
        || r.string_field(b"fallback", 1)? != entry.display
    {
        return None;
    }
    r.skip_tag(10, 0)?;
    r.done().then_some(entry.id)
}

#[derive(Clone, Copy)]
enum Hover {
    Item(&'static Name),
    Entity(&'static Name),
}

fn hover_target(r: &Reader, v: Version, depth: usize) -> Option<Hover> {
    // Compound field order is arbitrary. An entity and an item can share a name.
    let id = r.string_field(b"id", depth)?;
    let key = id.strip_prefix("minecraft:").unwrap_or(id);
    match r.string_field(b"action", depth)? {
        "show_item" => ITEM_NAMES.named(v, key).map(Hover::Item),
        "show_entity" => ENTITY_TYPE_NAMES.named(v, key).map(Hover::Entity),
        _ => None,
    }
}

fn translation(v: Version, value: &[u8]) -> Option<&'static str> {
    let value = std::str::from_utf8(value).ok()?;
    let (kind, key) = value.split_once(".minecraft.")?;
    let catalog = match kind {
        "item" => &ITEM_NAMES,
        "block" => &BLOCK_NAMES,
        "entity" => &ENTITY_TYPE_NAMES,
        _ => return None,
    };
    Some(catalog.named(v, key)?.display)
}

fn hover_item(
    out: &mut Vec<u8>,
    entry: &Name,
    components: Option<&[u8]>,
    v: Version,
    depth: usize,
) -> Option<()> {
    out.push(10);
    name(out, b"components")?;
    let mut named = false;
    let mut limit = entry.stack_size;
    if let Some(bytes) = components {
        let mut r = Reader::new(bytes);
        loop {
            let kind = r.byte()?;
            if kind == 0 {
                break;
            }
            let key = r.name()?;
            if matches!(key, b"minecraft:max_stack_size" | b"max_stack_size") && kind == 3 {
                limit = None;
                out.push(kind);
                name(out, key)?;
                r.copy(out, 4)?;
            } else if matches!(
                key,
                b"minecraft:item_name" | b"item_name" | b"minecraft:custom_name" | b"custom_name"
            ) {
                named = true;
                out.push(kind);
                name(out, key)?;
                rewrite(&mut r, out, v, kind, false, depth + 2)?;
            } else {
                r.skip_tag(kind, depth + 2)?;
            }
        }
    }
    if !named {
        out.push(8);
        name(out, b"minecraft:item_name")?;
        name(out, entry.display.as_bytes())?;
    }
    if let Some(size) = limit {
        out.push(3);
        name(out, b"minecraft:max_stack_size")?;
        out.extend_from_slice(&i32::from(size).to_be_bytes());
    }
    out.push(0);
    Some(())
}

fn rewrite(
    r: &mut Reader,
    out: &mut Vec<u8>,
    v: Version,
    kind: u8,
    hover: bool,
    depth: usize,
) -> Option<()> {
    if depth > 64 {
        return None;
    }
    match kind {
        9 => {
            let child = r.byte()?;
            let n = usize::try_from(r.int()?).ok()?;
            if n > r.bytes.len() - r.pos || (child == 0 && n > 0) {
                return None;
            }
            out.push(child);
            out.extend_from_slice(&(n as i32).to_be_bytes());
            for _ in 0..n {
                rewrite(r, out, v, child, false, depth + 1)?;
            }
        }
        10 => {
            let replacement = if hover {
                hover_target(r, v, depth)
            } else {
                None
            };
            let mut label = None;
            let mut has_fallback = false;
            let mut has_name = false;
            let mut components = None;
            loop {
                let child = r.byte()?;
                if child == 0 {
                    break;
                }
                let key = r.name()?;
                if key == b"components" && matches!(replacement, Some(Hover::Item(_))) {
                    let start = r.pos;
                    r.skip_tag(child, depth + 1)?;
                    if child == 10 {
                        components = Some(&r.bytes[start..r.pos]);
                    }
                    continue;
                }
                has_fallback |= key == b"fallback";
                has_name |= key == b"name";
                out.push(child);
                name(out, key)?;
                if child == 8
                    && key == b"id"
                    && let Some(Hover::Item(target) | Hover::Entity(target)) = replacement
                {
                    r.name()?;
                    name(out, target.substitute.as_bytes())?;
                } else if child == 8 && key == b"translate" {
                    let value = r.name()?;
                    label = translation(v, value);
                    name(out, value)?;
                } else {
                    rewrite(r, out, v, child, key == b"hover_event", depth + 1)?;
                }
            }
            if !has_fallback && let Some(label) = label {
                out.push(8);
                name(out, b"fallback")?;
                name(out, label.as_bytes())?;
            }
            match replacement {
                Some(Hover::Item(entry)) => hover_item(out, entry, components, v, depth)?,
                Some(Hover::Entity(entry)) if !has_name => {
                    out.push(8);
                    name(out, b"name")?;
                    name(out, entry.display.as_bytes())?;
                }
                _ => (),
            }
            out.push(0);
        }
        _ => {
            let start = r.pos;
            r.skip_tag(kind, depth)?;
            out.extend_from_slice(&r.bytes[start..r.pos]);
        }
    }
    Some(())
}

pub fn write(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let root = r.byte()?;
    out.push(root);
    rewrite(r, out, v, root, false, 0)
}

pub fn optional(r: &mut Reader, out: &mut Vec<u8>, v: Version) -> Option<()> {
    let present = r.flag()?;
    out.push(present as u8);
    if present {
        write(r, out, v)?;
    }
    Some(())
}
