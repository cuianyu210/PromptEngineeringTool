import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const listeners = new Map();
const storage = new Map();
let dark = false;
const media = { get matches() { return dark; }, addEventListener(_, callback) { this.change = callback; } };
globalThis.matchMedia = () => media;
globalThis.document = {
  documentElement: { dataset: {}, style: {} },
  addEventListener(event, callback) { listeners.set(event, callback); },
  removeEventListener(event) { listeners.delete(event); },
};
globalThis.localStorage = { getItem: key => storage.get(key) ?? null, setItem: (key, value) => storage.set(key, value) };
const source = await readFile(new URL("../src/ipc.js", import.meta.url), "utf8");
const bridge = await import(`data:text/javascript;base64,${Buffer.from(source).toString("base64")}`);

beforeEach(() => { delete globalThis.__TAURI__; storage.clear(); });

test("all 16 native commands preserve exact argument envelopes and terminal responses", async () => {
  const samples = {
    generate_prompt: { request_id: "r1", action: "Generate" }, refine_prompt: { action: "Revise" },
    cancel_generation: "r1", list_providers: undefined, save_provider: { provider: { id: "p" }, secrets: null },
    test_connection: { provider: {} }, list_models: { provider: {} }, delete_provider: "p",
    get_settings: undefined, save_settings: { theme: "dark", history: true, active_id: "p", model: "m" },
    list_history: "query", restore_version: [42, 1], toggle_favorite: 42, delete_history: 42,
    clear_history: undefined, copy_text: "你好 <script>not html</script>",
  };
  for (const [command, data] of Object.entries(samples)) {
    const args = data === undefined ? {} : { data };
    globalThis.__TAURI__ = { core: { invoke: async (actualCommand, actualArgs) => {
      assert.equal(actualCommand, command); assert.deepEqual(actualArgs, args);
      return command === "generate_prompt" ? { text: "terminal full text", history_id: 42, warning: null } : null;
    } } };
    const result = await bridge.invoke(command, JSON.stringify(args));
    assert.deepEqual(JSON.parse(result), command === "generate_prompt" ? { text: "terminal full text", history_id: 42, warning: null } : null);
  }
});

test("native Chinese errors are preserved rather than converted to success", async () => {
  globalThis.__TAURI__ = { core: { invoke: async () => { throw "连接超时"; } } };
  await assert.rejects(bridge.invoke("generate_prompt", '{"data":{}}'), error => error === "连接超时");
});

test("delta subscription forwards only event payload and disposes old listener", async () => {
  let callback, disposed = 0;
  globalThis.__TAURI__ = { core: { invoke() {} }, event: { listen: async (name, fn) => {
    assert.equal(name, "prompt-delta"); callback = fn; return () => disposed++;
  } } };
  const payloads = [];
  await bridge.listenDeltas(value => payloads.push(JSON.parse(value)));
  callback({ payload: { request_id: "r1", text: "增量" }, id: 8 });
  assert.deepEqual(payloads, [{ request_id: "r1", text: "增量" }]);
  await bridge.listenDeltas(() => {});
  assert.equal(disposed, 1);
});

test("browser preview does not fabricate providers, history or model responses", async () => {
  assert.equal(bridge.isNative(), false);
  assert.deepEqual(JSON.parse(await bridge.invoke("list_providers", "{}")), []);
  assert.deepEqual(JSON.parse(await bridge.invoke("list_history", '{"data":""}')), []);
  await assert.rejects(bridge.invoke("generate_prompt", '{"data":{}}'), error => String(error).includes("浏览器预览"));
  await assert.rejects(bridge.invoke("save_provider", '{"data":{"secrets":{"key":"secret"}}}'));
  assert.equal(storage.size, 0);
});

test("only nonsecret preview preferences are persisted", async () => {
  const settings = { theme: "dark", history: false, active_id: "", model: "" };
  assert.equal(await bridge.invoke("save_settings", JSON.stringify({ data: settings })), "null");
  assert.deepEqual(JSON.parse(await bridge.invoke("get_settings", "{}")), settings);
  storage.set("forge-preview-settings", "broken json");
  assert.equal(JSON.parse(await bridge.invoke("get_settings", "{}")).theme, "system");
});

test("theme supports light, dark and live system changes", () => {
  bridge.applyTheme("light"); assert.equal(document.documentElement.dataset.theme, "light");
  bridge.applyTheme("dark"); assert.equal(document.documentElement.dataset.theme, "dark");
  dark = false; bridge.applyTheme("system"); assert.equal(document.documentElement.dataset.theme, "light");
  dark = true; media.change(); assert.equal(document.documentElement.dataset.theme, "dark");
  bridge.applyTheme("light"); media.change(); assert.equal(document.documentElement.dataset.theme, "light");
});

test("shortcuts support Windows and macOS without breaking IME or normal typing", () => {
  const calls = [];
  bridge.bindShortcuts(value => calls.push(value));
  const fire = event => listeners.get("keydown")({ key: "Enter", preventDefault() {}, target: { tagName: "TEXTAREA" }, ...event });
  fire({ ctrlKey: true }); fire({ metaKey: true });
  fire({ key: "C", ctrlKey: true, shiftKey: true });
  fire({ key: ",", metaKey: true }); fire({ key: "Escape" });
  fire({ ctrlKey: true, isComposing: true }); fire({ key: "n" });
  fire({ key: "n", target: { tagName: "BODY" } });
  assert.deepEqual(calls, ["generate", "generate", "copy", "settings", "escape", "new"]);
});

test("timestamps are interpreted as Unix seconds", () => {
  const formatted = bridge.formatDate(1_700_000_000);
  assert.match(formatted, /11/);
  assert.ok(formatted.length > 6);
});

test("clipboard uses browser clipboard only for explicit copy_text", async () => {
  let copied;
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: { clipboard: { writeText: async text => { copied = text; } } } });
  await bridge.invoke("copy_text", JSON.stringify({ data: "原样复制\n# Heading" }));
  assert.equal(copied, "原样复制\n# Heading");
});
