// Exercise the generated explorer in a DOM stub with controlled response timing.
const assert = require('node:assert/strict');
const vm = require('node:vm');
const script = require('node:fs').readFileSync(process.argv[2], 'utf8');
function page() {
  const elements = {};
  const stub = id => ({ id, textContent: '', className: '', style: {}, children: [],
                        listeners: {},
                        appendChild(child) { this.children.push(child); },
                        setAttribute(name, value) { this[name] = String(value); },
                        addEventListener(type, handler) { this.listeners[type] = handler; },
                        classList: { add() {}, remove() {} } });
  const requests = [];
  const context = vm.createContext({
    AbortController, setTimeout, location: { hash: '' },
    document: { getElementById: id => (elements[id] ||= stub(id)), createElement: () => stub(''),
                querySelectorAll: () => [] },
    fetch: (url, options) => new Promise((resolve, reject) => requests.push({ url, options, resolve, reject })),
  });
  vm.runInContext(script, context);
  assert.equal(vm.runInContext('count(buildTree(["sdk/constructor", "__proto__/toString"]))', context), 2);
  return { requests, load: path => context.load(path, stub('')),
           view: () => [elements.path.textContent, elements.content.textContent] };
}
const tick = () => new Promise(done => setTimeout(done, 0));
const ok = text => ({ ok: true, status: 200, text: async () => text });
const failed = status => ({ ok: false, status, text: async () => '' });
(async () => {
  const races = {};
  let p = page();
  p.load('docs/b.txt'); p.load('docs/c.md');
  p.requests[1].resolve(ok('text of c.md')); await tick();
  p.requests[0].resolve(ok('text of b.txt')); await tick();
  races.older_response = p.view();
  p = page();
  let finishBody;
  p.load('docs/b.txt'); p.load('docs/c.md');
  p.requests[0].resolve({ ok: true, status: 200, text: () => new Promise(done => { finishBody = done; }) });
  await tick();
  p.requests[1].resolve(ok('text of c.md')); await tick();
  finishBody('late text of b.txt'); await tick();
  races.older_late_body = p.view();
  p = page();
  p.load('docs/b.txt'); p.load('docs/c.md');
  p.requests[1].resolve(ok('text of c.md')); await tick();
  p.requests[0].resolve(failed(500)); await tick();
  races.older_http_error = p.view();
  p = page();
  p.load('docs/d.md'); p.load('docs/e.md');
  p.requests[0].reject(new Error('late failure')); await tick();
  const pending = p.view();
  p.requests[1].resolve(failed(404)); await tick();
  races.older_failure_then_newest_error = [pending, p.view()[1].split('\n').slice(0, 2)];
  p = page();
  p.load('docs/b.txt'); p.load('docs/c.md'); p.load('docs/d.md');
  races.superseded_requests_abort = p.requests.map(r => Boolean(r.options && r.options.signal && r.options.signal.aborted));
  assert.deepEqual(races, {
    "older_response": [
      "docs/c.md",
      "text of c.md"
    ],
    "older_late_body": [
      "docs/c.md",
      "text of c.md"
    ],
    "older_http_error": [
      "docs/c.md",
      "text of c.md"
    ],
    "older_failure_then_newest_error": [
      [
        "docs/e.md",
        "loading…"
      ],
      [
        "could not load docs/e.md",
        "Error: HTTP 404"
      ]
    ],
    "superseded_requests_abort": [
      true,
      true,
      false
    ]
  });
})();
