"""Generate compact ID ranges from the six vanilla server --reports outputs."""

import json
import subprocess
import sys
from functools import cache
from pathlib import Path
from zipfile import ZipFile

VERSIONS = ['1.21.11', '26.1', '26.2', '26.3', '26.4', '26.4.1']
ROOT = Path(sys.argv[1])
OUTPUT = Path(__file__).resolve().parents[1] / 'src' / 'tables.rs'
REGISTRIES = ('block', 'block_entity_type', 'item', 'entity_type', 'particle_type',
              'sound_event', 'menu', 'attribute', 'mob_effect', 'data_component_type',
              'map_decoration_type', 'custom_stat', 'recipe_book_category', 'slot_display',
              'command_argument_type', 'potion', 'fluid', 'game_event', 'villager_profession')
ITEM_REGISTRIES = ('block', 'block_entity_type', 'item', 'entity_type', 'sound_event',
                   'attribute', 'mob_effect', 'data_component_type', 'potion')


def report(version, kind):
    path = ROOT / version / 'generated' / 'reports' / f'{kind}.json'
    return json.loads(path.read_bytes())


def ids(entries):
    result = {name.split(':')[-1]: data['protocol_id'] for name, data in entries.items()}
    assert sorted(result.values()) == list(range(len(entries)))
    return result


def substitute(key, name, target):
    if name in target:
        return name
    if key in ('data_component_type', 'reverse'):
        return {'swing_animation': 'attack_animation', 'attack_animation': 'swing_animation'}.get(name)
    if key == 'command_argument_type':
        return 'color' if name == 'team_color' else 'string'
    if key == 'menu' and name == 'jukebox':
        return 'generic_9x3'
    if key == 'entity_type':
        return {'sulfur_cube': 'slime', 'ice_ball': 'snowball', 'frostbite': 'zombie',
                'cushion': 'falling_block'}.get(name, name.replace('poplar', 'oak'))
    if key not in ('block', 'item'):
        return None
    for old, new in [('poplar', 'birch'), ('golden_dandelion', 'dandelion'),
                     ('straw_bed', 'yellow_bed'), ('sulfur_cube_bucket', 'bucket'),
                     ('sulfur_cube', 'slime'), ('ice_crystal', 'amethyst_shard'),
                     ('cushion', 'carpet'), ('frostbite', 'zombie'), ('ice_ball', 'snowball'),
                     ('brittle_ice', 'ice'), ('snow_bricks', 'snow_block'),
                     ('packed_ice_bricks', 'packed_ice'), ('sulfur', 'yellow_terracotta'),
                     ('cinnabar', 'red_terracotta'), ('soulshale', 'deepslate')]:
        candidate = name.replace(old, new)
        if candidate in target:
            return candidate
    for suffix, fallback in [('_leaves', 'birch_leaves'), ('_slab', 'stone_slab'),
                             ('_stairs', 'stone_stairs'), ('_wall', 'cobblestone_wall'),
                             ('_map', 'filled_map'), ('_shrub', 'dead_bush')]:
        if name.endswith(suffix):
            return fallback
    return 'stone' if key == 'block' else 'paper'


def remap(key, source, target):
    return [target.get(substitute(key, name, target), -1) for name in sorted(source, key=source.get)]


def english_names():
    version = VERSIONS[-1]
    root = ROOT / version
    lang = root / 'generated/reports/en_us.json'
    if lang.exists():
        return json.loads(lang.read_bytes())
    with ZipFile(root / f'versions/{version}/server-{version}.jar') as jar:
        return json.loads(jar.read('assets/minecraft/lang/en_us.json'))


@cache
def stack_size(version, name):
    if version == VERSIONS[0]:
        item = legacy_items()['minecraft:' + name]
    else:
        item = report(version, f'minecraft/components/item/{name}')
    size = item['components']['minecraft:max_stack_size']
    assert 1 <= size <= 99
    return size


@cache
def legacy_items():
    return report(VERSIONS[0], 'items')


def catalog(key, tables, lang):
    server = tables[-1]
    missing = [server.keys() - client.keys() for client in tables[:-1]]
    keys = sorted(set().union(*missing))
    assert len(keys) <= 255, 'widen the one-based name index'
    rows = []
    for name in keys:
        clients = [table for table in tables[:-1] if name not in table]
        replacement = substitute(key, name, clients[0])
        assert all(replacement in t and substitute(key, name, t) == replacement for t in clients)
        kind = 'entity' if key == 'entity_type' else key
        translation = f'{kind}.minecraft.{name}'
        if key == 'item' and translation not in lang:
            translation = f'block.minecraft.{name}'
        display = lang[translation]
        if name.startswith('music_disc_'):
            display += ' (' + name.removeprefix('music_disc_').replace('_', ' ').title() + ')'
        row = f'Name::new({server[name]},"{name}","{replacement}",{json.dumps(display, ensure_ascii=False)})'
        if key == 'item':
            size = stack_size(VERSIONS[-1], name)
            sizes = {stack_size(v, replacement) for v, names in zip(VERSIONS, missing) if name in names}
            assert len(sizes) == 1, f'substitute size varies by version: {name}'
            if size not in sizes:
                row += f'.with_stack_size({size})'
        rows.append(row)
    indices = []
    for names in missing:
        index = [0] * len(server) if names else []
        for i, name in enumerate(keys, 1):
            if name in names:
                index[server[name]] = i
        indices.append('&' + str(index))
    return (f'pub static {key.upper()}_NAMES: Catalog = Catalog {{ entries: &[' + ','.join(rows)
            + '], by_version: [' + ','.join(indices) + '] };')


def states(source, target):
    target = {key.split(':')[-1]: data for key, data in target.items()}
    result = [-1] * sum(len(block['states']) for block in source.values())
    for key, data in source.items():
        name = substitute('block', key.split(':')[-1], target)
        block = target[name]
        defaults = next(s for s in block['states'] if s.get('default'))
        lookup = {tuple(sorted(s.get('properties', {}).items())): s['id'] for s in block['states']}
        for state in data['states']:
            props = defaults.get('properties', {}).copy()
            for prop, value in state.get('properties', {}).items():
                if value in block.get('properties', {}).get(prop, ()):
                    props[prop] = value
            result[state['id']] = lookup.get(tuple(sorted(props.items())), defaults['id'])
    assert min(result) == 0
    return result


def ranges(values):
    # Consecutive source IDs usually map to consecutive target IDs. A zero step
    # also compresses all the variants of a block with one fallback state.
    result = []
    i = 0
    while i < len(values):
        base = values[i]
        step = int(i + 1 < len(values) and values[i+1] == base + 1 and base != -1)
        end = i + 1
        while end < len(values) and values[end] == base + step * (end - i):
            end += 1
        result.append((i, base, step))
        i = end
    result.append((i, -1, 0))
    return '&[' + ','.join(map(str, result)) + ']'


def generate():
    packets = [report(v, 'packets') for v in VERSIONS]
    regs = [report(v, 'registries') for v in VERSIONS]
    blocks = [report(v, 'blocks') for v in VERSIONS]
    lang = english_names()
    lines = ['// Generated from vanilla server reports by tools/generate.py.',
             'use super::{Map, component::{Catalog, Name}};']
    for phase, direction, name in [('play','clientbound','CLIENT'),('play','serverbound','SERVER'),('configuration','clientbound','CONFIG')]:
        tables = [ids(p[phase][direction]) for p in packets]
        rows = []
        for table in tables[:-1]:
            source, target = (table, tables[-1]) if direction == 'serverbound' else (tables[-1], table)
            if direction == 'serverbound':
                target = dict(target, swing=target['punch'], spectate_entity=target['spectator_action'])
            row = remap(name, source, target)
            if direction == 'serverbound':
                assert -1 not in row
            rows.append('&' + str(row))
        lines.append(f'pub const {name}: [&[i16];5]=[' + ','.join(rows) + '];')
    for key in (*REGISTRIES, 'state'):
        if key == 'state':
            rows = [states(blocks[-1], b) for b in blocks[:-1]]
            bits = [max(row).bit_length() for row in rows]
            lines.append(f'pub const STATE_BITS: [usize;5]={bits};')
        else:
            tables = [ids(r['minecraft:'+key]['entries']) for r in regs]
            rows = [remap(key, tables[-1], t) for t in tables[:-1]]
            if key in ITEM_REGISTRIES:
                reverse = [ranges(remap('reverse', t, tables[-1])) for t in tables[:-1]]
                lines.append(f'pub const TO_SERVER_{key.upper()}: [Map;5]=[' + ','.join(reverse) + '];')
            if key == 'item':
                lines.append(f'pub const BRICK: i32 = {tables[-1]["brick"]};')
            if key == 'block_entity_type':
                lines.append(f'pub const DECORATED_POT: i32 = {tables[-1]["decorated_pot"]};')
            if key in ('item', 'entity_type', 'block'):
                lines.append(catalog(key, tables, lang))
        lines.append(f'pub const {key.upper()}: [Map;5]=[' + ','.join(map(ranges,rows)) + '];')
    for key in ('game_rule', 'command_suggestion_type'):
        table = ids(regs[-1]['minecraft:'+key]['entries'])
        lines.append(f'pub const {key.upper()}: &[&str]=&' + json.dumps(sorted(table,key=table.get)) + ';')
    lines.append('pub const UNKNOWN_ENV: [&[&str];5]=[')
    env = [set(r['minecraft:environment_attribute']['entries']) for r in regs]
    for keys in env[:-1]:
        lines.append('&'+json.dumps(sorted(env[-1]-keys))+',')
    lines.append('];')
    OUTPUT.write_text('\n'.join(lines) + '\n')
    subprocess.run(['rustfmt', '--edition', '2024', OUTPUT], check=True)


if __name__ == '__main__':
    generate()
