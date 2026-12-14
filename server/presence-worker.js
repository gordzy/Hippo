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
// Capes: a game uploads a ready-made cape sheet (PNG) to /cape/upload. Uploads prove who they're
// from the same way Minecraft servers check players: the game tells Mojang it's joining a made-up
// server ID, and this server asks Mojang whether that player really did. Anyone can download a
// cape from /cape/<uuid>.png.
//
// Limits so the free plans are never exceeded:
//   - stored capes stop being accepted past 9.5 GB in total (R2's free storage is 10 GB)
//   - one cape file is at most 3 MB
//   - each player can upload or change cape settings 10 times a day
//   - downloads only go through this worker, so they're capped by its free 100,000 requests a day

const SEEN_FOR_MS = 3 * 60 * 1000;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const STORAGE_CAP_BYTES = 9.5 * 1024 * 1024 * 1024;
const MAX_CAPE_BYTES = 3 * 1024 * 1024;
const DAILY_CHANGES = 10;
const PNG_MAGIC = [0x89, 0x50, 0x4e, 0x47];

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    try {
      if (url.pathname === "/beat" && request.method === "POST") return await beat(request, env);
      const cape = url.pathname.match(/^\/cape\/([0-9a-f-]{36})\.png$/i);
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
  const object = await env.CAPES.get("capes/" + id + ".png");
  if (!object) return text("no cape", 404);
  return new Response(object.body, {
    headers: { "Content-Type": "image/png", "Cache-Control": "public, max-age=300" },
  });
}

async function upload(request, env) {
  const id = await verify(request);
  if (!id) return text("couldn't confirm your Minecraft account", 401);
  if (!(await spendChange(id, env))) return text("too many cape changes today, try again tomorrow", 429);

  const length = Number(request.headers.get("Content-Length") || 0);
  if (length > MAX_CAPE_BYTES) return text("cape file too big", 413);
  const body = new Uint8Array(await request.arrayBuffer());
  if (body.length === 0 || body.length > MAX_CAPE_BYTES) return text("cape file too big", 413);
  if (!PNG_MAGIC.every((b, i) => body[i] === b)) return text("not a PNG", 415);

  const frames = clamp(Number(request.headers.get("X-Frames") || 1), 1, 64);
  const frameMs = clamp(Number(request.headers.get("X-Frame-Ms") || 100), 50, 5000);

  const existing = await env.DB.prepare("SELECT size FROM capes WHERE id = ?1").bind(id).first();
  const total = await env.DB.prepare("SELECT COALESCE(SUM(size), 0) AS total FROM capes").first();
  const after = (total?.total ?? 0) - (existing?.size ?? 0) + body.length;
  if (after > STORAGE_CAP_BYTES) return text("cape storage is full", 507);

  await env.CAPES.put("capes/" + id + ".png", body, { httpMetadata: { contentType: "image/png" } });
  const now = Date.now();
  await env.DB.prepare(
    "INSERT INTO capes (id, frames, frame_ms, prefer_official, updated, size) VALUES (?1, ?2, ?3, 0, ?4, ?5) ON CONFLICT(id) DO UPDATE SET frames = ?2, frame_ms = ?3, updated = ?4, size = ?5",
  ).bind(id, frames, frameMs, now, body.length).run();
  return text(String(now));
}

async function remove(request, env) {
  const id = await verify(request);
  if (!id) return text("couldn't confirm your Minecraft account", 401);
  if (!(await spendChange(id, env))) return text("too many cape changes today, try again tomorrow", 429);
  await env.CAPES.delete("capes/" + id + ".png");
  await env.DB.prepare("DELETE FROM capes WHERE id = ?1").bind(id).run();
  return text("removed");
}

async function settings(request, env) {
  const id = await verify(request);
  if (!id) return text("couldn't confirm your Minecraft account", 401);
  if (!(await spendChange(id, env))) return text("too many cape changes today, try again tomorrow", 429);
  const prefer = request.headers.get("X-Prefer-Official") === "1" ? 1 : 0;
  await env.DB.prepare("UPDATE capes SET prefer_official = ?2 WHERE id = ?1").bind(id, prefer).run();
  return text("saved");
}

// Asks Mojang whether this player just "joined" the server ID the game made up. Returns their
// UUID, or null if Mojang says no.
async function verify(request) {
  const name = request.headers.get("X-Name") || "";
  const serverId = request.headers.get("X-Server-Id") || "";
  if (!/^[A-Za-z0-9_]{1,16}$/.test(name) || !/^-?[0-9a-f]{1,40}$/i.test(serverId)) return null;
  const response = await fetch(
    "https://sessionserver.mojang.com/session/minecraft/hasJoined?username=" + name + "&serverId=" + serverId,
    { headers: { "User-Agent": "HippoClient/1.0.3" } },
  );
  // Mojang answers Cloudflare's servers with 403, so this check can't work from here; see the
  // signature check planned to replace it
  if (response.status !== 200) throw new Error("mojang " + response.status);
  const profile = await response.json();
  const raw = String(profile.id || "").toLowerCase();
  if (!/^[0-9a-f]{32}$/.test(raw)) return null;
  return [raw.slice(0, 8), raw.slice(8, 12), raw.slice(12, 16), raw.slice(16, 20), raw.slice(20)].join("-");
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
