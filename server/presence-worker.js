// Hippo Client presence server: lets Hippo players see each other's hippo badge.
//
// Runs free on Cloudflare Workers with a D1 database. Each game POSTs its Minecraft UUID to
// /beat once a minute and gets back the UUIDs of everyone seen in the last few minutes, one
// per line. It stores nothing else: just an ID and when it was last seen.
//
// Setup (about 5 minutes, free):
//   1. Sign up at dash.cloudflare.com
//   2. Storage & Databases > D1 > Create database, name it hippo-presence
//   3. In its Console, run:
//        CREATE TABLE presence (id TEXT PRIMARY KEY, seen INTEGER NOT NULL);
//   4. Workers & Pages > Create > Worker, paste this file in and Deploy
//   5. In the worker: Settings > Bindings > Add > D1 database, variable name DB,
//      pick hippo-presence, then Deploy again
//   6. Send the worker's URL (https://<name>.<you>.workers.dev) so it goes in the client

const SEEN_FOR_MS = 3 * 60 * 1000;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname !== "/beat" || request.method !== "POST") {
      return new Response("Hippo Client presence", { status: 404 });
    }

    const id = (await request.text()).trim().toLowerCase();
    if (!UUID.test(id)) return new Response("bad id", { status: 400 });

    const now = Date.now();
    await env.DB.batch([
      env.DB.prepare(
        "INSERT INTO presence (id, seen) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET seen = ?2",
      ).bind(id, now),
      // Players who stopped playing drop out on their own
      env.DB.prepare("DELETE FROM presence WHERE seen < ?1").bind(now - SEEN_FOR_MS),
    ]);
    const { results } = await env.DB.prepare("SELECT id FROM presence").all();

    return new Response(results.map((row) => row.id).join("\n"), {
      headers: { "Content-Type": "text/plain", "Cache-Control": "no-store" },
    });
  },
};
