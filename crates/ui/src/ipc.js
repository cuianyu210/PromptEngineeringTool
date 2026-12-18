// All native traffic crosses this boundary. Never persist API keys in the browser.
export function isNative() { return typeof globalThis.__TAURI__?.core?.invoke === "function"; }

export async function invoke(command, json) {
  const args = JSON.parse(json);
  if (isNative()) {
    const result = await globalThis.__TAURI__.core.invoke(command, args);
    return JSON.stringify(result ?? null);
  }
  // Browser preview is explicit: no simulated AI, direct provider calls, or secret storage.
  switch (command) {
    case "list_providers":
    case "list_history": return "[]";
    case "get_settings": {
      let settings = { theme: "system", history: true, active_id: "", model: "" };
      try { settings = { ...settings, ...JSON.parse(localStorage.getItem("forge-preview-settings") || "{}") }; } catch { /* optional preference */ }
      return JSON.stringify(settings);
    }
    case "save_settings":
      try { localStorage.setItem("forge-preview-settings", JSON.stringify(args.data)); } catch { /* in-memory UI remains usable */ }
      return "null";
    case "copy_text": await navigator.clipboard.writeText(args.data); return "null";
    default: throw "当前为浏览器预览。请在桌面应用中连接模型，使用真实生成与配置存储。";
  }
}

let unlisten;
export async function listenDeltas(callback) {
  if (unlisten) unlisten();
  if (!isNative()) return;
  unlisten = await globalThis.__TAURI__.event.listen("prompt-delta", event => callback(JSON.stringify(event.payload)));
}

const media = globalThis.matchMedia?.("(prefers-color-scheme: dark)");
let chosenTheme = "system";
function updateTheme() {
  document.documentElement.dataset.theme = chosenTheme === "system" ? (media?.matches ? "dark" : "light") : chosenTheme;
  document.documentElement.style.colorScheme = document.documentElement.dataset.theme;
}
export function applyTheme(theme) {
  chosenTheme = ["system", "light", "dark"].includes(theme) ? theme : "system";
  updateTheme();
}
media?.addEventListener("change", () => { if (chosenTheme === "system") updateTheme(); });

let shortcutHandler, dismissTimer, dispatch;
export function scheduleDismiss(error) {
  clearTimeout(dismissTimer);
  dismissTimer = setTimeout(() => dispatch?.("dismiss"), error ? 6500 : 2700);
}
export function toEditor() {
  requestAnimationFrame(() => {
    window.scrollTo(0, 0);
    document.getElementById('prompt-input')?.focus({preventScroll: true});
  });
}
export function revealResult() {
  requestAnimationFrame(() => {
    if (document.querySelector('[role="dialog"]')) return;
    const result = document.querySelector('.result-card');
    if (!result) return;
    const body = result.querySelector('.result-content');
    if (body) body.scrollTop = 0;
    const r = result.getBoundingClientRect();
    if (r.top < 0 || r.bottom > innerHeight - (innerWidth <= 760 ? 68 : 0)) {
      result.scrollIntoView({ block: 'start' });
    }
  });
}
export function bindShortcuts(callback) {
  dispatch = callback;
  if (shortcutHandler) document.removeEventListener("keydown", shortcutHandler);
  shortcutHandler = event => {
    if (event.isComposing) return;
    if (event.key === "Escape") callback("escape");
    const editing = ["INPUT", "TEXTAREA", "SELECT"].includes(event.target?.tagName) || event.target?.isContentEditable;
    if (event.key.toLowerCase() === "n" && !editing && !event.ctrlKey && !event.metaKey && !event.altKey) callback("new");
    if (!(event.ctrlKey || event.metaKey)) return;
    if (event.key === "Enter") { event.preventDefault(); callback("generate"); }
    if (event.shiftKey && event.key.toLowerCase() === "c") { event.preventDefault(); callback("copy"); }
    if (event.key === ",") { event.preventDefault(); callback("settings"); }
  };
  document.addEventListener("keydown", shortcutHandler);
  setupDialogs();
}

let dialogObserver;
function setupDialogs() {
  if (dialogObserver || typeof MutationObserver === "undefined") return;
  let activeDialog = null;
  let previousFocus = null;
  dialogObserver = new MutationObserver(() => {
    const dialog = document.querySelector('[role="dialog"]');
    if (dialog === activeDialog) return;
    if (dialog) {
      previousFocus = document.activeElement;
      activeDialog = dialog;
      document.body.style.overflow = "hidden";
      dialog.focus({preventScroll:true});
    } else {
      activeDialog = null;
      document.body.style.overflow = "";
      if (previousFocus?.isConnected) previousFocus.focus({preventScroll:true});
    }
  });
  dialogObserver.observe(document.body, { childList: true, subtree: true });
  document.addEventListener("keydown", event => {
    if (event.key !== "Tab" || !activeDialog) return;
    const focusable = [...activeDialog.querySelectorAll('button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), summary, [tabindex="0"]')]
      .filter(element => element.getClientRects().length > 0);
    const first = focusable[0], last = focusable.at(-1);
    if (!first) { event.preventDefault(); activeDialog.focus(); return; }
    if (event.shiftKey && (document.activeElement === first || document.activeElement === activeDialog)) { event.preventDefault(); last.focus(); }
    else if (!event.shiftKey && (document.activeElement === last || document.activeElement === activeDialog)) { event.preventDefault(); first.focus(); }
  });
}
export function confirmAction(message) { return globalThis.confirm(message); }
export function formatDate(seconds) { return new Intl.DateTimeFormat("zh-CN", { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }).format(new Date(seconds * 1000)); }
