// A tiny page: just the DOM calls popup.js, options.js and content.js make.
class Element {
  constructor(tag = "div") {
    Object.assign(this, { tagName: tag.toUpperCase(), children: [], handlers: {}, style: {}, attributes: {}, value: "", checked: false, className: "", isConnected: false, parts: {}, box: null });
    const names = new Set();
    this.classList = { add: (c) => names.add(c), remove: (c) => names.delete(c), contains: (c) => names.has(c) };
  }
  get textContent() { return (this.own || "") + this.children.map((c) => c.textContent).join(""); }
  set textContent(v) { this.children = []; this.own = String(v); }
  appendChild(c) { this.children.push(c); c.isConnected = true; return c; }
  setAttribute(k, v) { this.attributes[k] = v; }
  focus() {}
  addEventListener(type, fn) { (this.handlers[type] ||= []).push(fn); }
  async fire(type, event = {}) {
    const e = { target: this, preventDefault() {}, stopPropagation() {}, composedPath: () => [this], ...event };
    for (const fn of this.handlers[type] || []) await fn(e);
  }
  click(event) { return this.fire("click", event); }
  attachShadow() { return (this.shadow = new Element()); }
  querySelector(sel) { return (this.parts[sel] ||= new Element()); }
  querySelectorAll() { return []; }
  getBoundingClientRect() { return this.box || { left: 0, top: 100, right: 640, bottom: 460, width: 640, height: 360 }; }
  // Every descendant (and itself) with this text, for finding buttons.
  find(text) {
    if (!this.children.length && this.own === text) return this;
    for (const c of this.children) { const hit = c.find(text); if (hit) return hit; }
    return null;
  }
}

function fakePage() {
  const byId = {};
  const document = new Element("document");
  Object.assign(document, {
    documentElement: new Element("html"),
    getElementById: (id) => (byId[id] ||= new Element()),
    createElement: (tag) => new Element(tag),
    createTextNode: (text) => Object.assign(new Element("text"), { own: String(text) }),
  });
  return { document, $: document.getElementById };
}

module.exports = { Element, fakePage };
