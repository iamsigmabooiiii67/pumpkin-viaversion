# pumpkin-viaversion

One WASM plugin translates Java Edition packets between older clients and
Pumpkin 26.4.1 (protocol 779, build `731287d`). Clients need no extra mods.
This is an independent Pumpkin plugin. It does not load the Java ViaVersion jars.

| Java client | Protocol | Missing items | Missing blocks | Missing entity types |
| --- | ---: | ---: | ---: | ---: |
| 1.21.11 | 774 | 181 | 145 | 6 |
| 26.1 | 775 | 180 | 143 | 6 |
| 26.2 | 776 | 149 | 115 | 5 |
| 26.3 | 777 | 28 | 25 | 2 |
| 26.4 | 778 | 0 | 0 | 0 |
| 26.4.1 | 779 | 0 | 0 | 0 |

## Names by client version

The generator compares each client's registry with 26.4.1 at build time. A
lookup by protocol and server ID selects an English name only for entries
missing on that client. The two new music discs include their titles in
parentheses so players can tell them apart. On 1.21.11 the `Golden Dandelion`
uses the regular dandelion model. Starting with 26.1 the game uses its native
item and localized name. A normal dandelion keeps its name on every version.
Protocol 778 only needs incoming game rule translation. Protocol 779 uses
Pumpkin's native handling.

The plugin writes names into outgoing stacks, including nested inventories,
equipment, recipe icons, trades and advancements. It also handles chat
tooltips and block or entity names in translated text. A missing entity gets
a client-side name when it spawns. A real custom name takes precedence. The
plugin does not scan inventories on a timer or write these names into the world.

When a substitute stacks differently, the client gets the server's stack limit.
For example, a recipe for four Straw Beds still works on a client whose yellow
beds normally stack to one. Explicit stack limits on the item take precedence.

## Build and test

Run these commands from the directory containing `Cargo.toml` with a Rust toolchain that
supports WASI Preview 3. The Android host uses `wasm32-wasip3`.

```sh
rustup target add wasm32-wasip3
cargo fmt --check
cargo test --locked
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo build --release --locked --target wasm32-wasip3
```

The file to install is `target/wasm32-wasip3/release/pumpkin_viaversion.wasm`.
Cargo pins the plugin API to the same Pumpkin revision as the server.

## Install on Pumpkin Android

1. Stop the server. Save a copy of the previous WASM outside `plugins/`.
2. In the web panel's Files page, open `plugins` and upload the WASM there.
   Replace the existing `pumpkin_viaversion.wasm`. Pumpkin scans the top level
   of `plugins/` and ignores the Rust project directory.
3. Enable plugins. A local build is unsigned, so the host must allow unsigned
   plugins for this file to load.
4. Start Pumpkin. Look for `Loaded viaversion (0.2.0)` and
   `viaversion: translating Java protocols 774-778 on 779` in the console.
5. Join with an older client. Check that terrain loads and movement continues
   across chunk boundaries. Check an operator login separately: operators
   receive a larger command tree that includes server-only registries.
6. On a test world, run `/give @s minecraft:ice_ball 1` as an operator. On
   1.21.11, chat should say `Ice Ball` and the inventory should show a snowball
   named `Ice Ball`. Move it to a different hotbar slot in Creative. Use
   `/clear @s minecraft:ice_ball 0` to count it without removing it.
7. Compare `/give @s minecraft:golden_dandelion` on 1.21.11 and 26.1. Both
   should show the flower's name. Only 26.1 has the native model. On 26.1
   or 26.2, `/give @s minecraft:straw_bed 4` should give one stack of four
   named `Straw Bed` with a yellow bed icon.

## How translation works

Pumpkin serializes play packets in the server's version. The plugin rewrites
the ID and payload for each older recipient and converts incoming play packets
back to protocol 779. The host handles framing, compression and encryption.

- `registry.rs` filters configuration registries and transforms tags and NBT
  while keeping synchronized registry entries in the server's order.
- `chunk.rs` samples the center of each 4x4x4 biome cell, rebuilds palettes,
  remaps block states and converts light masks. It rewrites decorated pot
  faces for clients before 26.3. Protocol 774 omits the per-section fluid count.
- `component.rs` translates item and entity IDs in hover events, including
  nested operator command feedback, and supplies names for missing translations.
- `play.rs` handles the command tree, login and respawn data, clocks, teams,
  maps, statistics and block changes. `entity.rs` tracks entity types per
  player for metadata and movement updates.
- `items.rs` translates item stacks, component patches, inventory contents,
  merchant offers, recipes and advancements. `serverbound.rs` handles clicks,
  interactions, player actions, sign edits and game rules.

## Compatibility limits

Older clients see substitutes for newer blocks, items and mobs. For example,
an older client sees a slime for a sulfur cube. Some sound and particle effects
are simplified or silent. The jukebox playlist opens as a 27-slot chest.
On 1.21.11, potion, dye and component-filter recipe previews show the base
item. The server still checks the ingredients.

The plugin recognizes the label when a Creative player moves a stack. Selecting
a regular snowball from the older Creative menu still gives a snowball. Explicit
`item_name` edits or removals take precedence and can prevent this conversion.
If an older build already saved a substitute as a regular snowball, that stack
keeps its saved identity. Use `/give @s minecraft:ice_ball` for a new Ice Ball.
The models and the block IDs shown in the debug screen still belong to the
older client. Resource packs and new Creative menu entries are outside this plugin.

Packets without a target ID are skipped. Unsupported layouts, including some
custom item predicates and inline registry holders, can cause a whole update
to be skipped. Check `viaversion: omitted unsupported play payload` for the
server packet ID, client protocol and payload length. The warning is rate
limited per packet ID. Keep both the server log and the client's `latest.log`
when reporting a disconnect.

## Regenerate mappings

`src/tables.rs` contains the generated tables. Normal builds do not need Minecraft jars.
To regenerate the tables, produce vanilla server `--reports` output for all
six releases in the table above. Put each release under
`<root>/<version>/generated/reports/` with `packets.json`, `registries.json`
and `blocks.json`. Keep the item reports too: `items.json` for 1.21.11 and
`minecraft/components/item/*.json` for 26.x. Keep the unpacked server jar at
`<root>/26.4.1/versions/26.4.1/server-26.4.1.jar` or copy its
`assets/minecraft/lang/en_us.json` to `<root>/26.4.1/generated/reports/en_us.json`.
Then run:

```sh
python3 tools/generate.py <root>
```

The generator maps names and block properties, then compresses consecutive
IDs into ranges. Packet field order and component codecs still need review
when updating the pinned Pumpkin version.
