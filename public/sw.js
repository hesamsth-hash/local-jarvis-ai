// JARVIS offline shell service worker (production only — see src/lib/pwa.ts).
// Caches the built app shell so the PWA opens without a network. Never touches
// cross-origin requests (Convex, models, fonts) or the /api/ prefix.
//
// Update safety: the shell cache is versioned by name, navigations are fetched
// with `cache: "no-store"` and the cache is only a fallback when the network is
// gone, and activating a worker drops every older shell cache. Without that, a
// freshly installed build is handed the previous build's index.html, which asks
// for hashed assets the new build no longer ships — the asset request falls back
// to index.html, the bundle parses HTML as JS and the window stays blank.
const CACHE = "jarvis-v2";
const CORE = ["/", "/index.html"];

self.addEventListener("install", (event) => {
  event.waitUntil(
    (async () => {
      const cache = await caches.open(CACHE);
      await Promise.all(
        CORE.map(async (url) => {
          try {
            // "reload" bypasses the HTTP cache so a stale shell is not re-cached
            const res = await fetch(new Request(url, { cache: "reload" }));
            if (res.ok) await cache.put(url, res);
          } catch {
            // offline during install: the fetch handler fills the cache later
          }
        }),
      );
      await self.skipWaiting();
    })(),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      const keys = await caches.keys();
      await Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k)));
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("fetch", (event) => {
  const req = event.request;
  if (req.method !== "GET") return;
  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return; // never touch cross-origin
  if (url.pathname.startsWith("/api/")) return;

  // Navigations: always ask the network first, and never let the HTTP cache
  // answer — the shell embeds the asset hashes of one specific build.
  if (req.mode === "navigate" || req.destination === "document") {
    event.respondWith(
      (async () => {
        try {
          const res = await fetch(new Request(req, { cache: "no-store" }));
          if (res && res.ok) {
            const copy = res.clone();
            const cache = await caches.open(CACHE);
            void cache.put("/index.html", copy);
          }
          return res;
        } catch {
          const cached =
            (await caches.match(req)) || (await caches.match("/index.html"));
          return cached || Response.error();
        }
      })(),
    );
    return;
  }

  // Everything else: network first, cache the result, fall back to the cache.
  event.respondWith(
    fetch(req)
      .then((res) => {
        if (
          res.ok &&
          (req.destination === "script" || req.destination === "style")
        ) {
          const copy = res.clone();
          caches.open(CACHE).then((c) => c.put(req, copy));
        }
        return res;
      })
      .catch(() => caches.match(req)),
  );
});
