//! Raw Java packet translation for the 26.4.1 Pumpkin host.

mod chunk;
mod component;
mod entity;
mod items;
mod play;
mod registry;
mod serverbound;
mod tables;
#[cfg(test)]
mod tests;
mod wire;

use pumpkin_plugin_api::{
    Context, EventHandler, EventPriority, EventRef, JavaMinecraftVersion as Java, Plugin,
    PluginMetadata, Result, Server,
    events::{
        JavaConnectionPacketSentEvent, PacketReceivedEvent, PacketSentEvent, PlayerLeaveEvent,
    },
    host::event::{JavaConnectionState as State, RawPacket},
    register_plugin,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use wire::{Reader, var};

const SUPPORTED: &[Java] = &[Java::V12111, Java::V261, Java::V262, Java::V263, Java::V264];

#[derive(Clone, Copy, Debug)]
struct Version(u16);

impl Version {
    fn from_java(version: Java) -> Option<Self> {
        SUPPORTED
            .iter()
            .position(|&v| v == version)
            .map(|index| Self(774 + index as u16))
    }

    fn index(self) -> usize {
        usize::from(self.0 - 774)
    }

    fn client(self, id: i32) -> Option<i32> {
        let id = if id == 124 && self.0 < 777 { 3 } else { id };
        packet_id(tables::CLIENT[self.index()], id)
    }
}

fn packet_id(table: &[i16], id: i32) -> Option<i32> {
    let mapped = *table.get(id as usize)?;
    (mapped >= 0).then_some(i32::from(mapped))
}

type Map = &'static [(i32, i32, i32)];

fn map(table: Map, id: i32) -> Option<i32> {
    let end = table.partition_point(|&(start, _, _)| start <= id);
    let &(start, base, step) = table.get(end.checked_sub(1)?)?;
    (base >= 0).then_some(base + (id - start) * step)
}

fn rewrite(
    payload: &mut Vec<u8>,
    f: impl FnOnce(&mut Reader, &mut Vec<u8>) -> Option<()>,
) -> Option<()> {
    let mut r = Reader::new(payload);
    let mut out = Vec::with_capacity(payload.len());
    f(&mut r, &mut out)?;
    if !r.done() {
        return None;
    }
    *payload = out;
    Some(())
}

fn transfer(r: &mut Reader, out: &mut Vec<u8>) -> Option<()> {
    wire::text(out, r.text()?);
    var(out, r.var()?);
    r.var()?;
    Some(())
}

fn connection(v: Version, state: State, id: i32, data: &mut Vec<u8>) -> Option<i32> {
    if v.0 >= 778 {
        return Some(id);
    }
    match (state, id) {
        (State::Login, 2) => {
            let trim = if v.0 < 776 { 17 } else { 1 };
            let size = data.len().checked_sub(trim)?;
            if size < 18 {
                return None;
            }
            data.truncate(size);
        }
        (State::Login, 6) => return None,
        (State::Config, _) => {
            let mapped = packet_id(tables::CONFIG[v.index()], id)?;
            match id {
                7 => rewrite(data, |r, out| registry::data(r, out, v))?,
                12 => rewrite(data, transfer)?,
                14 => rewrite(data, |r, out| registry::tags(r, out, v))?,
                _ => (),
            }
            return Some(mapped);
        }
        _ => (),
    }
    Some(id)
}

struct ConnectionSent;

impl EventHandler<JavaConnectionPacketSentEvent> for ConnectionSent {
    async fn handle(&self, _: Server, event: EventRef<'_, JavaConnectionPacketSentEvent>) {
        let Ok(mut sent) = event.get() else {
            return;
        };
        let Some(v) = Version::from_java(sent.version) else {
            return;
        };
        if sent.cancelled {
            return;
        }
        match connection(v, sent.state, sent.packet_id, &mut sent.raw_payload) {
            Some(id) => sent.packet_id = id,
            None => sent.cancelled = true,
        }
        if event.set(sent).is_err() {
            tracing::error!("viaversion: connection event write failed");
        }
    }
}

static DROPPED: [AtomicUsize; 145] = [const { AtomicUsize::new(0) }; 145];

struct PlaySent;

impl EventHandler<PacketSentEvent> for PlaySent {
    async fn handle(&self, _: Server, event: EventRef<'_, PacketSentEvent>) {
        let Ok(mut sent) = event.get() else {
            return;
        };
        if sent.cancelled {
            return;
        }
        let Some(v) = sent
            .player
            .as_java()
            .and_then(|p| Version::from_java(p.get_version()))
        else {
            return;
        };
        if v.0 >= 778 {
            return;
        }
        let id = sent.packet_id;
        // Pumpkin defines extra_packets as already encoded for the recipient.
        let mut extras = Vec::<RawPacket>::new();
        let player = sent.player.get_id();
        let result = entity::with_player((player.high, player.low), |tracker| {
            play::translate(v, id, &mut sent.raw_payload, &mut extras, tracker)
        });
        match result {
            Some(mapped) => {
                sent.packet_id = mapped;
                sent.extra_packets.extend(extras);
            }
            None => {
                sent.cancelled = true;
                if v.client(id).is_some()
                    && let Some(count) = DROPPED.get(id as usize)
                    && count.fetch_add(1, Ordering::Relaxed).is_multiple_of(256)
                {
                    tracing::warn!(
                        id,
                        protocol = v.0,
                        bytes = sent.raw_payload.len(),
                        "viaversion: omitted unsupported play payload"
                    );
                }
            }
        }
        if event.set(sent).is_err() {
            tracing::error!("viaversion: outgoing event write failed");
        }
    }
}

struct PlayReceived;

struct Leave;

impl EventHandler<PlayerLeaveEvent> for Leave {
    async fn handle(&self, _: Server, event: EventRef<'_, PlayerLeaveEvent>) {
        if let Ok(leave) = event.get() {
            let player = leave.player.get_id();
            entity::forget((player.high, player.low));
        }
    }
}

impl EventHandler<PacketReceivedEvent> for PlayReceived {
    async fn handle(&self, _: Server, event: EventRef<'_, PacketReceivedEvent>) {
        let Ok(mut recv) = event.get() else {
            return;
        };
        if recv.cancelled {
            return;
        }
        let Some(v) = recv
            .player
            .as_java()
            .and_then(|p| Version::from_java(p.get_version()))
        else {
            return;
        };
        let id = recv.packet_id;
        let spectator = v.0 == 774
            && id == 25
            && matches!(
                recv.player.get_gamemode(),
                pumpkin_plugin_api::host::common::GameMode::Spectator
            );
        match serverbound::translate(v, id, &mut recv.raw_payload, spectator) {
            Some(mapped) => {
                recv.packet_id = mapped;
                if mapped == 0 && v.0 < 777 {
                    // This Pumpkin reader requires the echo but confirms the pending server position by ID.
                    let (x, y, z) = recv.player.get_position();
                    for coord in [x, y, z] {
                        recv.raw_payload.extend_from_slice(&coord.to_be_bytes());
                    }
                    recv.raw_payload
                        .extend_from_slice(&recv.player.get_yaw().to_be_bytes());
                    recv.raw_payload
                        .extend_from_slice(&recv.player.get_pitch().to_be_bytes());
                }
            }
            None => recv.cancelled = true,
        }
        if event.set(recv).is_err() {
            tracing::error!("viaversion: incoming event write failed");
        }
    }
}

struct ViaVersion;

impl Plugin for ViaVersion {
    fn new() -> Self {
        Self
    }

    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            name: "viaversion".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            authors: Vec::new(),
            description: env!("CARGO_PKG_DESCRIPTION").into(),
            dependencies: Vec::new(),
            permissions: Vec::new(),
        }
    }

    async fn on_load(&self, context: Context) -> Result<()> {
        context.register_java_versions(SUPPORTED);
        context.register_event_handler::<JavaConnectionPacketSentEvent, _>(
            ConnectionSent,
            EventPriority::Normal,
            true,
        );
        context.register_event_handler::<PacketSentEvent, _>(PlaySent, EventPriority::Normal, true);
        context.register_event_handler::<PacketReceivedEvent, _>(
            PlayReceived,
            EventPriority::Normal,
            true,
        );
        context.register_event_handler::<PlayerLeaveEvent, _>(Leave, EventPriority::Normal, true);
        tracing::info!("viaversion: translating Java protocols 774-778 on 779");
        Ok(())
    }
}

register_plugin!(ViaVersion);
