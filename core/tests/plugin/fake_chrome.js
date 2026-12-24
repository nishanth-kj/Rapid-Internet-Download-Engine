// A fake `chrome` API, enough to run browser/chrome/*.js outside a browser.
// Records what the extension did (tabs opened, downloads cancelled, notifications).
const fs = require("fs");
const path = require("path");
const vm = require("vm");

const EXTENSION_DIR = path.join(__dirname, "..", "..", "..", "browser", "chrome");

function event() {
  const listeners = [];
  return {
    addListener: (fn) => listeners.push(fn),
    fire: (...args) => listeners.map((fn) => fn(...args)),
  };
}

// chrome.storage areas work with callbacks and with promises.
function storageArea(data, onChange) {
  const reply = (value, cb) => (cb ? void queueMicrotask(() => cb(value)) : Promise.resolve(value));
  return {
    data,
    get(defaults, cb) {
      const out = {};
      const keys = typeof defaults === "string" ? { [defaults]: undefined } : defaults;
      for (const k of Object.keys(keys)) out[k] = k in data ? structuredClone(data[k]) : keys[k];
      return reply(out, cb);
    },
    set(values, cb) {
      Object.assign(data, JSON.parse(JSON.stringify(values)));
      onChange(values);
      return reply(undefined, cb);
    },
    remove(keys, cb) {
      for (const k of [].concat(keys)) delete data[k];
      return reply(undefined, cb);
    },
  };
}

function fakeChrome({ local = {}, cookies = [], pageLinks = [], tabs = [], failTabs = false } = {}) {
  const calls = { tabs: [], removedTabs: [], cancelled: [], erased: [], notes: [], badges: [], menus: [], scripts: [], optionsOpened: 0 };
  const onChanged = event();
  const chrome = {
    calls,
    runtime: {
      lastError: undefined,
      onInstalled: event(),
      onMessage: event(),
      openOptionsPage: () => calls.optionsOpened++,
    },
    storage: {
      local: storageArea({ ...local }, (v) => onChanged.fire(v, "local")),
      session: storageArea({}, (v) => onChanged.fire(v, "session")),
      onChanged,
    },
    action: {
      setBadgeText: (o, cb) => { calls.badges.push(o); if (cb) cb(); },
      setBadgeBackgroundColor: (o, cb) => cb && cb(),
    },
    webRequest: { onHeadersReceived: event() },
    tabs: {
      onUpdated: event(),
      onRemoved: event(),
      query: async () => tabs,
      create(options, cb) {
        if (failTabs) {
          chrome.runtime.lastError = { message: "no tab" };
          cb(undefined);
          chrome.runtime.lastError = undefined;
          return;
        }
        calls.tabs.push(options);
        cb({ id: 100 + calls.tabs.length });
      },
      remove: (id, cb) => { calls.removedTabs.push(id); if (cb) cb(); },
    },
    contextMenus: { create: (m) => calls.menus.push(m), onClicked: event() },
    cookies: { getAll: (_q, cb) => cb(cookies) },
    downloads: {
      onCreated: event(),
      cancel: (id, cb) => { calls.cancelled.push(id); cb(); },
      erase: (q) => calls.erased.push(q.id),
    },
    notifications: { create: (n) => calls.notes.push(n) },
    scripting: {
      executeScript: (o, cb) => { calls.scripts.push(o); cb(pageLinks.length ? [{ result: pageLinks }] : []); },
    },
  };
  return chrome;
}

// Loads one of the extension's scripts as its own global scope.
function load(file, globals) {
  const context = vm.createContext({ URL, console, queueMicrotask, setTimeout: (fn) => (fn(), 0), clearTimeout() {}, ...globals });
  const full = path.join(EXTENSION_DIR, file);
  vm.runInContext(fs.readFileSync(full, "utf8"), context, { filename: full });
  return context;
}

// Lets queued promises and callbacks finish.
const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

// Sends a message like a popup or page would and returns the reply.
function send(chrome, request, sender = {}) {
  return new Promise((resolve) => {
    // Copied, as the browser does: objects never cross between scripts.
    const kept = chrome.runtime.onMessage.fire(request, sender, (reply) => resolve(JSON.parse(JSON.stringify(reply))));
    if (!kept.includes(true)) setTimeout(resolve, 20);
  });
}

// What an idr:// address carries, read the way the desktop app reads it.
function decode(idr) {
  const [url, ...rest] = idr.replace(/^idr:\/\//, "").split("&");
  const out = { url: decodeURIComponent(url) };
  for (const part of rest) {
    const at = part.indexOf("=");
    out[part.slice(0, at)] = decodeURIComponent(part.slice(at + 1));
  }
  return out;
}

module.exports = { fakeChrome, load, settle, send, decode, EXTENSION_DIR };
