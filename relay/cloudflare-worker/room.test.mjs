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
