// Hippo Client presence server: lets Hippo players see each other's hippo badge.
//
// Runs free on Cloudflare Workers with a D1 database. Each game POSTs its Minecraft UUID to
// /beat once a minute and gets back the UUIDs of everyone seen in the last few minutes, one
// per line. It stores nothing else: just an ID and when it was last seen.
//
// Setup: the database "hippo" and its tables already exist on G's Cloudflare account.
//   1. dash.cloudflare.com > Workers & Pages > Create > Worker, name it hippo, Deploy
//   2. Edit code, replace everything with this file, Deploy
//   3. Settings > Bindings > Add > D1 database, variable name DB, pick "hippo", save
//   4. Send the worker's URL (https://hippo.<you>.workers.dev) so it goes in the client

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
