// Lightweight Cloudflare Worker + Durable Object WebSocket Relay for DBD Overlay Suite SWF Party.
// Uses Hibernatable WebSockets API: zero billing while idle, <10ms edge fan-out for up to 4 players per room.

const MAX_PEERS = 4;
const MAX_MSG_BYTES = 96 * 1024;
const PROTOCOL_VERSION = 1;

function sanitizeCode(raw) {
  const clean = (raw || "").toUpperCase().replace(/[^A-Z0-9]/g, "");
  return clean.length >= 4 && clean.length <= 12 ? clean : null;
}

function sanitizeNick(raw) {
  const s = String(raw || "").replace(/[\x00-\x1f\x7f]/g, "").trim().slice(0, 24);
  return s || "Survivor";
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/health") {
      return new Response("ok", { status: 200 });
    }
    const match = url.pathname.match(/^\/ws\/([A-Za-z0-9]{4,12})$/);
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

export class SwfRoom {
  constructor(ctx, env) {
    this.ctx = ctx;
    this.env = env;
    this.snapshot = { map: null, hex: null, perks: null };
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
      in_chase: false,
      chase_elapsed_ms: 0,
      last_chase_sec: null,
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

  _membersList() {
    return this._joinedSockets().map(({ att }) => ({
      peer_id: att.peer_id,
      nick: att.nick,
      is_host: !!att.is_host,
      in_chase: !!att.in_chase,
      chase_elapsed_ms: Number(att.chase_elapsed_ms || 0),
      last_chase_sec: att.last_chase_sec ?? null,
    }));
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
    for (const { ws } of this._joinedSockets()) {
      if (ws === excludeWs) continue;
      try {
        ws.send(raw);
      } catch (_) {}
    }
  }

  async webSocketMessage(ws, message) {
    if (typeof message !== "string" || message.length > MAX_MSG_BYTES) {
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
      const peerId = String(msg.peer_id || "").slice(0, 32);
      const nick = sanitizeNick(msg.nick);
      if (!peerId) return;

      // Replace duplicate peer_id on quick reconnect
      for (const existing of this._joinedSockets()) {
        if (existing.ws !== ws && existing.att.peer_id === peerId) {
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
        this.snapshot = { map: null, hex: null, perks: null };
      }
      const nextAtt = {
        room: att.room,
        joined: true,
        peer_id: peerId,
        nick,
        is_host: current.length === 0,
        in_chase: false,
        chase_elapsed_ms: 0,
        last_chase_sec: null,
      };
      ws.serializeAttachment(nextAtt);
      const members = this._membersList();
      this._send(ws, {
        type: "welcome",
        room: nextAtt.room,
        members,
        snapshot: this.snapshot,
      });
      this._broadcast({ type: "members", members }, ws);
      return;
    }

    if (!att.joined) return;

    if (msg.type === "map" && msg.data && typeof msg.data === "object") {
      this.snapshot.map = msg.data;
      this._broadcast({ type: "map", peer_id: att.peer_id, data: msg.data }, ws);
    } else if (msg.type === "hex" && msg.data && typeof msg.data === "object") {
      this.snapshot.hex = msg.data;
      this._broadcast({ type: "hex", peer_id: att.peer_id, data: msg.data }, ws);
    } else if (msg.type === "perks" && msg.data && typeof msg.data === "object") {
      if (Array.isArray(msg.data.rows) && msg.data.rows.length > 4) {
        msg.data.rows = msg.data.rows.slice(0, 4);
      }
      this.snapshot.perks = msg.data;
      this._broadcast({ type: "perks", peer_id: att.peer_id, data: msg.data }, ws);
    } else if (msg.type === "chase") {
      att.in_chase = !!msg.in_chase;
      att.chase_elapsed_ms = Number(msg.elapsed_ms || 0);
      if (msg.last_sec != null) {
        att.last_chase_sec = Number(msg.last_sec);
      }
      ws.serializeAttachment(att);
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
    att.joined = false;
    ws.serializeAttachment(att);
    const remaining = this._joinedSockets();
    if (remaining.length === 0) {
      this.snapshot = { map: null, hex: null, perks: null };
      return;
    }
    this._broadcast({ type: "members", members: this._membersList() });
  }
}
