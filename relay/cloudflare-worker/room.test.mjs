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
