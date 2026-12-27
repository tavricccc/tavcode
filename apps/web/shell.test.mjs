import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";

test("shell checks share downloads, repair missing files and keep the last working version offline", async () => {
  const handlers = {};
  const files = new Map();
  const preload = '<link rel="modulepreload" href="/assets/react.js">';
  let html = preload + '<script src="/assets/one.js"></script>';
  let requests = 0;
  let unavailable = false;
  const downloads = [];
  const cache = {
    match: path => files.get(path)?.clone(),
    keys: () => [...files.keys()].map(path => ({ url: new URL(path, "http://local").href })),
    addAll(paths) {
      if (unavailable) throw Error("offline");
      downloads.push(...paths);
      for (const path of paths) files.set(path, new Response("asset"));
    },
    put: (path, response) => files.set(path, response),
    delete: key => files.delete(new URL(key.url).pathname),
  };
  const messages = [];
  const client = { postMessage: message => messages.push(message) };
  runInNewContext(readFileSync(new URL("./public/sw.js", import.meta.url), "utf8"), {
    URL, AbortSignal, caches: { open: () => cache, match: cache.match },
    fetch: async () => { requests++; return new Response(html); },
    self: { addEventListener: (event, handler) => { handlers[event] = handler; }, clients: { matchAll: () => [client] } },
  });
  function check() {
    let ready;
    handlers.message({ source: client, data: { type: "CHECK_UPDATE", running: "/assets/one.js" },
      waitUntil: promise => { ready = promise; } });
    return ready;
  }
  await Promise.all([check(), check()]);
  assert.equal(requests, 1);
  assert.deepEqual(downloads, ["/assets/one.js", "/assets/react.js", "/manifest.json", "/fonts/fonts.css"]);
  await check();
  assert.equal(downloads.length, 4);
  files.delete("/assets/one.js");
  await check();
  assert.deepEqual(downloads.slice(4), ["/assets/one.js"]);
  html = preload + '<script src="/assets/two.js"></script>';
  unavailable = true;
  await check();
  assert.match(await cache.match("/").text(), /one.js/);
  assert.ok(files.has("/assets/one.js"));
  unavailable = false;
  await check();
  assert.equal(messages.length, 1);
  assert.equal(downloads.filter(path => path === "/assets/react.js").length, 1);
  assert.ok(files.has("/assets/react.js"));
  assert.equal(files.has("/assets/one.js"), false);
  assert.match(await cache.match("/").text(), /two.js/);
});
