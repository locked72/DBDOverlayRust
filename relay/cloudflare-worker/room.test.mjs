// Run from the repository root with node --test relay/cloudflare-worker/room.test.mjs
// No network. Exercise the original Durable Object handlers with in-memory sockets.
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
const src = readFileSync(new URL('./src/index.js', import.meta.url));
const { SwfRoom } = await import('data:text/javascript;base64,' + src.toString('base64'));

function setup() {
  const sockets = [];
  const room = new SwfRoom({ getWebSockets: () => sockets }, {});
  const send = (ws, msg) => room.webSocketMessage(ws, JSON.stringify(msg));
  async function join(id) {
    const ws = {
      att: { room: 'ROOM01', joined: false },
      received: [],
      serializeAttachment(a) { this.att = structuredClone(a); },
      deserializeAttachment() { return structuredClone(this.att); },
      send(msg) { this.received.push(JSON.parse(msg)); },
      close() { this.closed = true; },
    };
    sockets.push(ws);
    await send(ws, { type: 'join', peer_id: id, nick: id, protocol: 1 });
    assert.ok(ws.att.joined);
    return ws;
  }
  const hex = (ws, ...names) => send(ws, { type: 'hex', data: { active: !!names.length, names } });
  const welcome = ws => ws.received.find(m => m.type === 'welcome');
  return { room, join, hex, welcome, send };
}

test('SWF relay keeps the other player’s active Hex when Bob cleanses', async () => {
  const { join, hex, welcome } = setup();
  const a = await join('Alice'), b = await join('Bob');
  await hex(a, 'Ruin');
  await hex(b, 'Plaything');
  await hex(b);
  assert.deepEqual(welcome(await join('Carol')).snapshot.hex?.names ?? [], ['Ruin']);
});

test('SWF relay drops the departed player’s Hex', async () => {
  const { room, join, hex, welcome } = setup();
  await join('Alice');
  const b = await join('Bob');
  await hex(b, 'Plaything');
  await room.webSocketClose(b);
  assert.deepEqual(welcome(await join('Carol')).snapshot.hex?.names ?? [], []);
});

test('SWF relay keeps one host on quick reconnect with an existing guest', async () => {
  const { room, join } = setup();
  const a = await join('Alice');
  await join('Bob');
  assert.equal(room._membersList().filter(m => m.is_host).length, 1);
  await join('Alice');
  await room.webSocketClose(a);
  assert.equal(room._membersList().length, 2);
  assert.equal(room._membersList().filter(m => m.is_host).length, 1);
});

test('late join includes owners even for a shared Hex, host reset clears the snapshot', async () => {
  const { join, hex, welcome, send } = setup();
  const a = await join('Alice'), b = await join('Bob');
  await hex(a, 'Ruin');
  await hex(b, 'Ruin');
  const snapshot = welcome(await join('Carol')).snapshot;
  assert.deepEqual(snapshot.hex_by_peer, [['Alice', ['Ruin']], ['Bob', ['Ruin']]]);
  assert.deepEqual(snapshot.hex.names, ['Ruin']);
  await send(a, { type: 'clear_snapshot' });
  const clean = welcome(await join('Dave')).snapshot;
  assert.deepEqual(clean.hex_by_peer, []);
  assert.equal(clean.hex, null);
});

test('reconnect clears stale hex and sync_req returns snapshot + notifies peers', async () => {
  const { join, hex, send } = setup();
  const a = await join('Alice');
  const b = await join('Bob');
  await hex(b, 'Ruin');
  const b2 = await join('Bob');
  assert.ok(a.received.some(m => m.type === 'hex' && m.peer_id === 'Bob' && m.data.active === false));
  await hex(a, 'Plaything');
  b2.received.length = 0;
  a.received.length = 0;
  await send(b2, { type: 'sync_req', peer_id: 'Bob' });
  const snapMsg = b2.received.find(m => m.type === 'snapshot');
  assert.ok(snapMsg && snapMsg.snapshot.hex?.names.includes('Plaything'));
  assert.ok(a.received.some(m => m.type === 'sync_req' && m.peer_id === 'Bob'));
});

test('lobby_only clear_snapshot preserves live teammate state and wipes when all idle', async () => {
  const { join, hex, welcome, send } = setup();
  const a = await join('Alice');
  const b = await join('Bob');
  await send(a, { type: 'map', data: { name_en: 'Coal Tower' } });
  await hex(a, 'Ruin');
  await hex(b, 'Plaything');
  await send(a, { type: 'clear_snapshot', lobby_only: true });
  const c = await join('Carol');
  const snap = welcome(c).snapshot;
  assert.equal(snap.map?.name_en, 'Coal Tower');
  assert.deepEqual(snap.hex_by_peer, [['Bob', ['Plaything']]]);
  await send(c, { type: 'clear_snapshot', lobby_only: true });
  await send(b, { type: 'clear_snapshot', lobby_only: true });
  const clean = welcome(await join('Dave')).snapshot;
  assert.equal(clean.map, null);
  assert.deepEqual(clean.hex_by_peer, []);
});

test('R01: lobby_only preserves Map and Perks while a surviving teammate has no Hex or Chase, and wipes once all peers leave match', async () => {
  const { join, welcome, send } = setup();
  const a = await join('Alice');
  const b = await join('Bob');
  await send(a, { type: 'map', data: { name_en: 'Coal Tower' } });
  await send(a, { type: 'perks', data: { rows: [{ perk_ids: ['lithe', null, null, null] }] } });
  // Host Alice dies early and enters Lobby while Bob is still in-match with NO Hex and NO Chase.
  await send(a, { type: 'clear_snapshot', lobby_only: true });
  const c = await join('Carol');
  await send(c, { type: 'caps', can_scan_map: false, can_scan_hex: false, in_match: false });
  assert.equal(welcome(c).snapshot.map?.name_en, 'Coal Tower');
  assert.equal(welcome(c).snapshot.perks?.rows?.length, 1);
  // Once Bob also transitions to Lobby (`in_match: false`), the shared snapshot wipes cleanly.
  await send(b, { type: 'caps', can_scan_map: true, can_scan_hex: false, in_match: false });
  const d = await join('Dave');
  assert.equal(welcome(d).snapshot.map, null);
  assert.equal(welcome(d).snapshot.perks, null);
});

test('R13: duplicate reconnect with dead host socket during stale-hex broadcast does not resurrect dead host in members broadcast', async () => {
  const { room, join, hex } = setup();
  const a = await join('Alice');
  const b = await join('Bob');
  const c = await join('Carol');
  await hex(b, 'Ruin');
  // Host Alice's socket dies right before Bob reconnects.
  a.send = () => { throw new Error('broken pipe'); };
  c.received.length = 0;
  await join('Bob');
  const lastMembers = [...c.received].reverse().find(m => m.type === 'members');
  assert.ok(lastMembers);
  assert.equal(lastMembers.members.some(m => m.peer_id === 'Alice'), false);
  assert.equal(lastMembers.members.filter(m => m.is_host).length, 1);
});

test('R01/R15/N04: final active disconnect wipes snapshot, storage recovers after hibernation & failed read, and invalid payloads are rejected', async () => {
  const store = new Map();
  let failGetOnce = true;
  const sockets = [];
  const ctx = {
    getWebSockets: () => sockets,
    storage: {
      async get(k) {
        if (failGetOnce) { failGetOnce = false; throw new Error('transient storage error'); }
        return store.get(k);
      },
      async put(k, v) { store.set(k, structuredClone(v)); },
      async delete(k) { store.delete(k); },
    },
  };
  const room1 = new SwfRoom(ctx, {});
  const mkWs = () => ({
    att: { room: 'ROOM01', joined: false },
    received: [],
    serializeAttachment(a) { this.att = structuredClone(a); },
    deserializeAttachment() { return structuredClone(this.att); },
    send(msg) { this.received.push(JSON.parse(msg)); },
    close() { this.closed = true; },
  });
  const a = mkWs(), b = mkWs();
  sockets.push(a, b);
  await room1.webSocketMessage(a, JSON.stringify({ type: 'join', peer_id: 'Alice', nick: 'Alice', protocol: 1 }));
  await room1.webSocketMessage(b, JSON.stringify({ type: 'join', peer_id: 'Bob', nick: 'Bob', protocol: 1 }));
  // N04: malformed map/perks payloads must be rejected and not persisted.
  await room1.webSocketMessage(a, JSON.stringify({ type: 'map', data: { name_en: 12345 } }));
  await room1.webSocketMessage(a, JSON.stringify({ type: 'perks', data: { rows: [{ perk_ids: 'bad' }] } }));
  assert.equal(room1.snapshot.map, null);
  assert.equal(room1.snapshot.perks, null);
  // Valid Map persists to DO storage (and emoji at 120-unit boundary never leaves a lone surrogate!).
  const emojiName = 'A'.repeat(119) + '🔥';
  await room1.webSocketMessage(a, JSON.stringify({ type: 'map', data: { name_en: emojiName, sent_ms: 5000 } }));
  await room1._storageChain;
  assert.equal(store.get('snapshot_map')?.name_en, 'A'.repeat(119));
  await room1.webSocketMessage(a, JSON.stringify({ type: 'map', data: { name_en: 'Coal Tower', sent_ms: 5001 } }));
  await room1._storageChain;
  assert.equal(store.get('snapshot_map')?.name_en, 'Coal Tower');
  // Simulate DO hibernation reconstruction with first storage.get throwing (R15 retry!).
  failGetOnce = true;
  const room2 = new SwfRoom(ctx, {});
  await room2.webSocketMessage(a, JSON.stringify({ type: 'clear_snapshot', lobby_only: true }));
  // First read failed so _loadedMap stays false; next message loads persisted Coal Tower cleanly!
  const c = mkWs();
  sockets.push(c);
  await room2.webSocketMessage(c, JSON.stringify({ type: 'join', peer_id: 'Carol', nick: 'Carol', protocol: 1, in_match: false }));
  assert.equal(c.received.find(m => m.type === 'welcome')?.snapshot?.map?.name_en, 'Coal Tower');
  // Cold-start post-hibernation final active disconnect deletes durable storage even before any message!
  const room3 = new SwfRoom(ctx, {});
  await room3.webSocketClose(b);
  await room3._storageChain;
  assert.equal(store.has('snapshot_map'), false);
  assert.equal(room3.snapshot.map, null);

  // NEW-01/NEW-04: Match 2 Map with from_intro=true atomically clears stale Match 1 Perks & Hex!
  const d = mkWs();
  sockets.push(d);
  await room3.webSocketMessage(d, JSON.stringify({ type: 'join', peer_id: 'Dave', nick: 'Dave', protocol: 1, in_match: true }));
  await room3.webSocketMessage(d, JSON.stringify({ type: 'perks', data: { rows: [{ perk_ids: ['lithe', null, null, null] }], sent_ms: 9000 } }));
  await room3.webSocketMessage(d, JSON.stringify({ type: 'map', data: { name_en: 'Nostromo Wreckage', sent_ms: 9500, from_intro: true } }));
  await room3._storageChain;
  assert.equal(room3.snapshot.map?.name_en, 'Nostromo Wreckage');
  assert.equal(room3.snapshot.perks, null);
  assert.equal(store.has('snapshot_perks'), false);

  // NEW-05: Duplicate reconnect replacing final active Dave with in_match=false wipes snapshot before Welcome!
  const d2 = mkWs();
  sockets.push(d2);
  await room3.webSocketMessage(d2, JSON.stringify({ type: 'join', peer_id: 'Dave', nick: 'Dave', protocol: 1, in_match: false }));
  assert.equal(d2.received.find(m => m.type === 'welcome')?.snapshot?.map, null);
});

test('stale remote chase expires after 45s, UTF-8 byte cap rejects oversized multibyte frames, and dead broadcast sockets close', async () => {
  const { room, join, send } = setup();
  const a = await join('Alice');
  const b = await join('Bob');
  await send(b, { type: 'chase', in_chase: true, elapsed_ms: 5000 });
  assert.equal(room._membersList().find(m => m.peer_id === 'Bob')?.in_chase, true);
  b.att.chase_updated_ms = Date.now() - 46_000;
  assert.equal(room._membersList().find(m => m.peer_id === 'Bob')?.in_chase, false);

  // Multibyte UTF-8 payload: 60k Cyrillic chars (~120KB UTF-8) > 96KB cap even though length < 96k.
  const huge = JSON.stringify({ type: 'map', data: { name_en: 'Я'.repeat(60_000) } });
  assert.ok(huge.length < 96 * 1024);
  await room.webSocketMessage(a, huge);
  assert.equal(room.snapshot.map, null);

  // Dead socket on broadcast is closed and removed from joined roster.
  b.send = () => { throw new Error('broken pipe'); };
  await send(a, { type: 'map', data: { name_en: 'Coal Tower' } });
  assert.equal(b.closed, true);
  assert.equal(room._membersList().length, 1);
});

test('pre-map Hex arriving before from_intro Map is preserved for late joiners (including across DO hibernation)', async () => {
  const { join, hex, welcome, send } = setup();
  const a = await join('Alice');
  const b = await join('Bob');
  await hex(b, 'Plaything');
  await send(a, { type: 'map', data: { name_en: 'Coal Tower', realm: 'MacMillan Estate', sent_ms: 5000, from_intro: true } });
  // Duplicate same-match intro from second peer must also preserve active Hex.
  await send(b, { type: 'map', data: { name_en: 'Coal Tower', realm: 'MacMillan Estate', sent_ms: 5500, from_intro: true } });
  const snap = welcome(await join('Carol')).snapshot;
  assert.equal(snap.map?.name_en, 'Coal Tower');
  assert.deepEqual(snap.hex_by_peer, [['Bob', ['Plaything']]]);
  assert.deepEqual(snap.hex?.names, ['Plaything']);

  // Also verify duplicate same-match intro survives DO hibernation via durable snapshot_intro_at!
  const store = new Map();
  const sockets = [];
  const ctx = {
    getWebSockets: () => sockets,
    storage: {
      async get(k) { return store.has(k) ? structuredClone(store.get(k)) : undefined; },
      async put(k, v) { store.set(k, structuredClone(v)); },
      async delete(k) { store.delete(k); },
    },
  };
  const mkWs = () => ({
    att: { room: 'HIB001', joined: false },
    received: [],
    serializeAttachment(att) { this.att = structuredClone(att); },
    deserializeAttachment() { return structuredClone(this.att); },
    send(msg) { this.received.push(JSON.parse(msg)); },
    close() { this.closed = true; },
  });
  const w1 = mkWs(), w2 = mkWs();
  sockets.push(w1, w2);
  const roomA = new SwfRoom(ctx, {});
  await roomA.webSocketMessage(w1, JSON.stringify({ type: 'join', peer_id: 'A', nick: 'Alice', protocol: 1 }));
  await roomA.webSocketMessage(w2, JSON.stringify({ type: 'join', peer_id: 'B', nick: 'Bob', protocol: 1 }));
  await roomA.webSocketMessage(w2, JSON.stringify({ type: 'hex', data: { active: true, names: ['Plaything'], sent_ms: 4000 } }));
  await roomA.webSocketMessage(w1, JSON.stringify({ type: 'map', data: { name_en: 'Coal Tower', realm: 'MacMillan Estate', sent_ms: 5000, from_intro: true } }));
  await roomA._storageChain;
  assert.ok(store.get('snapshot_intro_at') > 0);
  // Cold-start DO wakes up from hibernation, receives Bob's duplicate Coal Tower intro -> MUST preserve Plaything!
  const roomB = new SwfRoom(ctx, {});
  await roomB.webSocketMessage(w2, JSON.stringify({ type: 'map', data: { name_en: 'Coal Tower', realm: 'MacMillan Estate', sent_ms: 5500, from_intro: true } }));
  const w3 = mkWs();
  sockets.push(w3);
  await roomB.webSocketMessage(w3, JSON.stringify({ type: 'join', peer_id: 'C', nick: 'Carol', protocol: 1 }));
  const hibSnap = w3.received.find(m => m.type === 'welcome')?.snapshot;
  assert.equal(hibSnap?.map?.name_en, 'Coal Tower');
  assert.deepEqual(hibSnap?.hex_by_peer, [['B', ['Plaything']]]);
});

test('cached previous-match map clears old-gen Hex while preserving next-gen pre-map Hex on intro and new-match clear_snapshot', async () => {
  const { join, welcome, send } = setup();
  const a = await join('Alice');
  const b = await join('Bob');
  const d = await join('Dave');

  // Match 1 (match_gen=1): Map A + Dave's stale Match 1 Ruin stay cached after missed endgame.
  await send(a, { type: 'map', data: { name_en: 'Coal Tower', realm: 'MacMillan Estate', sent_ms: 1000, from_intro: true, match_gen: 1 } });
  await send(d, { type: 'hex', data: { active: true, names: ['Ruin'], sent_ms: 2000, match_gen: 1 } });
  await send(d, { type: 'perks', data: { rows: [{ perk_ids: ['lithe', null, null, null] }], sent_ms: 2100 } });

  // Match 2 starts before Map 2 OCR: Bob publishes Match 2 personal Plaything with match_gen=2.
  await send(b, { type: 'hex', data: { active: true, names: ['Plaything'], sent_ms: 4800, match_gen: 2 } });

  // Alice finishes Map 2 intro OCR (match_gen=2) -> must clear Dave's gen=1 Ruin & Match 1 Perks,
  // while keeping Bob's gen=2 Plaything for immediate late joiner Carol!
  await send(a, { type: 'map', data: { name_en: 'Nostromo Wreckage', realm: 'Dvarka Deepwood', sent_ms: 5000, from_intro: true, match_gen: 2 } });
  const snap = welcome(await join('Carol')).snapshot;
  assert.equal(snap.map?.name_en, 'Nostromo Wreckage');
  assert.equal(snap.perks, null);
  assert.deepEqual(snap.hex_by_peer, [['Bob', ['Plaything']]]);
  assert.deepEqual(snap.hex?.names, ['Plaything']);

  // Also verify host clear_snapshot with keep_hex_from_gen=3 (e.g. local intro with swf_sync_map=false)
  // wipes Match 2 Map/Perks/gen=2 Hex while preserving a fresh Match 3 gen=3 Hex!
  await send(d, { type: 'perks', data: { rows: [{ perk_ids: ['kindred', null, null, null] }], sent_ms: 6000 } });
  await send(b, { type: 'hex', data: { active: true, names: ['Devour Hope'], sent_ms: 7000, match_gen: 3 } });
  await send(a, { type: 'clear_snapshot', keep_hex_from_gen: 3 });
  const snap3 = welcome(await join('Carol')).snapshot;
  assert.equal(snap3.map, null);
  assert.equal(snap3.perks, null);
  assert.deepEqual(snap3.hex_by_peer, [['Bob', ['Devour Hope']]]);

  // And keep_map=true always clears hexes consistently with Direct/Cloud transports even if keep_hex_from_gen > 0.
  await send(a, { type: 'map', data: { name_en: 'Coal Tower', realm: 'MacMillan Estate', sent_ms: 8000, from_intro: false, match_gen: 3 } });
  await send(a, { type: 'clear_snapshot', keep_map: true, keep_hex_from_gen: 3 });
  const snap4 = welcome(await join('Carol')).snapshot;
  assert.equal(snap4.map?.name_en, 'Coal Tower');
  assert.deepEqual(snap4.hex_by_peer, []);
});

test('interactive map pins broadcast, reject invalid kinds/NaN, survive in welcome snapshot, and remove cleanly', async () => {
  const { room, join, welcome, send } = setup();
  const a = await join('Alice');
  const b = await join('Bob');

  // Invalid pin kind, non-string id, NaN coords, and already-expired age_ms must be ignored silently.
  await send(a, { type: 'map_pin', pin: { id: 'bad1', kind: 'unknown_kind', x: 0.5, y: 0.5 } });
  await send(a, { type: 'map_pin', pin: { id: 'bad2', kind: 'killer', x: Number.NaN, y: 0.5 } });
  await send(a, { type: 'map_pin', pin: { id: {}, kind: 'killer', x: 0.5, y: 0.5 } });
  await send(a, { type: 'map_pin', pin: { id: 'bad3', kind: 'killer', x: 0.5, y: 0.5, ttl_sec: 10, age_ms: 10_500 } });
  assert.equal(b.received.filter(m => m.type === 'map_pin').length, 0);

  // Valid pin with ttl_sec: null falls back to default 15s (not clamped to 5s), preserves age_ms, and clamps coords.
  await send(a, {
    type: 'map_pin',
    pin: { id: 'a-1', peer_id: 'spoof', kind: 'killer', x: 1.5, y: -0.2, ttl_sec: null, age_ms: 4000 },
  });
  const rx = b.received.find(m => m.type === 'map_pin');
  assert.ok(rx);
  assert.equal(rx.peer_id, 'Alice');
  assert.equal(rx.pin.peer_id, 'Alice');
  assert.equal(rx.pin.nick, 'Alice');
  assert.equal(rx.pin.x, 1);
  assert.equal(rx.pin.y, 0);
  assert.equal(rx.pin.kind, 'killer');
  assert.equal(rx.pin.ttl_sec, 15);
  assert.equal(rx.pin.age_ms, 4000);

  // Second player places a three_gen pin; late joiner Carol gets both pins in Welcome snapshot with preserved age_ms.
  await send(b, {
    type: 'map_pin',
    pin: { id: 'b-1', kind: 'three_gen', x: 0.42, y: 0.68, ttl_sec: 30 },
  });
  const c = await join('Carol');
  const snapPins = welcome(c).snapshot.map_pins ?? [];
  assert.equal(snapPins.length, 2);
  assert.ok(snapPins.some(p => p.id === 'a-1' && p.peer_id === 'Alice' && p.kind === 'killer' && p.age_ms >= 4000));
  assert.ok(snapPins.some(p => p.id === 'b-1' && p.peer_id === 'Bob' && p.kind === 'three_gen'));

  // Bob cannot delete Alice's pin via map_pin_remove; Alice can remove her own pin.
  await send(b, { type: 'map_pin_remove', pin_id: 'a-1' });
  assert.equal((room._welcomeSnapshot().map_pins ?? []).filter(p => p.id === 'a-1').length, 1);
  await send(a, { type: 'map_pin_remove', pin_id: 'a-1' });
  assert.equal((room._welcomeSnapshot().map_pins ?? []).filter(p => p.id === 'a-1').length, 0);
  assert.ok(b.received.some(m => m.type === 'map_pin_remove' && m.peer_id === 'Alice' && m.pin_id === 'a-1'));

  // Manual (non-intro) map identity switch clears stale pins from the previous map.
  await send(a, { type: 'map', data: { name_en: 'Coal Tower', realm: 'MacMillan Estate', sent_ms: 9000, from_intro: false } });
  assert.equal((room._welcomeSnapshot().map_pins ?? []).length, 1);
  await send(a, { type: 'map', data: { name_en: 'Midwich Elementary School', realm: 'Silent Hill', sent_ms: 9500, from_intro: false } });
  assert.equal((room._welcomeSnapshot().map_pins ?? []).length, 0);

  // Re-add a pin for Bob and verify disconnecting Bob drops it from future snapshots.
  await send(b, { type: 'map_pin', pin: { id: 'b-2', kind: 'totem', x: 0.3, y: 0.4, ttl_sec: 30 } });
  assert.equal((room._welcomeSnapshot().map_pins ?? []).length, 1);
  await room.webSocketClose(b);
  assert.equal((room._welcomeSnapshot().map_pins ?? []).length, 0);
});

test('Findings #6, #10, #12: stale gen-1 pins rejected after gen-2 intro (even across hibernation), Lobby exit broadcasts map_pin_remove, and diagram_key is preserved', async () => {
  const store = new Map();
  const sockets = [];
  const ctx = {
    getWebSockets: () => sockets,
    storage: {
      async get(k) { return store.has(k) ? structuredClone(store.get(k)) : undefined; },
      async put(k, v) { store.set(k, structuredClone(v)); },
      async delete(k) { store.delete(k); },
    },
  };
  const mkWs = () => ({
    att: { room: 'AUD01', joined: false },
    received: [],
    serializeAttachment(a) { this.att = structuredClone(a); },
    deserializeAttachment() { return structuredClone(this.att); },
    send(msg) { this.received.push(JSON.parse(msg)); },
    close() { this.closed = true; },
  });
  const a = mkWs(), b = mkWs();
  sockets.push(a, b);
  const room1 = new SwfRoom(ctx, {});
  await room1.webSocketMessage(a, JSON.stringify({ type: 'join', peer_id: 'Alice', nick: 'Alice', protocol: 1 }));
  await room1.webSocketMessage(b, JSON.stringify({ type: 'join', peer_id: 'Bob', nick: 'Bob', protocol: 1 }));

  // Match 2 intro (match_gen=2) persists _minPinGen to DO storage.
  await room1.webSocketMessage(a, JSON.stringify({
    type: 'map',
    data: { name_en: 'The Game', realm: 'Gideon Meat Plant', sent_ms: 5000, from_intro: true, match_gen: 2 },
  }));
  await room1._storageChain;
  assert.equal(store.get('snapshot_min_pin_gen'), 2);

  // Cold-start DO after hibernation must STILL reject delayed gen=1 pin and wrong-map pin!
  const room2 = new SwfRoom(ctx, {});
  b.received.length = 0;
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map_pin',
    pin: { id: 'old-gen1', kind: 'killer', x: 0.5, y: 0.5, match_gen: 1, map_id: 'gideon meat plant|the game' },
  }));
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map_pin',
    pin: { id: 'wrong-map', kind: 'killer', x: 0.5, y: 0.5, match_gen: 2, map_id: 'macmillan estate|coal tower' },
  }));
  assert.equal(b.received.filter(m => m.type === 'map_pin').length, 0);
  assert.equal((room2._welcomeSnapshot().map_pins ?? []).length, 0);

  // Valid gen=2 pin with diagram_key is broadcast and preserved in snapshot!
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map_pin',
    pin: {
      id: 'ok-gen2',
      kind: 'three_gen',
      x: 0.3,
      y: 0.7,
      match_gen: 2,
      map_id: 'gideon meat plant|the game',
      diagram_key: 'maps/hens333/gideon/the_game.webp',
    },
  }));
  const rx = b.received.find(m => m.type === 'map_pin' && m.pin.id === 'ok-gen2');
  assert.ok(rx);
  assert.equal(rx.pin.diagram_key, 'maps/hens333/gideon/the_game.webp');
  assert.equal(rx.pin.map_id, 'gideon meat plant|the game');

  // Finding #10: Alice transitions to Lobby (`caps { in_match: false }`) while staying in roster ->
  // Bob MUST immediately receive `map_pin_remove` for Alice!
  b.received.length = 0;
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'caps',
    can_scan_map: true,
    can_scan_hex: false,
    in_match: false,
  }));
  assert.ok(
    b.received.some(m => m.type === 'map_pin_remove' && m.peer_id === 'Alice' && m.pin_id === ''),
    'Worker must broadcast map_pin_remove to existing teammates when a peer exits to Lobby'
  );
  assert.equal((room2._welcomeSnapshot().map_pins ?? []).length, 0);

  // Finding #9: sync_req returns an authoritative pin snapshot even when all pins were removed (empty set).
  b.received.length = 0;
  await room2.webSocketMessage(b, JSON.stringify({ type: 'sync_req', peer_id: 'Bob' }));
  const syncSnap = b.received.find(m => m.type === 'snapshot')?.snapshot;
  assert.ok(syncSnap && syncSnap.authoritative_pins === true);
  assert.equal((syncSnap.map_pins ?? []).length, 0);

  // Permanent pins (`ttl_sec: 0`) survive past max temporary TTL (120s) until explicitly cleared!
  b.received.length = 0;
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map_pin',
    pin: {
      id: 'perm-1',
      kind: 'totem',
      x: 0.2,
      y: 0.8,
      ttl_sec: 0,
      age_ms: 180_000,
      match_gen: 2,
      map_id: 'gideon meat plant|the game',
    },
  }));
  const permRx = b.received.find(m => m.type === 'map_pin' && m.pin.id === 'perm-1');
  assert.ok(permRx && permRx.pin.ttl_sec === 0, 'permanent pin ttl_sec=0 must pass sanitization and broadcast');
  assert.equal((room2._welcomeSnapshot().map_pins ?? []).filter(p => p.id === 'perm-1' && p.ttl_sec === 0).length, 1);

  // Fractional TTLs like 0.4 or -0.1 must clamp to 5s, NEVER become permanent (0)!
  b.received.length = 0;
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map_pin',
    pin: { id: 'frac-pos', kind: 'killer', x: 0.4, y: 0.4, ttl_sec: 0.4, match_gen: 2, map_id: 'gideon meat plant|the game' },
  }));
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map_pin',
    pin: { id: 'frac-neg', kind: 'killer', x: 0.5, y: 0.5, ttl_sec: -0.1, match_gen: 2, map_id: 'gideon meat plant|the game' },
  }));
  assert.equal(b.received.find(m => m.type === 'map_pin' && m.pin.id === 'frac-pos')?.pin.ttl_sec, 5);
  assert.equal(b.received.find(m => m.type === 'map_pin' && m.pin.id === 'frac-neg')?.pin.ttl_sec, 5);

  // Switching floors of the SAME map (`The Game - Upper` -> `The Game - Lower`) preserves canonical pins!
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map',
    data: { name_en: 'The Game - Upper', realm: 'Gideon Meat Plant', sent_ms: 9100, from_intro: false },
  }));
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map',
    data: { name_en: 'The Game - Lower', realm: 'Gideon Meat Plant', sent_ms: 9200, from_intro: false },
  }));
  assert.equal((room2._welcomeSnapshot().map_pins ?? []).filter(p => p.id === 'perm-1').length, 1);

  // Realm article/variant differences (`The MacMillan Estate` vs `MacMillan Estate`) must remain compatible,
  // including duplicate cross-catalog `from_intro` broadcasts within 25s (must NOT wipe pins)!
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map',
    data: { name_en: 'Coal Tower', realm: 'The MacMillan Estate', sent_ms: 9300, from_intro: true, match_gen: 3 },
  }));
  b.received.length = 0;
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map_pin',
    pin: { id: 'realm-compat', kind: 'generator', x: 0.3, y: 0.3, ttl_sec: 0, match_gen: 3, map_id: 'macmillan estate|coal tower' },
  }));
  assert.ok(b.received.some(m => m.type === 'map_pin' && m.pin.id === 'realm-compat'));
  await room2.webSocketMessage(b, JSON.stringify({
    type: 'map',
    data: { name_en: 'Coal Tower', realm: 'MacMillan Estate', sent_ms: 9350, from_intro: true, match_gen: 3 },
  }));
  assert.equal((room2._welcomeSnapshot().map_pins ?? []).filter(p => p.id === 'realm-compat').length, 1);

  // Cross-catalog aliases: RPD East Wing == Raccoon City Police Station East Wing != RPD West Wing,
  // and KaiserAleex Disturbed Ward realm folder == Crotus Prenn Asylum.
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map',
    data: { name_en: 'Raccoon City Police Station East Wing', realm: 'Raccoon City', sent_ms: 9400, from_intro: false, match_gen: 3 },
  }));
  b.received.length = 0;
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map_pin',
    pin: { id: 'rpd-east-ok', kind: 'totem', x: 0.4, y: 0.4, ttl_sec: 0, match_gen: 3, map_id: 'raccoon city|rpd east wing' },
  }));
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map_pin',
    pin: { id: 'rpd-west-no', kind: 'totem', x: 0.5, y: 0.5, ttl_sec: 0, match_gen: 3, map_id: 'raccoon city|rpd west wing' },
  }));
  assert.ok(b.received.some(m => m.type === 'map_pin' && m.pin.id === 'rpd-east-ok'));
  assert.ok(!b.received.some(m => m.type === 'map_pin' && m.pin.id === 'rpd-west-no'));

  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map',
    data: { name_en: 'Disturbed Ward', realm: 'Crotus Prenn Asylum', sent_ms: 9500, from_intro: false, match_gen: 3 },
  }));
  b.received.length = 0;
  await room2.webSocketMessage(a, JSON.stringify({
    type: 'map_pin',
    pin: { id: 'crotus-compat', kind: 'pallet', x: 0.2, y: 0.2, ttl_sec: 0, match_gen: 3, map_id: 'disturbed ward|disturbed ward' },
  }));
  assert.ok(b.received.some(m => m.type === 'map_pin' && m.pin.id === 'crotus-compat'));

  await room2.webSocketMessage(a, JSON.stringify({ type: 'map_pin_remove', pin_id: '' }));
  assert.equal((room2._welcomeSnapshot().map_pins ?? []).length, 0);
});
