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
//
// Background gallery: shared backgrounds stored next to the capes (same 9.5 GB cap).
//   - New: the latest 100 uploads. Each upload stays at least 7 days.
//   - Top: up to 250 backgrounds picked by 3 or more different players, plus pinned ones.
//   - A background that has left New without reaching Top (and isn't pinned) is deleted.
//   - Players can upload 5 backgrounds a day; a file is at most 60 MB once compressed
//     (games refuse anything over 100 MB before compressing).
//   - Admins (UUIDs in the admins table) can remove or pin any background.
// Upload body: 4-byte thumbnail length, the thumbnail JPEG, then the Hippo background file (HBGP).

const SEEN_FOR_MS = 3 * 60 * 1000;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const STORAGE_CAP_BYTES = 9.5 * 1024 * 1024 * 1024;
const MAX_CAPE_BYTES = 20 * 1024 * 1024;
const MAX_CAPES_PER_PLAYER = 20;
const DAILY_CHANGES = 10;
// Hippo cape files start with "HCAP"
const CAPE_MAGIC = [0x48, 0x43, 0x41, 0x50];
// Hippo background files start with "HBGP"
const BG_MAGIC = [0x48, 0x42, 0x47, 0x50];
const MAX_BG_BYTES = 60 * 1024 * 1024;
const MAX_THUMB_BYTES = 512 * 1024;
const DAILY_BG_UPLOADS = 5;
const NEW_COUNT = 100;
const NEW_KEEP_MS = 7 * 86400000;
const TOP_COUNT = 250;
const TOP_USES = 3;
const BG_ID = /^[0-9a-z]{6,24}$/;

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    try {
      if (url.pathname === "/beat" && request.method === "POST") return await beat(request, env);
      const cape = url.pathname.match(/^\/cape\/([0-9a-f-]{36})\.hcap$/i);
      if (cape && request.method === "GET") return await download(cape[1].toLowerCase(), env);
      const old = url.pathname.match(/^\/cape\/([0-9a-f-]{36})\/([0-9]+)\.hcap$/i);
      if (old && request.method === "GET") return await downloadVersion(old[1].toLowerCase(), old[2], env);
      const history = url.pathname.match(/^\/cape\/history\/([0-9a-f-]{36})$/i);
      if (history && request.method === "GET") return await capeHistory(history[1].toLowerCase(), env);
      if (url.pathname === "/cape/select" && request.method === "POST") return await select(request, env);
      if (url.pathname === "/cape/delete" && request.method === "POST") return await deleteVersion(request, env);
      if (url.pathname === "/cape/upload" && request.method === "POST") return await upload(request, env);
      if (url.pathname === "/cape/remove" && request.method === "POST") return await remove(request, env);
      if (url.pathname === "/cape/settings" && request.method === "POST") return await settings(request, env);
      if (url.pathname === "/gallery/new" && request.method === "GET") return await galleryNew(env);
      if (url.pathname === "/gallery/top" && request.method === "GET") return await galleryTop(env);
      const file = url.pathname.match(/^\/gallery\/([0-9a-z]+)\.(hbg|jpg)$/);
      if (file && request.method === "GET") return await galleryFile(file[1], file[2], env);
      if (url.pathname === "/gallery/upload" && request.method === "POST") return await galleryUpload(request, env);
      const use = url.pathname.match(/^\/gallery\/use\/([0-9a-z]+)$/);
      if (use && request.method === "POST") return await galleryUse(request, use[1], env);
      if (url.pathname === "/gallery/admin" && request.method === "POST") return await galleryAdmin(request, env);
      if (url.pathname === "/update/latest.json" && request.method === "GET") return await updateManifest(env);
      const setup = url.pathname.match(/^\/update\/([A-Za-z0-9._-]+\.exe)$/);
      if (setup && request.method === "GET") return await updateFile(setup[1], env);
      if (url.pathname === "/update/begin" && request.method === "POST") return await updateBegin(request, url, env);
      if (url.pathname === "/update/part" && request.method === "PUT") return await updatePart(request, url, env);
      if (url.pathname === "/update/finish" && request.method === "POST") return await updateFinish(request, url, env);
      if (url.pathname === "/update/publish" && request.method === "POST") return await updatePublish(request, env);
      if (url.pathname === "/proxy/host" && request.method === "POST") return await proxyHost(request, env);
      if (url.pathname === "/proxy/stop" && request.method === "POST") return await proxyStop(request, env);
      const proxy = url.pathname.match(/^\/proxy\/([A-Z0-9]{8})$/);
      if (proxy && request.method === "GET") return await proxyLookup(proxy[1], env);
      if (url.pathname === "/auth/discord/start" && request.method === "GET") return await authStart(url, env);
      if (url.pathname === "/auth/discord/callback" && request.method === "GET") return await authCallback(url, env);
      if (url.pathname === "/auth/poll" && request.method === "POST") return await authPoll(request, env);
      if (url.pathname === "/auth/signout" && request.method === "POST") return await authSignOut(request, env);
      if (url.pathname === "/me" && request.method === "GET") return await me(request, env);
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
  // Signed in with Discord: remember which Minecraft account they're on right now (no linking step)
  const account = await sessionAccount(request, env);
  if (account) {
    await env.DB.batch([
      env.DB.prepare(
        "INSERT INTO accounts_current (mc_uuid, discord_id, seen) VALUES (?1, ?2, ?3) " +
          "ON CONFLICT(mc_uuid) DO UPDATE SET discord_id = ?2, seen = ?3",
      ).bind(id, account.discord_id, now),
      env.DB.prepare("DELETE FROM accounts_current WHERE seen < ?1").bind(now - SEEN_FOR_MS),
      env.DB.prepare("UPDATE accounts SET last_seen = ?2 WHERE discord_id = ?1").bind(account.discord_id, now),
    ]);
  }
  const { results } = await env.DB.prepare(
    "SELECT p.id, c.updated, c.frames, c.frame_ms, c.prefer_official FROM presence p LEFT JOIN capes c ON c.id = p.id",
  ).all();
  const lines = results.map((r) =>
    [r.id, r.updated ?? 0, r.frames ?? 1, r.frame_ms ?? 100, r.prefer_official ?? 0].join(" "),
  );
  return text(lines.join("\n"), 200, { "Cache-Control": "no-store" });
}

// Every cape a player uploads is kept (capes/<id>/<version>.hcap, listed in cape_history), so they
// can switch back to an old one. The capes table says which one they wear.
async function download(id, env) {
  const row = await env.DB.prepare("SELECT updated FROM capes WHERE id = ?1").bind(id).first();
  let object = row ? await env.CAPES.get("capes/" + id + "/" + row.updated + ".hcap") : null;
  if (!object) object = await env.CAPES.get("capes/" + id + ".hcap");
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

  await migrateLegacy(id, env);
  const kept = await env.DB.prepare("SELECT COUNT(*) AS n FROM cape_history WHERE id = ?1").bind(id).first();
  if ((kept?.n ?? 0) >= MAX_CAPES_PER_PLAYER) return text("you have " + MAX_CAPES_PER_PLAYER + " capes saved, delete one first", 409);
  if ((await usedBytes(env)) + body.length > STORAGE_CAP_BYTES) return text("cape storage is full", 507);

  const now = Date.now();
  await env.CAPES.put("capes/" + id + "/" + now + ".hcap", body, { httpMetadata: { contentType: "application/octet-stream" } });
  await env.DB.batch([
    env.DB.prepare("INSERT INTO cape_history (id, version, frames, frame_ms, size) VALUES (?1, ?2, ?3, ?4, ?5)")
      .bind(id, now, frames, frameMs, body.length),
    env.DB.prepare(
      "INSERT INTO capes (id, frames, frame_ms, prefer_official, updated, size) VALUES (?1, ?2, ?3, 0, ?4, ?5) ON CONFLICT(id) DO UPDATE SET frames = ?2, frame_ms = ?3, updated = ?4, size = ?5",
    ).bind(id, frames, frameMs, now, body.length),
  ]);
  return text(String(now));
}

async function remove(request, env) {
  const id = await verify(request, "/cape/remove", new Uint8Array(await request.arrayBuffer()), env);
  if (!id) return text("could not confirm your Minecraft account", 401);
  if (!(await spendChange(id, env))) return text("too many cape changes today, try again tomorrow", 429);
  // Stops wearing a Hippo cape; the saved capes stay so the player can pick one again
  await migrateLegacy(id, env);
  await env.DB.prepare("DELETE FROM capes WHERE id = ?1").bind(id).run();
  return text("removed");
}

async function downloadVersion(id, version, env) {
  const object = await env.CAPES.get("capes/" + id + "/" + version + ".hcap");
  if (!object) return text("no cape", 404);
  return new Response(object.body, {
    headers: { "Content-Type": "application/octet-stream", "Cache-Control": "public, max-age=86400" },
  });
}

async function capeHistory(id, env) {
  await migrateLegacy(id, env);
  const wearing = await env.DB.prepare("SELECT updated FROM capes WHERE id = ?1").bind(id).first();
  const { results } = await env.DB.prepare(
    "SELECT version, size, frames, frame_ms FROM cape_history WHERE id = ?1 ORDER BY version DESC",
  ).bind(id).all();
  const lines = results.map((r) =>
    [r.version, r.size, r.frames, r.frame_ms, wearing && wearing.updated === r.version ? 1 : 0].join(" "),
  );
  return text(lines.join("\n"), 200, { "Cache-Control": "no-store" });
}

async function select(request, env) {
  const body = new Uint8Array(await request.arrayBuffer());
  const id = await verify(request, "/cape/select", body, env);
  if (!id) return text("could not confirm your Minecraft account", 401);
  const version = Number(new TextDecoder().decode(body).trim());
  const row = await env.DB.prepare("SELECT frames, frame_ms, size FROM cape_history WHERE id = ?1 AND version = ?2")
    .bind(id, version).first();
  if (!row) return text("no such cape", 404);
  if (!(await spendChange(id, env))) return text("too many cape changes today, try again tomorrow", 429);
  await env.DB.prepare(
    "INSERT INTO capes (id, frames, frame_ms, prefer_official, updated, size) VALUES (?1, ?2, ?3, 0, ?4, ?5) ON CONFLICT(id) DO UPDATE SET frames = ?2, frame_ms = ?3, updated = ?4, size = ?5",
  ).bind(id, row.frames, row.frame_ms, version, row.size).run();
  return text("wearing");
}

async function deleteVersion(request, env) {
  const body = new Uint8Array(await request.arrayBuffer());
  const id = await verify(request, "/cape/delete", body, env);
  if (!id) return text("could not confirm your Minecraft account", 401);
  const version = Number(new TextDecoder().decode(body).trim());
  if (!Number.isFinite(version)) return text("no such cape", 404);
  await env.CAPES.delete("capes/" + id + "/" + version + ".hcap");
  await env.DB.batch([
    env.DB.prepare("DELETE FROM cape_history WHERE id = ?1 AND version = ?2").bind(id, version),
    env.DB.prepare("DELETE FROM capes WHERE id = ?1 AND updated = ?2").bind(id, version),
  ]);
  return text("deleted");
}

// Capes uploaded before history existed sit at capes/<id>.hcap: move them into the history
async function migrateLegacy(id, env) {
  const row = await env.DB.prepare("SELECT updated, frames, frame_ms, size FROM capes WHERE id = ?1").bind(id).first();
  if (!row) return;
  const known = await env.DB.prepare("SELECT 1 AS x FROM cape_history WHERE id = ?1 AND version = ?2").bind(id, row.updated).first();
  if (known) return;
  const legacy = await env.CAPES.get("capes/" + id + ".hcap");
  if (!legacy) return;
  await env.CAPES.put("capes/" + id + "/" + row.updated + ".hcap", await legacy.arrayBuffer(), { httpMetadata: { contentType: "application/octet-stream" } });
  await env.DB.prepare("INSERT INTO cape_history (id, version, frames, frame_ms, size) VALUES (?1, ?2, ?3, ?4, ?5)")
    .bind(id, row.updated, row.frames, row.frame_ms, row.size).run();
  await env.CAPES.delete("capes/" + id + ".hcap");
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

// ---- Background gallery ----

const LIST_COLUMNS = "b.id, b.title, b.created, b.pinned, (SELECT COUNT(*) FROM bg_uses u WHERE u.id = b.id) AS uses";

function listing(rows) {
  // one per line: id, created, uses, pinned, title (tab separated)
  return text(rows.map((r) => [r.id, r.created, r.uses, r.pinned, r.title].join("\t")).join("\n"), 200, { "Cache-Control": "public, max-age=60" });
}

async function galleryNew(env) {
  const { results } = await env.DB.prepare("SELECT " + LIST_COLUMNS + " FROM backgrounds b ORDER BY b.created DESC LIMIT ?1").bind(NEW_COUNT).all();
  return listing(results);
}

async function galleryTop(env) {
  const { results } = await env.DB.prepare(
    "SELECT * FROM (SELECT " + LIST_COLUMNS + " FROM backgrounds b) WHERE pinned = 1 OR uses >= ?1 ORDER BY pinned DESC, uses DESC, created DESC LIMIT ?2",
  ).bind(TOP_USES, TOP_COUNT).all();
  return listing(results);
}

async function galleryFile(id, kind, env) {
  if (!BG_ID.test(id)) return text("no background", 404);
  const object = await env.CAPES.get("backgrounds/" + id + "." + kind);
  if (!object) return text("no background", 404);
  return new Response(object.body, {
    headers: {
      "Content-Type": kind === "jpg" ? "image/jpeg" : "application/octet-stream",
      "Cache-Control": "public, max-age=86400",
    },
  });
}

async function galleryUpload(request, env) {
  const length = Number(request.headers.get("Content-Length") || 0);
  if (length > MAX_BG_BYTES + MAX_THUMB_BYTES + 4) return text("background too big (60 MB max once compressed)", 413);
  const body = new Uint8Array(await request.arrayBuffer());
  const id = await verify(request, "/gallery/upload", body, env);
  if (!id) return text("could not confirm your Minecraft account", 401);
  if (body.length < 8) return text("not a Hippo background file", 415);
  const thumbLength = new DataView(body.buffer, body.byteOffset, 4).getUint32(0);
  if (thumbLength < 1 || thumbLength > MAX_THUMB_BYTES || thumbLength + 8 > body.length) return text("not a Hippo background file", 415);
  const thumb = body.subarray(4, 4 + thumbLength);
  const file = body.subarray(4 + thumbLength);
  if (file.length > MAX_BG_BYTES) return text("background too big (60 MB max once compressed)", 413);
  if (!BG_MAGIC.every((b, i) => file[i] === b)) return text("not a Hippo background file", 415);
  if (file.length < 22) return text("not a Hippo background file", 415);
  const header = new DataView(file.buffer, file.byteOffset, 22);
  // Header: magic, version, pixel art, width, height, then ms per frame and frame count
  if (header.getInt32(14) * header.getInt32(18) > 61000) return text("backgrounds can be at most 60 seconds long", 413);
  if (!(await spendUpload(id, env))) return text("you can share 5 backgrounds a day, try again tomorrow", 429);

  await prune(env);
  const used = await usedBytes(env);
  if (used + body.length > STORAGE_CAP_BYTES) return text("the gallery is full right now", 507);

  const title = cleanTitle(request.headers.get("X-Title"));
  const bgId = Date.now().toString(36) + Math.floor(Math.random() * 1e6).toString(36);
  await env.CAPES.put("backgrounds/" + bgId + ".hbg", file, { httpMetadata: { contentType: "application/octet-stream" } });
  await env.CAPES.put("backgrounds/" + bgId + ".jpg", thumb, { httpMetadata: { contentType: "image/jpeg" } });
  await env.DB.prepare("INSERT INTO backgrounds (id, owner, title, created, size, pinned) VALUES (?1, ?2, ?3, ?4, ?5, 0)")
    .bind(bgId, id, title, Date.now(), body.length).run();
  // the uploader counts as the first player using it
  await env.DB.prepare("INSERT OR IGNORE INTO bg_uses (id, uuid) VALUES (?1, ?2)").bind(bgId, id).run();
  return text(bgId);
}

async function galleryUse(request, bgId, env) {
  const body = new Uint8Array(await request.arrayBuffer());
  const id = await verify(request, "/gallery/use/" + bgId, body, env);
  if (!id) return text("could not confirm your Minecraft account", 401);
  const row = await env.DB.prepare("SELECT id FROM backgrounds WHERE id = ?1").bind(bgId).first();
  if (!row) return text("no background", 404);
  await env.DB.prepare("INSERT OR IGNORE INTO bg_uses (id, uuid) VALUES (?1, ?2)").bind(bgId, id).run();
  return text("ok");
}

async function galleryAdmin(request, env) {
  const body = new Uint8Array(await request.arrayBuffer());
  const id = await verify(request, "/gallery/admin", body, env);
  if (!id) return text("could not confirm your Minecraft account", 401);
  const admin = await env.DB.prepare("SELECT uuid FROM admins WHERE uuid = ?1").bind(id).first();
  if (!admin) return text("only admins can do that", 403);
  const bgId = String(request.headers.get("X-Id") || "");
  const action = String(request.headers.get("X-Action") || "");
  if (!BG_ID.test(bgId)) return text("no background", 404);
  if (action === "remove") {
    await deleteBackground(bgId, env);
    return text("removed");
  }
  if (action === "pin" || action === "unpin") {
    await env.DB.prepare("UPDATE backgrounds SET pinned = ?2 WHERE id = ?1").bind(bgId, action === "pin" ? 1 : 0).run();
    return text(action === "pin" ? "pinned" : "unpinned");
  }
  return text("unknown action", 400);
}

// Deletes backgrounds that have left New (not among the latest 100, and older than 7 days)
// without reaching Top, unless pinned
async function prune(env) {
  const { results } = await env.DB.prepare(
    "SELECT b.id FROM backgrounds b WHERE b.pinned = 0 AND b.created < ?1 " +
      "AND b.id NOT IN (SELECT id FROM backgrounds ORDER BY created DESC LIMIT ?2) " +
      "AND (SELECT COUNT(*) FROM bg_uses u WHERE u.id = b.id) < ?3 LIMIT 50",
  ).bind(Date.now() - NEW_KEEP_MS, NEW_COUNT, TOP_USES).all();
  for (const row of results) await deleteBackground(row.id, env);
}

async function deleteBackground(bgId, env) {
  await env.CAPES.delete(["backgrounds/" + bgId + ".hbg", "backgrounds/" + bgId + ".jpg"]);
  await env.DB.batch([
    env.DB.prepare("DELETE FROM backgrounds WHERE id = ?1").bind(bgId),
    env.DB.prepare("DELETE FROM bg_uses WHERE id = ?1").bind(bgId),
  ]);
}

async function usedBytes(env) {
  const capes = await env.DB.prepare(
    "SELECT (SELECT COALESCE(SUM(size), 0) FROM cape_history) + (SELECT COALESCE(SUM(c.size), 0) FROM capes c WHERE NOT EXISTS (SELECT 1 FROM cape_history h WHERE h.id = c.id AND h.version = c.updated)) AS total",
  ).first();
  const backgrounds = await env.DB.prepare("SELECT COALESCE(SUM(size), 0) AS total FROM backgrounds").first();
  return (capes?.total ?? 0) + (backgrounds?.total ?? 0);
}

async function spendUpload(id, env) {
  const day = Math.floor(Date.now() / 86400000);
  await env.DB.prepare("DELETE FROM bg_uploads WHERE day < ?1").bind(day).run();
  const row = await env.DB.prepare(
    "INSERT INTO bg_uploads (id, day, count) VALUES (?1, ?2, 1) ON CONFLICT(id, day) DO UPDATE SET count = count + 1 RETURNING count",
  ).bind(id, day).first();
  return (row?.count ?? 1) <= DAILY_BG_UPLOADS;
}

// ---- Launcher updates ----
// Hippo installers are published by the Windows build on GitHub Actions. It proves who it is
// with a GitHub OIDC token (no stored secret): only gordzy/Hippo on main can publish.
// Installers are bigger than one request allows, so they go up in parts (R2 multipart).
// Only the newest two installers are kept.

const SETUP_NAME = /^[A-Za-z0-9._-]+\.exe$/;
const OIDC_ISSUER = "https://token.actions.githubusercontent.com";
const OIDC_AUDIENCE = "hippo-updates";
const OIDC_REPO = "gordzy/Hippo";
let jwksCache = null;

async function updateManifest(env) {
  const object = await env.CAPES.get("updates/latest.json");
  if (!object) return text("no update published", 404);
  return new Response(object.body, { headers: { "Content-Type": "application/json", "Cache-Control": "no-store" } });
}

async function updateFile(name, env) {
  const object = await env.CAPES.get("updates/" + name);
  if (!object) return text("no such installer", 404);
  return new Response(object.body, {
    headers: { "Content-Type": "application/octet-stream", "Content-Length": String(object.size), "Cache-Control": "public, max-age=86400" },
  });
}

async function updateBegin(request, url, env) {
  if (!(await fromGithub(request))) return text("not allowed", 401);
  const name = url.searchParams.get("file") || "";
  if (!SETUP_NAME.test(name)) return text("bad file name", 400);
  const upload = await env.CAPES.createMultipartUpload("updates/" + name);
  return text(upload.uploadId);
}

async function updatePart(request, url, env) {
  if (!(await fromGithub(request))) return text("not allowed", 401);
  const name = url.searchParams.get("file") || "";
  const n = Number(url.searchParams.get("n"));
  if (!SETUP_NAME.test(name) || !Number.isInteger(n) || n < 1 || n > 1000) return text("bad part", 400);
  const upload = env.CAPES.resumeMultipartUpload("updates/" + name, url.searchParams.get("id") || "");
  const part = await upload.uploadPart(n, request.body);
  return new Response(JSON.stringify(part), { headers: { "Content-Type": "application/json" } });
}

async function updateFinish(request, url, env) {
  if (!(await fromGithub(request))) return text("not allowed", 401);
  const name = url.searchParams.get("file") || "";
  if (!SETUP_NAME.test(name)) return text("bad file name", 400);
  const upload = env.CAPES.resumeMultipartUpload("updates/" + name, url.searchParams.get("id") || "");
  const object = await upload.complete(await request.json());
  return text(String(object.size));
}

async function updatePublish(request, env) {
  if (!(await fromGithub(request))) return text("not allowed", 401);
  const manifest = await request.json();
  if (!/^[0-9]+\.[0-9]+\.[0-9]+$/.test(String(manifest.version || ""))) return text("bad version", 400);
  if (!SETUP_NAME.test(String(manifest.file || ""))) return text("bad file name", 400);
  if (!/^[0-9a-f]{64}$/.test(String(manifest.sha256 || ""))) return text("bad sha256", 400);
  const head = await env.CAPES.head("updates/" + manifest.file);
  if (!head || head.size !== Number(manifest.size)) return text("installer missing or wrong size", 400);
  let previous = null;
  const old = await env.CAPES.get("updates/latest.json");
  if (old) {
    try {
      previous = (await old.json()).file;
    } catch (e) {
      previous = null;
    }
  }
  const clean = {
    version: manifest.version,
    file: manifest.file,
    sha256: manifest.sha256,
    size: head.size,
    notes: String(manifest.notes || "").slice(0, 2000),
    published: Date.now(),
  };
  await env.CAPES.put("updates/latest.json", JSON.stringify(clean), { httpMetadata: { contentType: "application/json" } });
  const keep = new Set(["updates/latest.json", "updates/" + clean.file]);
  if (previous) keep.add("updates/" + previous);
  const listed = await env.CAPES.list({ prefix: "updates/" });
  for (const object of listed.objects) {
    if (!keep.has(object.key)) await env.CAPES.delete(object.key);
  }
  return text("published " + clean.version);
}

async function fromGithub(request) {
  const auth = request.headers.get("Authorization") || "";
  const token = auth.startsWith("Bearer ") ? auth.slice(7) : "";
  const parts = token.split(".");
  if (parts.length !== 3) return false;
  let header;
  let claims;
  try {
    header = JSON.parse(new TextDecoder().decode(fromB64Url(parts[0])));
    claims = JSON.parse(new TextDecoder().decode(fromB64Url(parts[1])));
  } catch (e) {
    return false;
  }
  if (header.alg !== "RS256") return false;
  const now = Date.now() / 1000;
  if (claims.iss !== OIDC_ISSUER || claims.aud !== OIDC_AUDIENCE) return false;
  if (claims.repository !== OIDC_REPO || claims.ref !== "refs/heads/main") return false;
  if (!(claims.exp > now) || !(claims.nbf === undefined || claims.nbf <= now + 60)) return false;
  const jwk = (await githubKeys()).find((k) => k.kid === header.kid);
  if (!jwk) return false;
  const key = await crypto.subtle.importKey("jwk", jwk, { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, false, ["verify"]);
  return await crypto.subtle.verify("RSASSA-PKCS1-v1_5", key, fromB64Url(parts[2]), new TextEncoder().encode(parts[0] + "." + parts[1]));
}

async function githubKeys() {
  if (jwksCache && jwksCache.until > Date.now()) return jwksCache.keys;
  const response = await fetch(OIDC_ISSUER + "/.well-known/jwks", { headers: { "User-Agent": "HippoClient" } });
  if (!response.ok) throw new Error("github keys " + response.status);
  const keys = (await response.json()).keys || [];
  jwksCache = { keys, until: Date.now() + 3600000 };
  return keys;
}

function fromB64Url(text) {
  const b64 = text.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((text.length + 3) % 4);
  return Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
}

function cleanTitle(raw) {
  let title = "";
  try {
    title = decodeURIComponent(String(raw || ""));
  } catch (e) {
    title = "";
  }
  title = title.replace(/[\t\r\n]+/g, " ").trim().slice(0, 40);
  return title || "Untitled";
}

function clamp(n, lo, hi) {
  return Number.isFinite(n) ? Math.min(hi, Math.max(lo, Math.round(n))) : lo;
}

// Optional Hippo accounts: "Sign in with Discord".
//
// The launcher makes a random state and a PKCE verifier, opens the browser at /auth/discord/start
// with the state and the verifier's SHA-256 (the challenge), then polls /auth/poll with the
// verifier. Only the program that started the sign-in can collect the token. Discord's side uses
// this worker's client secret (worker secrets DISCORD_CLIENT_ID and DISCORD_CLIENT_SECRET).
// Hippo session tokens are random; only their SHA-256 is stored.
const AUTH_STATE = /^[A-Za-z0-9_-]{32,128}$/;
const AUTH_CHALLENGE = /^[A-Za-z0-9_-]{43}$/;
const AUTH_PENDING_MS = 10 * 60 * 1000;
const SESSION_MS = 90 * 86400000;
const AUTH_CALLBACK = "https://hippo.gordzyy.workers.dev/auth/discord/callback";

async function authStart(url, env) {
  if (!env.DISCORD_CLIENT_ID || !env.DISCORD_CLIENT_SECRET) return text("Discord sign-in isn't set up yet", 503);
  const state = url.searchParams.get("state") || "";
  const challenge = url.searchParams.get("challenge") || "";
  if (!AUTH_STATE.test(state) || !AUTH_CHALLENGE.test(challenge)) return text("bad sign-in request", 400);
  const now = Date.now();
  await env.DB.batch([
    env.DB.prepare("DELETE FROM auth_pending WHERE created < ?1").bind(now - AUTH_PENDING_MS),
    env.DB.prepare("INSERT OR IGNORE INTO auth_pending (state, challenge, token, created) VALUES (?1, ?2, NULL, ?3)")
      .bind(state, challenge, now),
  ]);
  const to = new URL("https://discord.com/oauth2/authorize");
  to.searchParams.set("response_type", "code");
  to.searchParams.set("client_id", env.DISCORD_CLIENT_ID);
  to.searchParams.set("scope", "identify");
  to.searchParams.set("state", state);
  to.searchParams.set("redirect_uri", AUTH_CALLBACK);
  return Response.redirect(to.toString(), 302);
}

async function authCallback(url, env) {
  const state = url.searchParams.get("state") || "";
  if (!AUTH_STATE.test(state)) return page("Sign-in failed", "Something went wrong. Go back to Hippo and try again.", 400);
  const pending = await env.DB.prepare("SELECT token, created FROM auth_pending WHERE state = ?1").bind(state).first();
  if (!pending || pending.token || pending.created < Date.now() - AUTH_PENDING_MS) {
    return page("Sign-in expired", "Go back to Hippo and press Sign in with Discord again.", 400);
  }
  if (url.searchParams.get("error")) {
    await env.DB.prepare("DELETE FROM auth_pending WHERE state = ?1").bind(state).run();
    return page("Sign-in cancelled", "You can close this tab.", 200);
  }
  const code = url.searchParams.get("code") || "";
  const tokenRes = await fetch("https://discord.com/api/oauth2/token", {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({
      client_id: env.DISCORD_CLIENT_ID,
      client_secret: env.DISCORD_CLIENT_SECRET,
      grant_type: "authorization_code",
      code,
      redirect_uri: AUTH_CALLBACK,
    }),
  });
  if (!tokenRes.ok) return page("Sign-in failed", "Discord didn't accept the sign-in. Try again from Hippo.", 502);
  const { access_token } = await tokenRes.json();
  const userRes = await fetch("https://discord.com/api/users/@me", { headers: { Authorization: "Bearer " + access_token } });
  if (!userRes.ok) return page("Sign-in failed", "Couldn't read your Discord profile. Try again from Hippo.", 502);
  const user = await userRes.json();
  if (!/^[0-9]{5,25}$/.test(String(user.id))) return page("Sign-in failed", "Discord sent an unexpected reply.", 502);
  const now = Date.now();
  const token = b64url(crypto.getRandomValues(new Uint8Array(32)));
  await env.DB.batch([
    env.DB.prepare(
      "INSERT INTO accounts (discord_id, username, global_name, avatar, created, last_seen) VALUES (?1, ?2, ?3, ?4, ?5, ?5) " +
        "ON CONFLICT(discord_id) DO UPDATE SET username = ?2, global_name = ?3, avatar = ?4, last_seen = ?5",
    ).bind(String(user.id), String(user.username || ""), user.global_name ? String(user.global_name) : null, user.avatar ? String(user.avatar) : null, now),
    env.DB.prepare("INSERT INTO sessions (token_hash, discord_id, created, expires) VALUES (?1, ?2, ?3, ?4)")
      .bind(await sha256Hex(token), String(user.id), now, now + SESSION_MS),
    env.DB.prepare("DELETE FROM sessions WHERE expires < ?1").bind(now),
    env.DB.prepare("UPDATE auth_pending SET token = ?2 WHERE state = ?1").bind(state, token),
  ]);
  const name = user.global_name || user.username || "you";
  return page("You're signed in to Hippo", "Welcome, " + name + ". You can close this tab and go back to Hippo.", 200);
}

async function authPoll(request, env) {
  let body;
  try {
    body = await request.json();
  } catch {
    return text("bad request", 400);
  }
  const state = String(body.state || "");
  const verifier = String(body.verifier || "");
  if (!AUTH_STATE.test(state) || !/^[A-Za-z0-9_-]{43,128}$/.test(verifier)) return text("bad request", 400);
  const pending = await env.DB.prepare("SELECT challenge, token, created FROM auth_pending WHERE state = ?1").bind(state).first();
  if (!pending || pending.created < Date.now() - AUTH_PENDING_MS) return text("expired", 410);
  const challenge = b64url(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier))));
  if (challenge !== pending.challenge) return text("wrong verifier", 403);
  if (!pending.token) return text("waiting", 202, { "Cache-Control": "no-store" });
  await env.DB.prepare("DELETE FROM auth_pending WHERE state = ?1").bind(state).run();
  const account = await accountForToken(pending.token, env);
  return json({ token: pending.token, account: publicAccount(account) });
}

async function authSignOut(request, env) {
  const token = bearer(request);
  if (token) await env.DB.prepare("DELETE FROM sessions WHERE token_hash = ?1").bind(await sha256Hex(token)).run();
  return text("signed out");
}

async function me(request, env) {
  const account = await sessionAccount(request, env);
  if (!account) return text("not signed in", 401);
  return json(publicAccount(account));
}

function bearer(request) {
  const header = request.headers.get("Authorization") || "";
  const m = header.match(/^Bearer ([A-Za-z0-9_-]{20,128})$/);
  return m ? m[1] : null;
}

async function sessionAccount(request, env) {
  const token = bearer(request);
  return token ? await accountForToken(token, env) : null;
}

async function accountForToken(token, env) {
  return await env.DB.prepare(
    "SELECT a.discord_id, a.username, a.global_name, a.avatar FROM sessions s JOIN accounts a ON a.discord_id = s.discord_id " +
      "WHERE s.token_hash = ?1 AND s.expires >= ?2",
  ).bind(await sha256Hex(token), Date.now()).first();
}

function publicAccount(a) {
  if (!a) return null;
  return {
    id: a.discord_id,
    username: a.username,
    name: a.global_name || a.username,
    avatar: a.avatar ? "https://cdn.discordapp.com/avatars/" + a.discord_id + "/" + a.avatar + ".png?size=128" : null,
  };
}

async function sha256Hex(textValue) {
  const d = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(textValue)));
  return [...d].map((b) => b.toString(16).padStart(2, "0")).join("");
}

function b64url(bytes) {
  let s = "";
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function json(value, status = 200) {
  return new Response(JSON.stringify(value), { status, headers: { "Content-Type": "application/json", "Cache-Control": "no-store" } });
}

function page(title, message, status) {
  const esc = (v) => String(v).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const html =
    "<!DOCTYPE html><html><head><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>" +
    esc(title) +
    "</title><style>body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0b0d;color:#eee;font:16px system-ui,sans-serif}" +
    "main{max-width:420px;padding:32px;text-align:center}h1{font-size:22px;color:#a99bc4;margin:0 0 12px}p{color:#bbb;margin:0}</style></head>" +
    "<body><main><h1>" + esc(title) + "</h1><p>" + esc(message) + "</p></main></body></html>";
  return new Response(html, { status, headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" } });
}

function text(body, status = 200, headers = {}) {
  return new Response(body, { status, headers: { "Content-Type": "text/plain", ...headers } });
}

// ---- Friend proxy ("Share my connection") ----
// A host's game registers its invite lookup code here with a signed request and re-sends it every
// few minutes. Friends look the code up to find where to connect. The secret half of the invite
// never reaches this server: the host's game checks it itself.
const PROXY_TTL_MS = 10 * 60 * 1000;
const PROXY_CODE = /^[A-Z0-9]{8}$/;

function publicIPv4(addr) {
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(String(addr || ""));
  if (!m) return false;
  const [a, b] = [Number(m[1]), Number(m[2])];
  if ([m[1], m[2], m[3], m[4]].some((x) => Number(x) > 255)) return false;
  if (a === 10 || a === 127 || a === 0 || a >= 224) return false;
  if (a === 172 && b >= 16 && b <= 31) return false;
  if (a === 192 && b === 168) return false;
  if (a === 169 && b === 254) return false;
  if (a === 100 && b >= 64 && b <= 127) return false;
  return true;
}

async function proxyHost(request, env) {
  const body = new Uint8Array(await request.arrayBuffer());
  const id = await verify(request, "/proxy/host", body, env);
  if (!id) return text("could not confirm your Minecraft account", 401);
  let info;
  try {
    info = JSON.parse(new TextDecoder().decode(body));
  } catch (e) {
    return text("bad request", 400);
  }
  const code = String(info.code || "");
  const port = Number(info.port);
  if (!PROXY_CODE.test(code) || !Number.isInteger(port) || port < 1024 || port > 65535) return text("bad request", 400);
  const name = String(info.name || "").replace(/[^A-Za-z0-9_]/g, "").slice(0, 16) || "a friend";
  const seen = request.headers.get("CF-Connecting-IP") || "";
  const addr = publicIPv4(info.addr) ? info.addr : seen;
  if (!addr) return text("could not tell your address", 400);
  const now = Date.now();
  await env.DB.prepare("DELETE FROM proxy_hosts WHERE updated < ?1").bind(now - PROXY_TTL_MS).run();
  const taken = await env.DB.prepare("SELECT owner FROM proxy_hosts WHERE code = ?1").bind(code).first();
  if (taken && taken.owner !== id) return text("that invite code is taken, make a new one", 409);
  await env.DB.batch([
    env.DB.prepare("DELETE FROM proxy_hosts WHERE owner = ?1 AND code != ?2").bind(id, code),
    env.DB.prepare(
      "INSERT INTO proxy_hosts (code, owner, name, addr, port, updated) VALUES (?1, ?2, ?3, ?4, ?5, ?6) " +
        "ON CONFLICT(code) DO UPDATE SET name = ?3, addr = ?4, port = ?5, updated = ?6"
    ).bind(code, id, name, addr, port, now),
  ]);
  return text(addr + " " + port);
}

async function proxyStop(request, env) {
  const id = await verify(request, "/proxy/stop", new Uint8Array(await request.arrayBuffer()), env);
  if (!id) return text("could not confirm your Minecraft account", 401);
  await env.DB.prepare("DELETE FROM proxy_hosts WHERE owner = ?1").bind(id).run();
  return text("stopped");
}

async function proxyLookup(code, env) {
  const row = await env.DB.prepare("SELECT addr, port, name FROM proxy_hosts WHERE code = ?1 AND updated >= ?2")
    .bind(code, Date.now() - PROXY_TTL_MS)
    .first();
  if (!row) return text("not hosting", 404, { "Cache-Control": "no-store" });
  return text(row.addr + " " + row.port + " " + row.name, 200, { "Cache-Control": "no-store" });
}
