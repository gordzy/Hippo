// Hippo Client server: the hippo badge and custom capes.
//
// Runs on Cloudflare Workers with a D1 database (binding DB) and an R2 bucket (binding CAPES).
//
// Badge: each game POSTs its Minecraft UUID to /beat once a minute. The reply lists everyone
// seen in the last few minutes, one per line, as "uuid capeVersion frames frameMs preferOfficial"
// so games know who has a cape without asking about each player.
//
// Deploying: paste this into the hippo worker's code editor on Cloudflare and Deploy. It needs
// the D1 binding DB (database "hippo") and the R2 binding CAPES (bucket "hippo-capes").
//
// Capes: a game uploads a ready-made Hippo cape file (frames already cropped) to /cape/upload,
// signed with the player's Mojang-issued chat key (see verify). Anyone can download a cape from
// /cape/<uuid>.hcap.
//
// Limits so the free plans are never exceeded:
//   - stored capes stop being accepted past 9.5 GB in total (R2's free storage is 10 GB)
//   - one cape file is at most 20 MB
//   - each player can upload or change cape settings 10 times a day
//   - downloads only go through this worker, so they're capped by its free 100,000 requests a day

const SEEN_FOR_MS = 3 * 60 * 1000;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const STORAGE_CAP_BYTES = 9.5 * 1024 * 1024 * 1024;
const MAX_CAPE_BYTES = 20 * 1024 * 1024;
const DAILY_CHANGES = 10;
// Hippo cape files start with "HCAP"
const CAPE_MAGIC = [0x48, 0x43, 0x41, 0x50];

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    try {
      if (url.pathname === "/beat" && request.method === "POST") return await beat(request, env);
      const cape = url.pathname.match(/^\/cape\/([0-9a-f-]{36})\.hcap$/i);
      if (cape && request.method === "GET") return await download(cape[1].toLowerCase(), env);
      if (url.pathname === "/cape/upload" && request.method === "POST") return await upload(request, env);
      if (url.pathname === "/cape/remove" && request.method === "POST") return await remove(request, env);
      if (url.pathname === "/cape/settings" && request.method === "POST") return await settings(request, env);
      return text("Hippo Client presence", 404);
    } catch (e) {
      return text("server error: " + e.message, 500);
    }
  },
};

async function beat(request, env) {
  const id = (await request.text()).trim().toLowerCase();
  if (!UUID.test(id)) return text("bad id", 400);
  const now = Date.now();
  await env.DB.batch([
    env.DB.prepare(
      "INSERT INTO presence (id, seen) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET seen = ?2",
    ).bind(id, now),
    // Players who stopped playing drop out on their own
    env.DB.prepare("DELETE FROM presence WHERE seen < ?1").bind(now - SEEN_FOR_MS),
  ]);
  const { results } = await env.DB.prepare(
    "SELECT p.id, c.updated, c.frames, c.frame_ms, c.prefer_official FROM presence p LEFT JOIN capes c ON c.id = p.id",
  ).all();
  const lines = results.map((r) =>
    [r.id, r.updated ?? 0, r.frames ?? 1, r.frame_ms ?? 100, r.prefer_official ?? 0].join(" "),
  );
  return text(lines.join("\n"), 200, { "Cache-Control": "no-store" });
}

async function download(id, env) {
  const object = await env.CAPES.get("capes/" + id + ".hcap");
  if (!object) return text("no cape", 404);
  return new Response(object.body, {
    headers: { "Content-Type": "application/octet-stream", "Cache-Control": "public, max-age=300" },
  });
}

async function upload(request, env) {
  const length = Number(request.headers.get("Content-Length") || 0);
  if (length > MAX_CAPE_BYTES) return text("cape file too big (20 MB max)", 413);
  const body = new Uint8Array(await request.arrayBuffer());
  if (body.length === 0 || body.length > MAX_CAPE_BYTES) return text("cape file too big (20 MB max)", 413);
  const id = await verify(request, "/cape/upload", body, env);
  if (!id) return text("could not confirm your Minecraft account", 401);
  if (!(await spendChange(id, env))) return text("too many cape changes today, try again tomorrow", 429);
  if (!CAPE_MAGIC.every((b, i) => body[i] === b)) return text("not a Hippo cape file", 415);

  const frames = clamp(Number(request.headers.get("X-Frames") || 1), 1, 5000);
  const frameMs = clamp(Number(request.headers.get("X-Frame-Ms") || 100), 20, 5000);

  const existing = await env.DB.prepare("SELECT size FROM capes WHERE id = ?1").bind(id).first();
  const total = await env.DB.prepare("SELECT COALESCE(SUM(size), 0) AS total FROM capes").first();
  const after = (total?.total ?? 0) - (existing?.size ?? 0) + body.length;
  if (after > STORAGE_CAP_BYTES) return text("cape storage is full", 507);

  await env.CAPES.put("capes/" + id + ".hcap", body, { httpMetadata: { contentType: "application/octet-stream" } });
  const now = Date.now();
  await env.DB.prepare(
    "INSERT INTO capes (id, frames, frame_ms, prefer_official, updated, size) VALUES (?1, ?2, ?3, 0, ?4, ?5) ON CONFLICT(id) DO UPDATE SET frames = ?2, frame_ms = ?3, updated = ?4, size = ?5",
  ).bind(id, frames, frameMs, now, body.length).run();
  return text(String(now));
}

async function remove(request, env) {
  const id = await verify(request, "/cape/remove", new Uint8Array(await request.arrayBuffer()), env);
  if (!id) return text("could not confirm your Minecraft account", 401);
  if (!(await spendChange(id, env))) return text("too many cape changes today, try again tomorrow", 429);
  await env.CAPES.delete("capes/" + id + ".hcap");
  await env.DB.prepare("DELETE FROM capes WHERE id = ?1").bind(id).run();
  return text("removed");
}

async function settings(request, env) {
  const id = await verify(request, "/cape/settings", new Uint8Array(await request.arrayBuffer()), env);
  if (!id) return text("could not confirm your Minecraft account", 401);
  if (!(await spendChange(id, env))) return text("too many cape changes today, try again tomorrow", 429);
  const prefer = request.headers.get("X-Prefer-Official") === "1" ? 1 : 0;
  await env.DB.prepare("UPDATE capes SET prefer_official = ?2 WHERE id = ?1").bind(id, prefer).run();
  return text("saved");
}

// Every Minecraft account has a chat-signing key that Mojang issues and signs. The game signs
// each cape request with that key; this checks Mojang's signature on the key (with Mojang's
// public keys, kept in the mojang_keys table) and then the request's signature. Nothing is asked
// of Mojang's servers, which refuse requests from Cloudflare. Returns the player's UUID or null.
async function verify(request, path, body, env) {
  const h = (n) => request.headers.get(n) || "";
  const id = h("X-Uuid").toLowerCase();
  if (!UUID.test(id)) return null;
  const expires = Number(h("X-Key-Expires"));
  const time = Number(h("X-Time"));
  if (!Number.isFinite(expires) || expires < Date.now()) return null;
  if (!Number.isFinite(time) || Math.abs(Date.now() - time) > 5 * 60 * 1000) return null;
  const key = fromB64(h("X-Key"));
  const keySig = fromB64(h("X-Key-Sig"));
  const sig = fromB64(h("X-Sig"));
  if (!key || !keySig || !sig) return null;

  // What Mojang signed: the UUID's two halves, the expiry in milliseconds, then the key itself
  const hex = id.replace(/-/g, "");
  const signed = new Uint8Array(24 + key.length);
  for (let i = 0; i < 16; i++) signed[i] = parseInt(hex.substr(i * 2, 2), 16);
  new DataView(signed.buffer).setBigInt64(16, BigInt(expires));
  signed.set(key, 24);
  let trusted = false;
  for (const mojang of await mojangKeys(env)) {
    if (await crypto.subtle.verify("RSASSA-PKCS1-v1_5", mojang, keySig, signed)) {
      trusted = true;
      break;
    }
  }
  if (!trusted) return null;

  const player = await crypto.subtle.importKey("spki", key, { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, false, ["verify"]);
  const digest = [...new Uint8Array(await crypto.subtle.digest("SHA-256", body))]
    .map((b) => b.toString(16).padStart(2, "0")).join("");
  const message = new TextEncoder().encode("hippo|" + path + "|" + id + "|" + time + "|" + digest);
  return (await crypto.subtle.verify("RSASSA-PKCS1-v1_5", player, sig, message)) ? id : null;
}

let mojangKeyCache = null;
async function mojangKeys(env) {
  if (mojangKeyCache) return mojangKeyCache;
  const { results } = await env.DB.prepare("SELECT pub FROM mojang_keys").all();
  mojangKeyCache = await Promise.all(results.map((r) =>
    crypto.subtle.importKey("spki", fromB64(r.pub), { name: "RSASSA-PKCS1-v1_5", hash: "SHA-1" }, false, ["verify"])));
  return mojangKeyCache;
}

function fromB64(text) {
  try {
    const raw = atob(text);
    const out = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
    return out.length ? out : null;
  } catch (e) {
    return null;
  }
}

async function spendChange(id, env) {
  const day = Math.floor(Date.now() / 86400000);
  await env.DB.prepare("DELETE FROM cape_changes WHERE day < ?1").bind(day).run();
  const row = await env.DB.prepare(
    "INSERT INTO cape_changes (id, day, count) VALUES (?1, ?2, 1) ON CONFLICT(id, day) DO UPDATE SET count = count + 1 RETURNING count",
  ).bind(id, day).first();
  return (row?.count ?? 1) <= DAILY_CHANGES;
}

function clamp(n, lo, hi) {
  return Number.isFinite(n) ? Math.min(hi, Math.max(lo, Math.round(n))) : lo;
}

function text(body, status = 200, headers = {}) {
  return new Response(body, { status, headers: { "Content-Type": "text/plain", ...headers } });
}
