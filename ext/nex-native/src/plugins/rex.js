// The `rex` API for Rex plugins, on Nex, in JavaScript (QuickJS with JIT).
// Rex plugins register actions and keys, show pickers, open windows and
// splits, and run programs. This prelude offers those calls to JavaScript
// code: actions, binds, pickers, sessions,
// blocks, programs, events and timers. What Nex has no counterpart for
// answers `"Nex does not support …"`, as a refused Rex call does.
//
// Modules are CommonJS: `module.exports = { setup(options, ctx) { … } }`,
// `require("plugins.<id>")`, `require("./lib/foo")`. The config file is
// `init.js`; plugins live in `plugins/<id>/init.js` or `plugins/<id>.js`.

const N = __nex;
__nex = undefined;

// Files: the folder API plugins need, on the machine Nex runs on.
globalThis.fs = {
  read: function (path) {
    const text = N.read(String(path));
    return text === undefined || text === null ? undefined : text;
  },
  write: function (path, text) {
    N.write(String(path), String(text));
    return true;
  },
  append: function (path, text) {
    N.append(String(path), String(text));
    return true;
  },
  mkdir: function (path) {
    N.mkdir(String(path));
    return true;
  },
  remove: function (path) {
    N.remove(String(path));
    return true;
  },
  rename: function (from, to) {
    N.rename(String(from), String(to));
    return true;
  },
  list: function (path) {
    const names = N.list(String(path));
    return names === undefined || names === null ? [] : names;
  },
  exists: function (path) {
    return !!N.exists(String(path));
  },
  isDir: function (path) {
    return !!N.is_dir(String(path));
  },
  mtime: function (path) {
    const t = N.mtime(String(path));
    return t === undefined || t === null ? undefined : t;
  },
};

// `process.env` for JS code that reads the environment.
globalThis.process = {
  env: new Proxy(
    {},
    {
      get: function (_, name) {
        if (typeof name !== "string") return undefined;
        const v = N.env(name);
        return v === undefined || v === null ? undefined : v;
      },
    }
  ),
};

const rex = { version: "1.0.1", app: "nex", json: {}, ui: {}, session: {}, layout: {}, block: {}, client: {} };

const STOP = new Error("rex.stop works only in an action");

function errorMessage(e) {
  if (e && typeof e === "object" && typeof e.message === "string") return e.message;
  return String(e);
}

function pluginOf() {
  // The calling code's file, not the module running now: a plugin's setup
  // may be called from init.js and still registers under the plugin's name.
  const stack = String(new Error().stack || "");
  for (const line of stack.split("\n")) {
    const m = line.match(/[\/\\]plugins[\/\\]([^\/\\]+)[\/\\]/) || line.match(/[\/\\]plugins[\/\\]([^\/\\:)]+)\.js/);
    if (m) return m[1];
  }
  const top = __nex_module_stack[__nex_module_stack.length - 1];
  const src = top ? top.path : "";
  const base = src.match(/([^\/\\]+)$/);
  return base ? base[1] : "init.js";
}

const actions = new Map();
const order = [];
const binds = [];

function rexAction(spec) {
  if (!spec || typeof spec !== "object" || typeof spec.name !== "string" || typeof spec.run !== "function") {
    throw new Error('rex.action needs { name: "…", run: function(ctx, args) { … } }');
  }
  if (!actions.has(spec.name)) order.push(spec.name);
  actions.set(spec.name, { spec: spec, plugin: pluginOf() });
}

let anonymous = 0;
function rexBind(key, target) {
  if (typeof key !== "string") throw new Error('rex.bind needs a key such as "alt+cmd+g"');
  if (typeof target === "function") {
    anonymous += 1;
    const name = "__bind" + anonymous;
    actions.set(name, { spec: { name: name, run: target }, plugin: pluginOf(), hidden: true });
    order.push(name);
    target = name;
  }
  binds.push({ key: key, action: target });
}

function rexLog(level, message) {
  N.log(String(level), message === undefined || message === null ? "" : String(message));
}

rex.action = rexAction;
rex.bind = rexBind;
rex.log = rexLog;

rex.json.encode = function (value) {
  return N.json_encode(value);
};
rex.json.decode = function (text) {
  return N.json_decode(String(text));
};

// The app's answer to a host call: { value } or { error }.
function hostCall(kind, params) {
  return N.host(kind, params || {});
}

function hostValue(kind, params) {
  const r = hostCall(kind, params);
  if (r && r.error !== undefined && r.error !== null) throw new Error(String(r.error));
  return r ? r.value : undefined;
}

rex.ui.pick = function (opts) {
  const r = hostCall("pick", opts || {});
  if (r && r.error !== undefined && r.error !== null) {
    if (r.error === "cancelled") return undefined;
    throw new Error(String(r.error));
  }
  return r ? r.value : undefined;
};

rex.ui.input = function (opts) {
  const r = hostCall("input", opts || {});
  if (r && r.error !== undefined && r.error !== null) {
    if (r.error === "cancelled") return undefined;
    throw new Error(String(r.error));
  }
  return r ? r.value : undefined;
};

// The action running now: its ctx fills in the IDs Rex fills in.
let current = {};
// What rex.client.queue asked for, done after run returns.
let queued = [];

rex.layout.block = function (opts) {
  return Object.assign({ type: "block" }, opts || {});
};

const calls = {
  "session.view": "view",
  "session.new_layer": "new_layer",
  "session.float_block": "float_block",
  "session.set_layer_state": "set_layer_state",
  "session.close_layer": "close_layer",
  "session.move_block": "move_block",
  "session.new_block": "new_block",
  "session.detach_block": "detach_block",
  "session.list": "session_list",
  "session.create": "session_create",
  "session.close_window": "close_window",
  "session.describe_block": "describe_block",
  "session.select": "select",
  "client.list": "client_list",
  "client.perform": "client_perform",
  "session.list_blocks": "list_blocks",
  "session.new_split": "new_split",
  "session.new_window": "new_window",
  "session.focus_block": "focus_block",
  "session.set_block_label": "set_block_label",
  "block.close": "block_close",
  "block.method": "block_method",
};

const sessionNoops = new Set(["session.attach", "session.detach"]);

rex.call = function (method, params) {
  // A script reaches every session already.
  if (sessionNoops.has(method)) return {};
  const kind = calls[method];
  if (!kind) throw new Error("Nex does not support " + String(method) + " yet");
  return hostValue(kind, params);
};

rex.session = new Proxy(
  {},
  {
    get: function (_, name) {
      if (typeof name !== "string") return undefined;
      return function (args) {
        const a = Object.assign({}, args || {});
        if (a.session_id === undefined || a.session_id === null) a.session_id = current.session_id;
        return rex.call("session." + name, a);
      };
    },
  }
);

// rex.block.call(creator, method, args): a method of a block, the current
// one unless args say which. A terminal is every block Nex has.
rex.block.call = function (creator, method, args) {
  const a = Object.assign({}, args || {});
  if (a.block_id === undefined || a.block_id === null) a.block_id = current.block_id;
  if (a.block_id === undefined || a.block_id === null) throw new Error("there is no current block");
  a.creator = creator;
  a.method = method;
  return hostValue("block_method", a);
};

// rex.client.queue(name, args): run by the app after the action returns.
rex.client.queue = function (name, args) {
  if (!current.running) throw new Error("rex.client.queue works only in an action");
  queued.push({ name: name, args: args || {} });
};

// Nex is one server: there are no others to name.
rex.servers = function () {
  return [];
};
rex.server = function (label) {
  throw new Error("there is no server named " + String(label));
};

// rex.stop(code) ends the action where it is, as Rex ends a script.
rex.stop = function (_code) {
  throw STOP;
};

// `rex …` run by rex.exec: Nex answers `ls`, `new`, `window new` and
// `version` itself (as Rex's CLI prints them); for the rest it gives the
// argv to run instead.
function rexCommand(argv) {
  // Global flags first (`--autostart=false`, `--autostart false`).
  const a = [];
  let i = 1;
  while (i < argv.length && String(argv[i]).startsWith("-")) {
    if (!String(argv[i]).includes("=") && (argv[i + 1] === "true" || argv[i + 1] === "false")) i += 1;
    i += 1;
  }
  for (let j = i; j < argv.length; j += 1) a.push(String(argv[j]));
  function out(value, err) {
    if (value === undefined || value === null) {
      return { ok: false, code: 1, stdout: "", stderr: "Error: " + String(err) + "\n", timed_out: false };
    }
    return { ok: true, code: 0, stdout: N.json_encode(value) + "\n", stderr: "", timed_out: false };
  }
  // Options before `--`, the program after it.
  function parse(from) {
    const o = { words: [] };
    let rest = null;
    let k = from;
    while (k < a.length) {
      const v = a[k];
      if (v === "--") {
        rest = a.slice(k + 1);
        break;
      } else if (v === "--json") {
        o.json = true;
      } else if (v === "-s" || v === "--session") {
        o.session = a[k + 1];
        k += 1;
      } else if (v === "--cwd" || v === "--window") {
        o[v.slice(2)] = a[k + 1];
        k += 1;
      } else if (!v.startsWith("-")) {
        o.words.push(v);
      }
      k += 1;
    }
    return [o, rest];
  }
  function layout(o, command) {
    return rex.layout.block({ options: { cwd: o.cwd, command: command } });
  }
  if (a[0] === "version") {
    return { result: { ok: true, code: 0, stdout: "rex " + rex.version + " (nex)\n", stderr: "", timed_out: false } };
  }
  if (a[0] === "ls") {
    try {
      return { result: out(hostValue("session_list", {})) };
    } catch (e) {
      return { result: out(undefined, errorMessage(e)) };
    }
  }
  if (a[0] === "window" && a[1] === "new") {
    const [o, command] = parse(2);
    let session = o.session;
    if (typeof session === "string" && session !== "" && !isNaN(Number(session))) session = Number(session);
    try {
      const w = hostValue("new_window", { session_id: session, window_label: o.words[0], focus: true, layout: layout(o, command) });
      if (w && typeof w === "object") w.session_id = o.session;
      return { result: out(w) };
    } catch (e) {
      return { result: out(undefined, errorMessage(e)) };
    }
  }
  if (a[0] === "new") {
    const [o, command] = parse(1);
    try {
      return {
        result: out(hostValue("session_create", { label: o.words[0], initial_windows: [{ window_label: o.window, layout: layout(o, command) }] })),
      };
    } catch (e) {
      return { result: out(undefined, errorMessage(e)) };
    }
  }
  // The rest go to Nex's `rex` command, first on the PATH of what plugins
  // run, even when the plugin named a Rex installed beside Nex.
  const rest = ["rex"];
  for (let k = 1; k < argv.length; k += 1) rest.push(argv[k]);
  return { argv: rest };
}

function runExec(argv, opts) {
  if (Array.isArray(argv) && typeof argv[0] === "string" && (argv[0] === "rex" || /[\/\\]rex$/.test(argv[0]))) {
    const instead = rexCommand(argv);
    if (instead.result !== undefined) return instead.result;
    argv = instead.argv;
  }
  return N.exec(argv, opts || {});
}

// rex.exec(argv, opts) waits; rex.exec.start(argv, opts) returns a handle
// whose wait() gives the same answer. With `detach`, Nex leaves it running
// and the handle's wait() answers right away.
function exec(argv, opts) {
  return runExec(argv, opts || {});
}
exec.start = function (argv, opts) {
  if (opts && opts.detach) {
    N.spawn(argv, opts);
    return {
      wait: function () {
        return { ok: true, code: null, stdout: "", stderr: "", timed_out: false };
      },
    };
  }
  const r = runExec(argv, opts || {});
  return {
    wait: function () {
      return r;
    },
  };
};
rex.exec = exec;

// rex.on(event, fn): fn(ctx, event) for the events Nex sends
// (terminal.process_changed, terminal.title_changed, terminal.pwd_changed,
// session_created, client_changed). Returns a handle with cancel().
const handlers = {};
let subscribed = false;

rex.on = function (event, fn) {
  if (typeof event !== "string" || typeof fn !== "function") {
    throw new Error("rex.on needs an event name and a function");
  }
  if (!subscribed && typeof __nex_subscribe === "function") {
    __nex_subscribe();
    subscribed = true;
  }
  const h = { fn: fn, dead: false };
  if (!handlers[event]) handlers[event] = [];
  handlers[event].push(h);
  return {
    cancel: function () {
      h.dead = true;
    },
  };
};

function __nex_event(name, ctx, data) {
  const list = handlers[name];
  if (!list) return;
  for (let i = list.length - 1; i >= 0; i -= 1) {
    if (list[i].dead) list.splice(i, 1);
  }
  const copy = list.slice();
  for (let i = 0; i < copy.length; i += 1) {
    try {
      copy[i].fn(ctx || {}, data || {});
    } catch (e) {
      if (e === STOP) throw e;
      rex.log("error", name + " handler: " + errorMessage(e));
    }
  }
}

function listening() {
  for (const name in handlers) {
    const list = handlers[name];
    for (let i = 0; i < list.length; i += 1) {
      if (!list[i].dead) return true;
    }
  }
  return false;
}

// rex.invoke runs an action here, or (in a script, which has none of
// init.js's) the app's.
rex.invoke = function (name, args) {
  const a = actions.get(name);
  if (a) {
    try {
      return a.spec.run({ session_id: rex.session_id, block_id: rex.block_id, origin: "invoke" }, args || {});
    } catch (e) {
      if (e === STOP) return undefined;
      throw new Error(errorMessage(e));
    }
  }
  if (current.running || rex.args === undefined) throw new Error("There is no action named " + String(name));
  const r = N.invoke(String(name), { session_id: rex.session_id, block_id: rex.block_id, origin: "invoke" }, args || {});
  if (r && r.error !== undefined && r.error !== null) throw new Error(String(r.error));
  return r ? r.value : undefined;
};

// Scripts run with `rex do`: rex.args is set for them, and only they have
// timers, sleep and stop, as in Rex.
let timers = [];

function timer(seconds, fn, every) {
  if (typeof seconds !== "number" || typeof fn !== "function") {
    throw new Error("needs a number of seconds and a function");
  }
  const t = { at: N.now() + seconds, fn: fn, every: every ? Math.max(seconds, 0.01) : null, dead: false };
  timers.push(t);
  return {
    cancel: function () {
      t.dead = true;
    },
  };
}

let __nex_stopped = null;

function __nex_script(args, block_id) {
  rex.args = args || {};
  rex.block_id = block_id;
  rex.session_id = undefined;
  rex.client_id = undefined;
  rex.after = function (seconds, fn) {
    return timer(seconds, fn, false);
  };
  rex.every = function (seconds, fn) {
    return timer(seconds, fn, true);
  };
  rex.sleep = function (seconds) {
    N.sleep(Number(seconds) || 0);
  };
  rex.log = function (level, text) {
    const l = String(level);
    const t = text === undefined || text === null ? "" : String(text);
    if (typeof __nex_script_log === "function") __nex_script_log(l, t);
    else N.log(l, t);
  };
  rex.stop = function (code) {
    __nex_stopped = Math.floor(Number(code) || 0);
    throw STOP;
  };
  // rex.wait(event[, filter][, timeout]): the next such event whose
  // fields match filter's, or undefined when it times out (or the script
  // is ending).
  rex.wait = function (event, filter, timeout) {
    if (typeof filter === "number") {
      timeout = filter;
      filter = null;
    }
    let got = null;
    const h = rex.on(event, function (ctx, ev) {
      if (got) return;
      const keys = Object.keys(filter || {});
      for (let i = 0; i < keys.length; i += 1) {
        const k = keys[i];
        const want = String(filter[k]);
        if (String(ev[k]) !== want && String(ctx[k]) !== want) return;
      }
      got = ev;
    });
    const deadline = typeof timeout === "number" ? N.now() + timeout : null;
    while (!got) {
      if (typeof __nex_alive === "function" && !__nex_alive()) break;
      if (deadline !== null && N.now() >= deadline) break;
      __nex_poll(0.02);
    }
    h.cancel();
    if (got) return got;
    return undefined;
  };
  nex.after = rex.after;
  nex.every = rex.every;
  nex.sleep = rex.sleep;
  nex.wait = scriptWait;
  nexState = { args: rex.args, context: { blockId: rex.block_id } };
}

// After the script's body: runs its timers, soonest first, until none is left.
function __nex_loop() {
  for (;;) {
    let soonest = null;
    for (let i = timers.length - 1; i >= 0; i -= 1) {
      const t = timers[i];
      if (t.dead) {
        timers.splice(i, 1);
      } else if (!soonest || t.at < soonest.at) {
        soonest = t;
      }
    }
    if (typeof __nex_alive === "function" && !__nex_alive()) return;
    // A script with handlers runs until it is stopped.
    if (!soonest && !listening()) return;
    const wait = soonest ? soonest.at - N.now() : 0.05;
    if (wait > 0) __nex_poll(Math.min(wait, 0.05));
    if (soonest && soonest.at <= N.now()) {
      if (soonest.every) soonest.at = soonest.at + soonest.every;
      else soonest.dead = true;
      soonest.fn();
    }
  }
}

// Runs a script's body, then its timers. Answers { value } or a stop code;
// other failures throw for the caller to report.
function __nex_eval_script(body) {
  try {
    const value = body();
    __nex_loop();
    return { value: value === undefined ? null : value };
  } catch (e) {
    if (e === STOP) {
      const code = __nex_stopped === null ? 0 : __nex_stopped;
      if (code === 0) return { value: null };
      return { stop_code: code };
    }
    throw e;
  }
}

// Runs an action as Rex does: rex.args and the IDs are the run's, and what
// it queued is done once it returns.
function __nex_run(name, ctx, args) {
  const a = actions.get(name);
  if (!a) throw new Error("There is no action named " + String(name));
  ctx = ctx || {};
  args = args || {};
  current = { running: true, session_id: ctx.session_id, block_id: ctx.block_id };
  queued = [];
  rex.args = args;
  rex.session_id = ctx.session_id;
  rex.block_id = ctx.block_id;
  rex.client_id = ctx.client_id;
  let ok = false;
  let result;
  let failure;
  try {
    result = a.spec.run(ctx, args);
    ok = true;
  } catch (e) {
    failure = e;
  }
  current = {};
  rex.args = undefined;
  rex.session_id = undefined;
  rex.block_id = undefined;
  rex.client_id = undefined;
  const q = queued;
  queued = [];
  // Rex drops what a failed action queued.
  if (!ok && failure !== STOP) throw failure;
  for (let i = 0; i < q.length; i += 1) {
    const item = q[i];
    const r = hostCall("client_queue", item);
    if (r && r.error !== undefined && r.error !== null) {
      N.log("warn", String(item.name) + ": " + String(r.error));
    }
  }
  if (ok) return result === undefined ? null : result;
  return null;
}

function __nex_state() {
  const list = [];
  for (let i = 0; i < order.length; i += 1) {
    const name = order[i];
    const a = actions.get(name);
    const s = a.spec;
    list.push({
      name: name,
      title: s.title !== undefined && s.title !== null ? s.title : name,
      description: s.description,
      category: s.category,
      keywords: s.keywords,
      plugin: a.plugin,
      hidden: a.hidden || false,
    });
  }
  return { actions: list, binds: binds };
}

// Modules: CommonJS, with `require` finding files in the config folder,
// the plugins folder and each plugin's lib/ folder.

const CONFIG_DIR = String(N.config_dir()).replace(/\\/g, "/");
const __nex_modules = {};
const __nex_module_stack = [];

function pathDir(p) {
  const i = Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\"));
  return i >= 0 ? p.slice(0, i) : "";
}

function joinPath(a, b) {
  if (!a) return b;
  return a.replace(/[\/\\]+$/, "") + "/" + b.replace(/^[\/\\]+/, "");
}

function readModule(path) {
  try {
    const code = N.read(path);
    return code === undefined || code === null ? null : code;
  } catch (_e) {
    return null;
  }
}

function resolveModule(name, base) {
  const paths = [];
  const add = function (dir, rel) {
    const p = joinPath(dir, rel);
    paths.push(p, p + ".js", joinPath(p, "init.js"), joinPath(p, "index.js"));
  };
  if (name.startsWith("./") || name.startsWith("../") || name.startsWith("/")) {
    add(base || CONFIG_DIR, name);
  } else if (name.startsWith("plugins.")) {
    const id = name.slice("plugins.".length);
    const folder = joinPath(CONFIG_DIR, "plugins/" + id);
    paths.push(joinPath(folder, "init.js"), joinPath(folder, "index.js"), folder + ".js");
  } else if (name.startsWith("plugins/")) {
    const rest = name.slice("plugins/".length);
    const p = joinPath(CONFIG_DIR, "plugins", rest);
    paths.push(p, p + ".js", joinPath(p, "init.js"), joinPath(p, "index.js"));
  } else {
    // A bare name: the current folder, its lib/, the config folder; a
    // dotted name like panes.layout may name panes/layout.js.
    const names = name.indexOf(".") >= 0 ? [name, name.replace(/\./g, "/")] : [name];
    for (const dir of base ? [base, joinPath(base, "lib"), joinPath(base, "js")] : []) {
      for (const rel of names) add(dir, rel);
    }
    for (const dir of [CONFIG_DIR, joinPath(CONFIG_DIR, "lib"), joinPath(CONFIG_DIR, "js")]) {
      for (const rel of names) add(dir, rel);
    }
  }
  for (let i = 0; i < paths.length; i += 1) {
    const p = paths[i].replace(/\\/g, "/");
    if (readModule(p) !== null) return p;
  }
  throw new Error("Cannot find module '" + name + "'");
}

function makeRequire(fromDir) {
  return function require(name) {
    const path = resolveModule(String(name), fromDir);
    if (__nex_modules[path]) return __nex_modules[path].exports;
    const module = { id: path, filename: path, exports: {} };
    __nex_modules[path] = module;
    const dir = pathDir(path);
    __nex_module_stack.push({ path: path, dir: dir });
    try {
      const code = readModule(path);
      const wrapper = "(function(module, exports, require, __filename, __dirname) {\n" + code + "\n})";
      const fn = N.eval(wrapper, path);
      fn(module, module.exports, makeRequire(dir), path, dir);
    } finally {
      __nex_module_stack.pop();
    }
    return module.exports;
  };
}

globalThis.require = makeRequire(CONFIG_DIR);

function __nex_eval_file(path, code) {
  const p = String(path).replace(/\\/g, "/");
  const dir = pathDir(p);
  const module = { id: p, filename: p, exports: {} };
  __nex_modules[p] = module;
  __nex_module_stack.push({ path: p, dir: dir });
  try {
    const wrapper = "(function(module, exports, require, __filename, __dirname) {\n" + code + "\n})";
    const fn = N.eval(wrapper, p);
    fn(module, module.exports, makeRequire(dir), p, dir);
  } finally {
    __nex_module_stack.pop();
  }
  return module.exports;
}

function __nex_loaded_plugin(id) {
  const folder = joinPath(CONFIG_DIR, "plugins/" + id);
  for (const k in __nex_modules) {
    const p = k.replace(/\\/g, "/");
    if (p === folder + ".js" || p.startsWith(folder + "/")) return true;
  }
  return false;
}

function __nex_setup(id, dir, options) {
  const folder = joinPath(String(dir).replace(/\\/g, "/"), "plugins/" + id);
  __nex_module_stack.push({ path: folder + "/init.js", dir: folder });
  try {
    const mod = makeRequire(folder)("plugins." + id);
    if (mod && typeof mod.setup === "function") {
      mod.setup(options || {}, { dir: folder, id: id });
    }
  } finally {
    __nex_module_stack.pop();
  }
}

function isRecord(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function owns(value, name) {
  return value !== null && value !== undefined && Object.prototype.hasOwnProperty.call(value, name);
}

const toWireFields = {
  sessionId: "session_id",
  windowId: "window_id",
  blockId: "block_id",
  anchorId: "anchor_id",
  anchorBlockId: "anchor_block_id",
  layerId: "layer_id",
  clientId: "client_id",
  windowLabel: "window_label",
  initialWindows: "initial_windows",
  initialInput: "initial_input",
  onCompletion: "on_completion",
};

const toWireChildren = new Set(["initialWindows", "initial_windows", "layout", "block", "options", "exit"]);

const protocolFields = {
  session_id: "sessionId",
  window_id: "windowId",
  block_id: "blockId",
  layer_id: "layerId",
  client_id: "clientId",
  active_window_id: "activeWindowId",
  window_ids: "windowIds",
  block_ids: "blockIds",
  focused_block_id: "focusedBlockId",
  creator_name: "creatorName",
  effective_app: "effectiveApp",
  timed_out: "timedOut",
};

const protocolChildren = new Set(["windows", "layers", "blocks", "block", "sessions", "clients", "records", "foreground", "owner", "entries"]);

function mapKnown(value, fields, children) {
  if (Array.isArray(value)) return value.map(function (item) { return mapKnown(item, fields, children); });
  if (!isRecord(value)) return value;
  const out = {};
  for (const key in value) {
    if (!owns(value, key)) continue;
    const mapped = owns(fields, key) ? fields[key] : key;
    out[mapped] = children && children.has(key) ? mapKnown(value[key], fields, children) : value[key];
  }
  return out;
}

function protocolFromWire(value) {
  return mapKnown(value, protocolFields, protocolChildren);
}

const blockMethodFields = {
  programStatus: "program_status",
  listDir: "list_dir",
  downloadBegin: "download_begin",
};

function blockMethodName(method) {
  return owns(blockMethodFields, method) ? blockMethodFields[method] : method;
}

function paramsToWire(method, params) {
  const out = mapKnown(params === undefined || params === null ? {} : params, toWireFields, toWireChildren);
  if (!isRecord(out)) return out;
  if (method === "block.method" && owns(out, "method")) out.method = blockMethodName(out.method);
  if (method === "client.perform" && owns(out, "args") && isRecord(out.args)) out.args = paramsToWire("session.select", out.args);
  return out;
}

function camelMethodName(name) {
  return name.replace(/_([a-z])/g, function (_, letter) {
    return letter.toUpperCase();
  });
}

const eventNames = {
  terminalProcessChanged: "terminal.process_changed",
  "terminal.processChanged": "terminal.process_changed",
  terminalTitleChanged: "terminal.title_changed",
  "terminal.titleChanged": "terminal.title_changed",
  terminalPwdChanged: "terminal.pwd_changed",
  "terminal.pwdChanged": "terminal.pwd_changed",
  sessionCreated: "session_created",
  clientChanged: "client_changed",
};

function wireEventName(name) {
  return owns(eventNames, name) ? eventNames[name] : name;
}

let nexState = {};

const nex = {
  version: rex.version,
  app: rex.app,
  json: {},
  ui: {},
  session: {},
  layout: {},
  block: {},
  client: {},
  fs: globalThis.fs,
};

Object.defineProperties(nex, {
  args: { enumerable: true, get: function () { return nexState.args; } },
  sessionId: { enumerable: true, get: function () { return nexState.context && nexState.context.sessionId; } },
  blockId: { enumerable: true, get: function () { return nexState.context && nexState.context.blockId; } },
  clientId: { enumerable: true, get: function () { return nexState.context && nexState.context.clientId; } },
  windowId: { enumerable: true, get: function () { return nexState.context && nexState.context.windowId; } },
  origin: { enumerable: true, get: function () { return nexState.context && nexState.context.origin; } },
  cwd: { enumerable: true, get: function () { return nexState.context && nexState.context.cwd; } },
});

function runNexAction(fn, owner, ctx, args) {
  const previous = nexState;
  const context = protocolFromWire(ctx || {});
  nexState = { args: args, context: context };
  try {
    return fn.call(owner, context, args);
  } finally {
    nexState = previous;
  }
}

nex.action = function (spec) {
  if (!spec || typeof spec !== "object" || typeof spec.name !== "string" || typeof spec.run !== "function") {
    return rex.action(spec);
  }
  return rex.action(Object.assign({}, spec, {
    run: function (ctx, args) {
      return runNexAction(spec.run, spec, ctx, args);
    },
  }));
};

nex.bind = function (key, target) {
  if (typeof target === "function") {
    return rex.bind(key, function (ctx, args) {
      return runNexAction(target, this, ctx, args);
    });
  }
  return rex.bind(key, target);
};

nex.log = function (level, message) {
  return rex.log(level, message === undefined || message === null ? "" : String(message));
};

nex.stop = function (code) {
  return rex.stop(code);
};

nex.json.encode = rex.json.encode;
nex.json.decode = rex.json.decode;

nex.ui.pick = function (opts) {
  return rex.ui.pick(mapKnown(opts, { allowOther: "allow_other" }, null));
};

nex.ui.input = rex.ui.input;
nex.layout.block = rex.layout.block;

const methodAliases = {};
const sessionMethods = [];

for (const method in calls) {
  methodAliases[camelMethodName(method)] = method;
  if (method.indexOf("session.") === 0) sessionMethods.push(method);
}

for (const method of sessionNoops) {
  methodAliases[camelMethodName(method)] = method;
  sessionMethods.push(method);
}

function wireMethodName(method) {
  return owns(methodAliases, method) ? methodAliases[method] : method;
}

nex.call = function (method, params) {
  const wire = wireMethodName(method);
  return protocolFromWire(rex.call(wire, paramsToWire(wire, params)));
};

for (const method of sessionMethods) {
  const name = camelMethodName(method.slice("session.".length));
  const wire = method.slice("session.".length);
  nex.session[name] = function (params) {
    return protocolFromWire(rex.session[wire](paramsToWire(method, params)));
  };
}

nex.block.call = function (creator, method, args) {
  return protocolFromWire(rex.block.call(creator, blockMethodName(method), paramsToWire("block.call", args)));
};

nex.client.list = function () {
  return nex.call("client.list");
};

nex.client.perform = function (params) {
  return nex.call("client.perform", params);
};

nex.client.queue = function (name, args) {
  const wire = wireMethodName(name);
  return rex.client.queue(wire, paramsToWire(wire, args));
};

nex.servers = rex.servers;
nex.server = rex.server;

nex.exec = function (argv, opts) {
  return protocolFromWire(rex.exec(argv, opts));
};

nex.exec.start = function (argv, opts) {
  const handle = rex.exec.start(argv, opts);
  const out = Object.assign({}, handle);
  out.wait = function () {
    return protocolFromWire(handle.wait());
  };
  return out;
};

nex.invoke = rex.invoke;

nex.on = function (event, fn) {
  if (typeof event !== "string" || typeof fn !== "function") {
    return rex.on(event, fn);
  }
  return rex.on(wireEventName(event), function (ctx, data) {
    return fn(protocolFromWire(ctx || {}), protocolFromWire(data || {}));
  });
};

function scriptWait(event, filter, timeout) {
  if (typeof filter === "number") {
    timeout = filter;
    filter = null;
  }
  const wire = wireEventName(event);
  const wanted = filter === undefined || filter === null ? filter : mapKnown(filter, toWireFields, null);
  return protocolFromWire(rex.wait(wire, wanted, timeout));
}

globalThis.rex = rex;
globalThis.nex = nex;
