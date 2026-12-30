// Lightweight Cloudflare Worker + Durable Object WebSocket Relay for DBD Overlay Suite SWF Party.
// Uses Hibernatable WebSockets API: zero billing while idle, <10ms edge fan-out for up to 4 players per room.

const MAX_PEERS = 4;
const MAX_MSG_BYTES = 96 * 1024;
const PROTOCOL_VERSION = 1;
const CHASE_STALE_MS = 45_000;
const MAX_PINS_PER_PEER = 6;
const MAX_PINS_TOTAL = 24;
const ALLOWED_PIN_KINDS = new Set([
  "killer",
  "generator",
  "three_gen",
  "pallet",
  "totem",
  "danger",
  "going_here",
]);
const UTF8_ENCODER = new TextEncoder();

function sanitizeCode(raw) {
  const clean = (raw || "").toUpperCase().replace(/[^A-Z0-9-]/g, "");
  return clean.length >= 4 && clean.length <= 14 ? clean : null;
}

function sliceUtf8Safe(s, maxUnits) {
  // Replace any pre-existing lone UTF-16 surrogates on all runtimes, then avoid splitting pairs.
  const well =
    typeof s.toWellFormed === "function"
      ? s.toWellFormed()
      : s.replace(/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g, "\ufffd");
  if (well.length <= maxUnits) return well;
  const code = well.charCodeAt(maxUnits - 1);
  return well.slice(0, code >= 0xd800 && code <= 0xdbff ? maxUnits - 1 : maxUnits);
}

function sanitizeNick(raw) {
  const s = sliceUtf8Safe(String(raw || "").replace(/[\x00-\x1f\x7f]/g, "").trim(), 24);
  return s || "Survivor";
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/health") {
      return new Response("ok", { status: 200 });
    }
    const match = url.pathname.match(/^\/ws\/([A-Za-z0-9-]{4,14})$/);
    if (!match) {
      return new Response("DBD Overlay Suite SWF Relay. Connect via /ws/<ROOM_CODE>", {
        status: 404,
      });
    }
    if ((request.headers.get("Upgrade") || "").toLowerCase() !== "websocket") {
      return new Response("Expected WebSocket Upgrade", { status: 426 });
    }
    const roomCode = sanitizeCode(match[1]);
    if (!roomCode) {
      return new Response("Invalid room code", { status: 400 });
    }
    const id = env.SWF_ROOMS.idFromName(roomCode);
    const stub = env.SWF_ROOMS.get(id);
    const fwd = new Request(`https://swf-room.internal/ws/${roomCode}`, request);
    return stub.fetch(fwd);
  },
};

function sanitizeMapData(raw) {
  if (!raw || typeof raw !== "object" || typeof raw.name_en !== "string" || !raw.name_en.trim()) {
    return null;
  }
  const str = (v, max) => (typeof v === "string" ? sliceUtf8Safe(v, max) : "");
  const sent_ms =
    Number.isSafeInteger(raw.sent_ms) && raw.sent_ms >= 0 ? raw.sent_ms : 0;
  const match_gen =
    Number.isSafeInteger(raw.match_gen) && raw.match_gen >= 0 ? raw.match_gen : 0;
  return {
    name_en: sliceUtf8Safe(raw.name_en, 120),
    name_ru: str(raw.name_ru, 120),
    realm: str(raw.realm, 120),
    file_path: str(raw.file_path, 260),
    unavailable_name:
      typeof raw.unavailable_name === "string" ? sliceUtf8Safe(raw.unavailable_name, 120) : null,
    sent_ms,
    from_intro: raw.from_intro === true,
    match_gen,
  };
}

function stripMapVariantSuffix(s) {
  let t = String(s || "").trim();
  const dash = t.indexOf(" - ");
  if (dash >= 0) t = t.slice(0, dash).trim();
  const paren = t.indexOf("(");
  if (paren >= 0) t = t.slice(0, paren).trim();
  let stripped = true;
  while (stripped) {
    stripped = false;
    for (const suf of [" III", " II", " IV", " V", " I", " 1", " 2", " 3", " EU", " NA"]) {
      if (t.endsWith(suf)) {
        t = t.slice(0, -suf.length).trim();
        stripped = true;
        break;
      }
    }
  }
  return t;
}

function normMapToken(s) {
  return String(s || "")
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .replace(/['\u2019]/g, "")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();
}

function normRealmToken(s) {
  const tok = normMapToken(stripMapVariantSuffix(s));
  const trimmed = tok.startsWith("the ") ? tok.slice(4) : tok;
  if (trimmed === "disturbed ward") return "crotus prenn asylum";
  if (trimmed === "lery s memorial institute") return "lerys memorial institute";
  return trimmed;
}

const MAP_NAME_ALIASES = {
  "rancid abbatoir": "rancid abattoir",
  "father cambells chapel": "father campbells chapel",
  "father campbell s chapel": "father campbells chapel",
  "father cambell s chapel": "father campbells chapel",
  "undrground complex": "underground complex",
  "badham preeschool": "badham preschool",
  "midwich": "midwich elementary school",
  "lake mine": "ormond lake mine",
  "rpd east wing": "raccoon city police station east wing",
  "raccoon city east": "raccoon city police station east wing",
  "rpd west wing": "raccoon city police station west wing",
  "raccoon city west": "raccoon city police station west wing",
  "trickster s delusion": "tricksters delusion",
  "azarov s resting place": "azarovs resting place",
  "mother s dwelling": "mothers dwelling",
  "freddy fazbear s pizza": "freddy fazbears pizza",
};

function normMapNameToken(s, realmNorm = "") {
  const tok = normMapToken(stripMapVariantSuffix(s));
  const trimmed = tok.startsWith("the ") ? tok.slice(4) : tok;
  const aliased = MAP_NAME_ALIASES[trimmed] || trimmed;
  if (aliased === "gideon meat plant" && (!realmNorm || realmNorm === "gideon meat plant")) {
    return "game";
  }
  if (aliased === "crotus prenn asylum" && (!realmNorm || realmNorm === "crotus prenn asylum")) {
    return "disturbed ward";
  }
  return aliased;
}

function mapIdFromWire(m) {
  if (!m || typeof m !== "object") return "";
  const r = normRealmToken(m.realm);
  const n = normMapNameToken(m.name_en, r);
  return r || n ? `${r}|${n}` : "";
}

function pinMapIdsCompatible(a, b) {
  const sa = String(a || "").trim();
  const sb = String(b || "").trim();
  if (!sa || !sb) return true;
  const splitNorm = (id) => {
    const idx = id.indexOf("|");
    const rawR = idx >= 0 ? id.slice(0, idx) : "";
    const rawN = idx >= 0 ? id.slice(idx + 1) : id;
    const r = normRealmToken(rawR);
    return [r, normMapNameToken(rawN, r)];
  };
  const [ra, na] = splitNorm(sa);
  const [rb, nb] = splitNorm(sb);
  if (na && nb) {
    const namesMatch =
      na === nb ||
      (na === "raccoon city police station" && nb.startsWith("raccoon city police station ")) ||
      (nb === "raccoon city police station" && na.startsWith("raccoon city police station "));
    if (!namesMatch) return false;
    return !ra || !rb || ra === rb || ra.startsWith(rb) || rb.startsWith(ra);
  }
  return ra === rb && na === nb;
}

function sanitizeMapPin(raw, peerId, nick) {
  if (!raw || typeof raw !== "object") return null;
  if (typeof raw.kind !== "string" || !ALLOWED_PIN_KINDS.has(raw.kind)) return null;
  if (typeof raw.x !== "number" || typeof raw.y !== "number") return null;
  if (!Number.isFinite(raw.x) || !Number.isFinite(raw.y)) return null;
  if (typeof raw.id !== "string") return null;
  const x = raw.x;
  const y = raw.y;
  const id = sliceUtf8Safe(raw.id.replace(/[\x00-\x1f\x7f]/g, "").trim(), 48);
  if (!id) return null;
  const ttlRaw =
    typeof raw.ttl_sec === "number" && Number.isFinite(raw.ttl_sec)
      ? Math.round(raw.ttl_sec)
      : 15;
  const ttl_sec = raw.ttl_sec === 0 ? 0 : Math.min(120, Math.max(5, ttlRaw));
  const age_ms =
    typeof raw.age_ms === "number" && Number.isFinite(raw.age_ms) && raw.age_ms >= 0
      ? Math.min(0xffffffff, Math.round(raw.age_ms))
      : 0;
  if (ttl_sec > 0 && age_ms >= ttl_sec * 1000) return null;
  const sent_ms =
    Number.isSafeInteger(raw.sent_ms) && raw.sent_ms >= 0 ? raw.sent_ms : 0;
  const match_gen =
    Number.isSafeInteger(raw.match_gen) && raw.match_gen >= 0 ? raw.match_gen : 0;
  const map_id =
    typeof raw.map_id === "string"
      ? sliceUtf8Safe(raw.map_id.replace(/[\x00-\x1f\x7f]/g, "").trim(), 160).toLowerCase()
      : "";
  const diagram_key =
    typeof raw.diagram_key === "string"
      ? sliceUtf8Safe(raw.diagram_key.replace(/[\x00-\x1f\x7f]/g, "").trim(), 260).toLowerCase()
      : "";
  const out = {
    id,
    peer_id: peerId,
    nick,
    kind: raw.kind,
    x: Math.min(1, Math.max(0, x)),
    y: Math.min(1, Math.max(0, y)),
    ttl_sec,
    age_ms,
    sent_ms,
    match_gen,
  };
  if (map_id) out.map_id = map_id;
  if (diagram_key) out.diagram_key = diagram_key;
  return out;
}

function prunePinsList(list, now) {
  if (!Array.isArray(list) || list.length === 0) return [];
  return list.filter((entry) => {
    if (!entry || !entry.pin) return false;
    if (Number(entry.pin.ttl_sec) === 0) return true;
    const ttlMs = Math.min(120, Math.max(5, Number(entry.pin.ttl_sec || 15))) * 1000;
    const age = Math.max(0, now - Number(entry.received_ms || now));
    return age < ttlMs;
  });
}

function sanitizePerksData(raw) {
  if (!raw || typeof raw !== "object" || !Array.isArray(raw.rows)) {
    return null;
  }
  const rows = [];
  for (const r of raw.rows.slice(0, 4)) {
    if (!r || typeof r !== "object" || !Array.isArray(r.perk_ids) || r.perk_ids.length !== 4) {
      return null;
    }
    const perk_ids = [];
    for (const pid of r.perk_ids) {
      if (pid === null || pid === undefined) {
        perk_ids.push(null);
      } else if (typeof pid === "string") {
        perk_ids.push(sliceUtf8Safe(pid, 80));
      } else {
        return null;
      }
    }
    const perk_bgs = [];
    if (Array.isArray(r.perk_bgs) && r.perk_bgs.length === 4) {
      for (const rgb of r.perk_bgs) {
        if (
          Array.isArray(rgb) &&
          rgb.length === 3 &&
          rgb.every((c) => Number.isInteger(c) && c >= 0 && c <= 255)
        ) {
          perk_bgs.push([rgb[0], rgb[1], rgb[2]]);
        } else {
          perk_bgs.push([0, 0, 0]);
        }
      }
    } else {
      for (let i = 0; i < 4; i++) perk_bgs.push([0, 0, 0]);
    }
    const tab_names = Array.isArray(r.tab_names)
      ? r.tab_names
          .filter((n) => typeof n === "string")
          .slice(0, 8)
          .map((n) => sliceUtf8Safe(n, 48))
      : [];
    rows.push({
      portrait_q: typeof r.portrait_q === "string" ? sliceUtf8Safe(r.portrait_q, 2048) : null,
      perk_ids,
      perk_bgs,
      tab_names,
      is_obsession: r.is_obsession === true,
    });
  }
  const sent_ms =
    Number.isSafeInteger(raw.sent_ms) && raw.sent_ms >= 0 ? raw.sent_ms : 0;
  return { rows, sent_ms };
}

export class SwfRoom {
  constructor(ctx, env) {
    this.ctx = ctx;
    this.env = env;
    this.snapshot = { map: null, hex: null, perks: null };
    this._lastIntroAt = 0;
    this._minPinGen = 0;
    const hasStorage = !!ctx?.storage;
    this._loadedMap = !hasStorage;
    this._loadedPerks = !hasStorage;
    this._loadedIntroAt = !hasStorage;
    this._loadedMinPinGen = !hasStorage;
    this._mapPersistSeq = 0;
    this._mapPersistDirty = false;
    this._perksPersistSeq = 0;
    this._perksPersistDirty = false;
    this._introPersistSeq = 0;
    this._introPersistDirty = false;
    this._minPinGenPersistSeq = 0;
    this._minPinGenPersistDirty = false;
    this._storageChain = Promise.resolve();
  }

  async _ensureSnapshotLoaded() {
    if (!this.ctx?.storage) return;
    if (!this._loadedMap) {
      try {
        const savedMap = await this.ctx.storage.get("snapshot_map");
        this._loadedMap = true;
        if (!this._mapPersistDirty) {
          this.snapshot.map = sanitizeMapData(savedMap);
        }
      } catch (_) {}
    }
    if (!this._loadedPerks) {
      try {
        const savedPerks = await this.ctx.storage.get("snapshot_perks");
        this._loadedPerks = true;
        if (!this._perksPersistDirty) {
          this.snapshot.perks = sanitizePerksData(savedPerks);
        }
      } catch (_) {}
    }
    if (!this._loadedIntroAt) {
      try {
        const savedIntro = await this.ctx.storage.get("snapshot_intro_at");
        this._loadedIntroAt = true;
        if (!this._introPersistDirty) {
          this._lastIntroAt =
            Number.isSafeInteger(savedIntro) && savedIntro > 0 ? savedIntro : 0;
        }
      } catch (_) {}
    }
    if (!this._loadedMinPinGen) {
      try {
        const savedMinGen = await this.ctx.storage.get("snapshot_min_pin_gen");
        this._loadedMinPinGen = true;
        if (!this._minPinGenPersistDirty) {
          this._minPinGen =
            Number.isSafeInteger(savedMinGen) && savedMinGen > 0 ? savedMinGen : 0;
        }
      } catch (_) {}
    }
    if (this._mapPersistDirty) this._persistField("map");
    if (this._perksPersistDirty) this._persistField("perks");
    if (this._introPersistDirty) this._persistField("intro");
    if (this._minPinGenPersistDirty) this._persistField("min_pin_gen");
  }

  _persistField(field) {
    if (!this.ctx?.storage) return;
    const isMap = field === "map";
    const isIntro = field === "intro";
    const isMinPinGen = field === "min_pin_gen";
    const key = isMap
      ? "snapshot_map"
      : isIntro
        ? "snapshot_intro_at"
        : isMinPinGen
          ? "snapshot_min_pin_gen"
          : "snapshot_perks";
    const value = isMap
      ? this.snapshot.map
      : isIntro
        ? this._lastIntroAt > 0
          ? this._lastIntroAt
          : null
        : isMinPinGen
          ? this._minPinGen > 0
            ? this._minPinGen
            : null
          : this.snapshot.perks;
    const seq = isMap
      ? ++this._mapPersistSeq
      : isIntro
        ? ++this._introPersistSeq
        : isMinPinGen
          ? ++this._minPinGenPersistSeq
          : ++this._perksPersistSeq;
    if (isMap) {
      this._mapPersistDirty = true;
    } else if (isIntro) {
      this._introPersistDirty = true;
    } else if (isMinPinGen) {
      this._minPinGenPersistDirty = true;
    } else {
      this._perksPersistDirty = true;
    }
    // Serialize storage ops in-order and only clear dirty when the LATEST seq succeeds!
    this._storageChain = this._storageChain
      .catch(() => {})
      .then(() => (value ? this.ctx.storage.put(key, value) : this.ctx.storage.delete(key)))
      .then(() => {
        if (isMap && this._mapPersistSeq === seq) this._mapPersistDirty = false;
        if (isIntro && this._introPersistSeq === seq) this._introPersistDirty = false;
        if (isMinPinGen && this._minPinGenPersistSeq === seq) this._minPinGenPersistDirty = false;
        if (!isMap && !isIntro && !isMinPinGen && this._perksPersistSeq === seq)
          this._perksPersistDirty = false;
      })
      .catch(() => {});
  }

  _clearSnapshotAll() {
    this.snapshot = { map: null, hex: null, perks: null };
    this._lastIntroAt = 0;
    this._minPinGen = 0;
    this._loadedMap = true;
    this._loadedPerks = true;
    this._loadedIntroAt = true;
    this._loadedMinPinGen = true;
    for (const entry of this._joinedSockets()) {
      if (Array.isArray(entry.att.pins) && entry.att.pins.length > 0) {
        entry.att.pins = [];
        entry.ws.serializeAttachment(entry.att);
      }
    }
    this._persistField("map");
    this._persistField("perks");
    this._persistField("intro");
    this._persistField("min_pin_gen");
  }

  _clearSnapshotIfAllIdle() {
    const now = Date.now();
    const anyActive = this._joinedSockets().some(({ att }) => {
      const chaseActive =
        !!att.in_chase &&
        Math.max(0, now - Number(att.chase_updated_ms || 0)) < CHASE_STALE_MS;
      return att.in_match !== false || !!att.hex?.active || chaseActive;
    });
    if (!anyActive) {
      // Unconditionally clear & delete durable storage even after cold-start hibernation!
      this._clearSnapshotAll();
    }
  }

  async fetch(request) {
    const url = new URL(request.url);
    const roomCode = sanitizeCode(url.pathname.split("/").pop()) || "ROOM";
    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);

    this.ctx.acceptWebSocket(server);
    server.serializeAttachment({
      room: roomCode,
      joined: false,
      peer_id: "",
      nick: "",
      is_host: false,
      pins: [],
      in_chase: false,
      chase_elapsed_ms: 0,
      chase_updated_ms: 0,
      last_chase_sec: null,
      can_scan_map: true,
      can_scan_hex: true,
      in_match: true,
    });

    return new Response(null, { status: 101, webSocket: client });
  }

  _joinedSockets() {
    const out = [];
    for (const ws of this.ctx.getWebSockets()) {
      const att = ws.deserializeAttachment();
      if (att && att.joined) {
        out.push({ ws, att });
      }
    }
    return out;
  }

  // Store Hex and Map Pins on socket attachments so ownership survives hibernation and
  // a leave automatically removes exactly one contribution.
  _welcomeSnapshot() {
    const now = Date.now();
    const hex_by_peer = [];
    const hex_gen_by_peer = [];
    const map_pins = [];
    const merged = new Set();
    let sent_ms = 0;
    for (const { att } of this._joinedSockets()) {
      if (Array.isArray(att.pins) && att.pins.length > 0) {
        for (const entry of prunePinsList(att.pins, now)) {
          if (map_pins.length >= MAX_PINS_TOTAL) break;
          const age_ms = Math.min(0xffffffff, Math.max(0, now - Number(entry.received_ms || now)));
          map_pins.push({ ...entry.pin, age_ms });
        }
      }
      if (!att.hex?.active) continue;
      hex_by_peer.push([att.peer_id, att.hex.names]);
      if (att.hex.match_gen > 0) {
        hex_gen_by_peer.push([att.peer_id, att.hex.match_gen]);
      }
      for (const name of att.hex.names) {
        if (merged.size < 8) merged.add(name);
      }
      sent_ms = Math.max(sent_ms, att.hex.sent_ms);
    }
    const hex = hex_by_peer.length ? { active: true, names: [...merged], sent_ms } : null;
    const out = { ...this.snapshot, hex, hex_by_peer, hex_gen_by_peer };
    if (map_pins.length > 0) {
      out.map_pins = map_pins;
    }
    return out;
  }

  _membersList() {
    const now = Date.now();
    return this._joinedSockets().map(({ att }) => {
      const baseMs = Number(att.chase_elapsed_ms || 0);
      const updatedMs = Number(att.chase_updated_ms || now);
      const elapsedSinceUpdate = Math.max(0, now - updatedMs);
      const activeChase = !!att.in_chase && elapsedSinceUpdate < CHASE_STALE_MS;
      const liveMs = activeChase ? baseMs + elapsedSinceUpdate : 0;
      return {
        peer_id: att.peer_id,
        nick: att.nick,
        is_host: !!att.is_host,
        in_chase: activeChase,
        chase_elapsed_ms: liveMs,
        last_chase_sec: att.last_chase_sec ?? null,
        can_scan_map: att.can_scan_map !== false,
        can_scan_hex: att.can_scan_hex !== false,
        in_match: att.in_match !== false,
      };
    });
  }

  _send(ws, obj) {
    try {
      ws.send(JSON.stringify(obj));
    } catch (_) {
      try {
        ws.close(1011, "send error");
      } catch (_) {}
    }
  }

  _broadcast(obj, excludeWs = null) {
    const raw = JSON.stringify(obj);
    let droppedAny = false;
    let droppedHost = false;
    for (const { ws, att } of this._joinedSockets()) {
      if (ws === excludeWs) continue;
      try {
        ws.send(raw);
      } catch (_) {
        droppedAny = true;
        if (att.is_host) droppedHost = true;
        att.joined = false;
        att.is_host = false;
        ws.serializeAttachment(att);
        try {
          ws.close(1011, "send error");
        } catch (_) {}
      }
    }
    if (droppedAny) {
      const remaining = this._joinedSockets();
      if (remaining.length === 0) {
        this._clearSnapshotAll();
      } else {
        this._clearSnapshotIfAllIdle();
        if (droppedHost && !remaining.some((e) => e.att.is_host)) {
          remaining[0].att.is_host = true;
          remaining[0].ws.serializeAttachment(remaining[0].att);
        }
        this._broadcast({ type: "members", members: this._membersList() });
      }
    }
  }

  async webSocketMessage(ws, message) {
    if (
      typeof message !== "string" ||
      message.length > MAX_MSG_BYTES ||
      UTF8_ENCODER.encode(message).byteLength > MAX_MSG_BYTES
    ) {
      return;
    }
    let msg;
    try {
      msg = JSON.parse(message);
    } catch (_) {
      return;
    }
    if (!msg || typeof msg.type !== "string") {
      return;
    }

    const att = ws.deserializeAttachment() || { room: "ROOM", joined: false };

    if (msg.type === "ping") {
      this._send(ws, { type: "pong", ts_ms: Number(msg.ts_ms || 0) });
      return;
    }

    await this._ensureSnapshotLoaded();

    if (msg.type === "join") {
      if (Number(msg.protocol || 1) !== PROTOCOL_VERSION) {
        this._send(ws, {
          type: "error",
          code: "version_mismatch",
          message: "Incompatible SWF protocol version — please update the overlay",
        });
        ws.close(1008, "version_mismatch");
        return;
      }
      const peerId = sliceUtf8Safe(String(msg.peer_id || ""), 32);
      const nick = sanitizeNick(msg.nick);
      if (!peerId) return;

      // Replace duplicate peer_id on quick reconnect (mark old socket unjoined first so
      // `this._joinedSockets()` immediately excludes it before checking `MAX_PEERS`!).
      // Clear stale previous Hex on reconnect so a Hex cleansed while offline never stays stuck
      // (still-active Hexes re-publish immediately on Welcome via client `conn_gen`).
      let previous = att.joined && att.peer_id === peerId ? att : null;
      for (const existing of this._joinedSockets()) {
        if (existing.ws !== ws && existing.att.peer_id === peerId) {
          previous = existing.att;
          existing.att.joined = false;
          existing.ws.serializeAttachment(existing.att);
          try {
            existing.ws.close(1000, "replaced");
          } catch (_) {}
        }
      }
      const current = this._joinedSockets().filter((e) => e.ws !== ws);
      if (current.length >= MAX_PEERS) {
        this._send(ws, {
          type: "error",
          code: "room_full",
          message: "Room is full (maximum 4 players)",
        });
        ws.close(1008, "room_full");
        return;
      }
      // Reset cached room snapshot if this is the first player entering an empty room.
      if (current.length === 0) {
        this._clearSnapshotAll();
      }
      const hadStaleHex = current.length > 0 && !!previous?.hex?.active;
      const hadStalePins =
        current.length > 0 && Array.isArray(previous?.pins) && previous.pins.length > 0;
      const nextAtt = {
        room: att.room,
        joined: true,
        peer_id: peerId,
        nick,
        is_host: !current.some((e) => e.att.is_host),
        hex: null,
        pins: [],
        in_chase: false,
        chase_elapsed_ms: 0,
        chase_updated_ms: Date.now(),
        last_chase_sec: null,
        can_scan_map: msg.can_scan_map !== false,
        can_scan_hex: msg.can_scan_hex !== false,
        in_match: msg.in_match !== false,
      };
      ws.serializeAttachment(nextAtt);
      if (previous) {
        // Reevaluate idle cleanup if a duplicate reconnect replaced the final active peer with
        // an idle Lobby peer while all remaining peers are already in Lobby!
        this._clearSnapshotIfAllIdle();
      }
      this._send(ws, {
        type: "welcome",
        room: nextAtt.room,
        members: this._membersList(),
        snapshot: this._welcomeSnapshot(),
      });
      if (hadStaleHex) {
        this._broadcast(
          {
            type: "hex",
            peer_id: peerId,
            data: { active: false, names: [], sent_ms: Date.now() },
          },
          ws
        );
      }
      if (hadStalePins) {
        this._broadcast(
          {
            type: "map_pin_remove",
            peer_id: peerId,
            pin_id: "",
          },
          ws
        );
      }
      // Recompute roster AFTER any `_broadcast` above so dead-socket evictions cannot regress!
      this._broadcast({ type: "members", members: this._membersList() }, ws);
      return;
    }

    if (!att.joined) return;

    if (msg.type === "map" && msg.data && typeof msg.data === "object") {
      const cleanMap = sanitizeMapData(msg.data);
      if (!cleanMap) return;
      const prevMapBefore = this.snapshot.map;
      const prevMapId = mapIdFromWire(prevMapBefore);
      const nextMapId = mapIdFromWire(cleanMap);
      const mapIdentityChanged =
        !!prevMapBefore &&
        (prevMapId && nextMapId
          ? !pinMapIdsCompatible(prevMapId, nextMapId)
          : prevMapBefore.name_en.toLowerCase() !== cleanMap.name_en.toLowerCase() ||
            (prevMapBefore.realm || "").toLowerCase() !== (cleanMap.realm || "").toLowerCase());
      if (mapIdentityChanged && !cleanMap.from_intro) {
        for (const entry of this._joinedSockets()) {
          if (Array.isArray(entry.att.pins) && entry.att.pins.length > 0) {
            entry.att.pins = [];
            entry.ws.serializeAttachment(entry.att);
          }
        }
      }
      if (cleanMap.from_intro) {
        const prevMap = this.snapshot.map;
        const sameRecentIntro =
          !!prevMap &&
          prevMap.from_intro === true &&
          (prevMapId && nextMapId
            ? pinMapIdsCompatible(prevMapId, nextMapId)
            : prevMap.name_en.toLowerCase() === cleanMap.name_en.toLowerCase() &&
              (prevMap.realm || "").toLowerCase() === (cleanMap.realm || "").toLowerCase()) &&
          Date.now() - (this._lastIntroAt || 0) < 25_000;
        if (!sameRecentIntro) {
          // Atomically clear stale previous-match Perks BEFORE installing the new Map.
          // Preserve pre-map Hexes that belong to this match (`prevMap == null`, OR
          // `entry.match_gen >= cleanMap.match_gen` when a previous match's map stayed cached).
          if (prevMap) {
            const minGen = cleanMap.match_gen || 0;
            for (const entry of this._joinedSockets()) {
              let changedAtt = false;
              if (entry.att.hex) {
                const keep = minGen > 0 && (entry.att.hex.match_gen || 0) >= minGen;
                if (!keep) {
                  entry.att.hex = null;
                  changedAtt = true;
                }
              }
              if (Array.isArray(entry.att.pins) && entry.att.pins.length > 0) {
                entry.att.pins = [];
                changedAtt = true;
              }
              if (changedAtt) {
                entry.ws.serializeAttachment(entry.att);
              }
            }
            this.snapshot.hex = null;
          } else {
            for (const entry of this._joinedSockets()) {
              if (Array.isArray(entry.att.pins) && entry.att.pins.length > 0) {
                entry.att.pins = [];
                entry.ws.serializeAttachment(entry.att);
              }
            }
          }
          this.snapshot.perks = null;
          this._loadedPerks = true;
          this._persistField("perks");
          this._lastIntroAt = Date.now();
          this._loadedIntroAt = true;
          this._persistField("intro");
          if (cleanMap.match_gen > 0) {
            this._minPinGen = Math.max(this._minPinGen || 0, cleanMap.match_gen);
            this._loadedMinPinGen = true;
            this._persistField("min_pin_gen");
          }
        }
      }
      this.snapshot.map = cleanMap;
      this._loadedMap = true;
      this._persistField("map");
      this._broadcast({ type: "map", peer_id: att.peer_id, data: cleanMap }, ws);
    } else if (msg.type === "hex" && msg.data && typeof msg.data === "object") {
      const names = Array.isArray(msg.data.names)
        ? msg.data.names
            .filter((n) => typeof n === "string")
            .slice(0, 8)
            .map((n) => sliceUtf8Safe(n, 80))
        : [];
      const data = {
        active: !!msg.data.active,
        names,
        sent_ms: Number.isSafeInteger(msg.data.sent_ms) && msg.data.sent_ms >= 0 ? msg.data.sent_ms : 0,
        match_gen:
          Number.isSafeInteger(msg.data.match_gen) && msg.data.match_gen >= 0
            ? msg.data.match_gen
            : 0,
      };
      att.hex = data.active ? data : null;
      ws.serializeAttachment(att);
      this._broadcast({ type: "hex", peer_id: att.peer_id, data }, ws);
    } else if (msg.type === "perks" && msg.data && typeof msg.data === "object") {
      const cleanPerks = sanitizePerksData(msg.data);
      if (!cleanPerks) return;
      this.snapshot.perks = cleanPerks;
      this._loadedPerks = true;
      this._persistField("perks");
      this._broadcast({ type: "perks", peer_id: att.peer_id, data: cleanPerks }, ws);
    } else if (msg.type === "sync_req") {
      const snap = this._welcomeSnapshot();
      this._send(ws, {
        type: "snapshot",
        peer_id: "relay",
        target_peer_id: att.peer_id,
        snapshot: { ...snap, authoritative_pins: true },
      });
      this._broadcast({ type: "sync_req", peer_id: att.peer_id }, ws);
    } else if (msg.type === "map_pin" && msg.pin && typeof msg.pin === "object") {
      const cleanPin = sanitizeMapPin(msg.pin, att.peer_id, att.nick);
      if (!cleanPin) return;
      // Reject stale previous-match pins (older match_gen or mismatched map_id) before caching/broadcast.
      const minGen = this._minPinGen || 0;
      if (minGen > 0 && cleanPin.match_gen < minGen) {
        return;
      }
      if (cleanPin.map_id && this.snapshot.map) {
        const curMapId = mapIdFromWire(this.snapshot.map);
        if (curMapId && !pinMapIdsCompatible(curMapId, cleanPin.map_id)) {
          return;
        }
      }
      const now = Date.now();
      const received_ms = Math.max(0, now - cleanPin.age_ms);
      const pins = prunePinsList(att.pins, now).filter((e) => e.pin.id !== cleanPin.id);
      while (pins.length >= MAX_PINS_PER_PEER) {
        pins.shift();
      }
      pins.push({ pin: cleanPin, received_ms });
      att.pins = pins;
      ws.serializeAttachment(att);
      this._broadcast({ type: "map_pin", peer_id: att.peer_id, pin: cleanPin }, ws);
    } else if (msg.type === "map_pin_remove") {
      const rawPinId = typeof msg.pin_id === "string" ? msg.pin_id : "";
      const cleanId = sliceUtf8Safe(rawPinId.replace(/[\x00-\x1f\x7f]/g, "").trim(), 48);
      if (Array.isArray(att.pins) && att.pins.length > 0) {
        att.pins = cleanId ? att.pins.filter((e) => e.pin?.id !== cleanId) : [];
        ws.serializeAttachment(att);
      }
      this._broadcast({ type: "map_pin_remove", peer_id: att.peer_id, pin_id: cleanId }, ws);
    } else if (msg.type === "clear_snapshot") {
      if (msg.lobby_only) {
        const wasInMatch = att.in_match !== false;
        const hadPins = Array.isArray(att.pins) && att.pins.length > 0;
        att.in_match = false;
        att.hex = null;
        att.pins = [];
        ws.serializeAttachment(att);
        this._clearSnapshotIfAllIdle();
        if (wasInMatch || hadPins) {
          this._broadcast({ type: "map_pin_remove", peer_id: att.peer_id, pin_id: "" }, ws);
        }
      } else if (att.is_host) {
        const keepHexFromGen =
          !msg.keep_map &&
          Number.isSafeInteger(msg.keep_hex_from_gen) &&
          msg.keep_hex_from_gen > 0
            ? msg.keep_hex_from_gen
            : 0;
        for (const entry of this._joinedSockets()) {
          let changedAtt = false;
          if (entry.att.hex) {
            const keep =
              keepHexFromGen > 0 && (entry.att.hex.match_gen || 0) >= keepHexFromGen;
            if (!keep) {
              entry.att.hex = null;
              changedAtt = true;
            }
          }
          if (Array.isArray(entry.att.pins) && entry.att.pins.length > 0) {
            entry.att.pins = [];
            changedAtt = true;
          }
          if (changedAtt) {
            entry.ws.serializeAttachment(entry.att);
          }
        }
        if (msg.keep_map) {
          this.snapshot.perks = null;
          this.snapshot.hex = null;
          this._loadedPerks = true;
          this._persistField("perks");
        } else {
          this._clearSnapshotAll();
          if (keepHexFromGen > 0) {
            this._minPinGen = keepHexFromGen;
            this._loadedMinPinGen = true;
            this._persistField("min_pin_gen");
          }
        }
      }
    } else if (msg.type === "caps") {
      const wasInMatch = att.in_match !== false;
      att.can_scan_map = msg.can_scan_map !== false;
      att.can_scan_hex = msg.can_scan_hex !== false;
      att.in_match = msg.in_match !== false;
      if (wasInMatch && !att.in_match) {
        att.hex = null;
        att.pins = [];
      }
      ws.serializeAttachment(att);
      if (wasInMatch && !att.in_match) {
        this._clearSnapshotIfAllIdle();
        this._broadcast({ type: "map_pin_remove", peer_id: att.peer_id, pin_id: "" }, ws);
      }
      this._broadcast({ type: "members", members: this._membersList() });
    } else if (msg.type === "chase") {
      att.in_chase = !!msg.in_chase;
      att.chase_elapsed_ms = Number(msg.elapsed_ms || 0);
      att.chase_updated_ms = Date.now();
      if (!att.in_chase || msg.last_sec != null) {
        att.last_chase_sec = msg.last_sec == null ? null : Number(msg.last_sec);
      }
      ws.serializeAttachment(att);
      if (!att.in_chase) {
        this._clearSnapshotIfAllIdle();
      }
      this._broadcast(
        {
          type: "chase",
          peer_id: att.peer_id,
          in_chase: att.in_chase,
          elapsed_ms: att.chase_elapsed_ms,
          last_sec: att.last_chase_sec,
        },
        ws
      );
    }
  }

  async webSocketClose(ws) {
    this._onLeave(ws);
  }

  async webSocketError(ws) {
    this._onLeave(ws);
  }

  _onLeave(ws) {
    const att = ws.deserializeAttachment();
    if (!att || !att.joined) return;
    const wasHost = !!att.is_host;
    att.joined = false;
    att.is_host = false;
    ws.serializeAttachment(att);
    const remaining = this._joinedSockets();
    if (remaining.length === 0) {
      this._clearSnapshotAll();
      return;
    }
    this._clearSnapshotIfAllIdle();
    if (wasHost && !remaining.some((e) => e.att.is_host)) {
      remaining[0].att.is_host = true;
      remaining[0].ws.serializeAttachment(remaining[0].att);
    }
    this._broadcast({ type: "members", members: this._membersList() });
  }
}
