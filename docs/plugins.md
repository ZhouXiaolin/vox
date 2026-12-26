# Nex Plugins

A plugin is JavaScript code in `~/.config/nex/plugins/` (Windows: `%APPDATA%\nex\plugins\`). Nex runs it in a QuickJS VM on a thread of its own and gives it the `rex` API: it registers actions and keys, shows pickers, opens panes and tabs, reads files and runs programs.

This document has two parts:

1. **Plugin guide**: how a plugin is laid out, loaded and written.
2. **API reference**: what the runtime provides.

The runtime lives in `ext/nex-native/src/plugins/`; `rex.js` there is the exact API surface.

---

## 1. Plugin guide

### 1.1 Layout

```
~/.config/nex/
  plugins.json              # which plugins Nex loads and with what options
  init.js                   # optional: your own setup code (loaded first)
  plugins/
    my-plugin/
      init.js               # entry point (required; or ../my-plugin.js)
      lib/                  # optional helpers, on the require path
      bin/                  # optional programs; @BINDIR@ becomes this folder
```

- An id names a folder and a module. It contains only ASCII letters, digits, `-` and `_`.
- A single-file plugin may be `plugins/<id>.js` instead of a folder.
- Names that start with `.` are skipped.
- A folder with `init.js` wins over a file with the same id.

### 1.2 Entry point and lifecycle

```js
// plugins/my-plugin/init.js
function setup(options, ctx) {
  // options: the plugin's options (see 1.4)
  // ctx:     { id: "my-plugin", dir: "/…/plugins/my-plugin" }

  rex.action({
    name: "my_hello",
    title: "My Plugin: Say Hello",
    category: "My Plugin",
    description: "Shows a message.",
    keywords: "hello example",
    args: { name: "string?" },
    run(ctx, args) {
      rex.ui.pick({ title: `Hello, ${args.name ?? "world"}!`, items: [{ id: "ok", title: "OK" }] });
      return { ok: true };
    },
  });

  if (options.key) rex.bind(options.key, "my_hello");
}

module.exports = { setup };
```

Nex loads the plugin in this order:

1. `~/.config/nex/init.js` runs, if it exists. It may `require("plugins.<id>").setup(options)` itself.
2. For every entry in `plugins.json` with `enabled: true` whose id was not loaded by `init.js`, Nex calls `require("plugins.<id>").setup(options, ctx)`.

A plugin that `init.js` already loaded is not loaded a second time; `init.js`'s options win.

On reload, Nex builds a new VM and runs this again. Every module is evaluated again, so module-level state is lost. Keep persistent state in files (see 1.7).

Plugins fail alone: an error in one plugin's `setup` is reported in Settings ▸ Plugins and logged, and the other plugins still load.

### 1.3 Actions and keys

`rex.action(spec)` registers an action. The Command Palette lists it and `rex do <name>` (or `rex.invoke`) runs it.

| Field | Required | Meaning |
|---|---|---|
| `name` | yes | Unique id, `<plugin>_<action>` by convention. |
| `title` | no | Shown in the Command Palette; defaults to `name`. |
| `description` | no | One sentence on what the action does. |
| `category` | no | Groups actions in the palette. |
| `keywords` | no | Extra search words, space-separated. |
| `args` | no | Argument names mapped to Rex types, such as `{ dir: "string?", force: "boolean?" }`. Metadata only: Nex does not validate arguments. |
| `run` | yes | `function (ctx, args) { … }`. Returns a JSON value (or `undefined`). |

How an action ends:

- **Return a value**: the value is the action's result. `rex do` prints it as JSON. It must be JSON-serializable; a returned function throws.
- **Throw an `Error`**: the message becomes the error toast for a person, or the `rex do` error. Throw short, readable messages.
- **`rex.stop(code)`**: ends an action early without an error.

`run(ctx, args)` receives:

- `ctx`: `{ session_id, window_id, block_id, client_id, origin, cwd }`, the focused pane and its context. `origin` is `"palette"` for keys and the palette. Values may be `null` when there is no such pane.
- `args`: the arguments given by `rex do` or `rex.invoke` (an object).

`rex.bind(key, target)` binds a key such as `"alt+cmd+g"` or `"ctrl+cmd+n"`. `target` is an action name or a function. A function target becomes a hidden action, listed in neither the palette nor `state` as a normal action.

### 1.4 Options and secrets

Options reach `setup(options, ctx)` in two ways:

- **Settings ▸ Plugins**: stored in `~/.config/nex/plugins.json`:

  ```json
  {
    "my-plugin": {
      "enabled": true,
      "options": { "dir": "~/code/app", "command": "make test" },
      "repository": "owner/repo",
      "commit": "0123abc…"
    }
  }
  ```

- **`init.js`**: `require("plugins.my-plugin").setup({ … })` passes the object directly.

Option keys are the plugin's own, in `snake_case` (`worktree_root`, `label_suffix`). Keep the defaults in one `defaults` object and merge them in `setup`:

```js
const defaults = { action: "my_hello", key: false, label_suffix: "-my" };

function setup(opts) {
  const o = { ...defaults, ...(opts || {}) };
  // …
}
```

Secrets (API tokens) never go in `plugins.json`. They live in the macOS Keychain as generic passwords, with the field key as the service name. Read one with:

```js
const r = rex.exec(["security", "find-generic-password", "-s", "linear-api-key", "-w"]);
const key = r.ok ? r.stdout.trim() : undefined;
```

The Settings form fields (labels, placeholders, which options are secrets) come from the plugin catalog in `src/state/plugin-catalog.ts`.

### 1.5 Coding conventions

These are the conventions the bundled plugins follow. Follow them in new plugins.

**Modules.** CommonJS. `module.exports = { setup }` for an entry point; helper modules export named functions, `module.exports = { parse, next }`. One module does one thing; split big plugins into `lib/`.

**Names.** `camelCase` for everything inside the plugin: functions, variables, string-table keys. Keep `snake_case` at the boundaries only:

- user option keys and action names (`worktree_root`, `mvn_build`);
- action argument names, Rex call parameters and event fields (`session_id`, `block_id`, `anchor_id`);
- keys of values returned to scripts, the CLI and external JSON (`block_id`, `files`, `ok`, `error`).

**Results.** Helpers return nullish values or plain objects, not tuples.

```js
// not this
const [data, err] = runJson(argv);

// this
const { data, error } = runJson(argv);
if (!data) return { error };
```

Use `undefined` or `null` for "not found" and "cancelled". Throw an `Error` for failure a person must see. Keep failures inside helpers explicit: return `{ error }` or `{ ok: false, error }`.

**JavaScript.** The VM is ES2020. Use `?.`, `??`, template literals, destructuring and spread, `Map`/`Set`, and the array methods (`map`, `filter`, `find`, `some`, `flatMap`). Avoid `??=`, `||=` and `String.prototype.replaceAll`: they are not verified in this runtime. Avoid shell strings when an argv array does the job.

**Names in scope.** Do not shadow a function with a local of the same name (`const job = job(...)` breaks with a TDZ error). Rename the result or the function.

**Shell commands.** Quote every value put in a shell string with one helper:

```js
const q = (s) => `'${String(s).replace(/'/g, "'\\''")}'`;
```

**Values sent out.** Omit optional keys instead of setting them to `undefined`. `undefined` object keys are dropped; `undefined` array entries become `null`.

**Strings.** Keep user-facing text in a string table, one object per language, built by a `makeStrings(isZh)` function. Select with an option (`lang`) or the environment. Never concatenate translated fragments with spaces: use template literals.

**Configuration.** Keep `defaults` at the top of the file, near the action names. Read every option once in `setup`/`load` and pass the resolved object down; do not re-read `opts` in helpers.

### 1.6 Limits of the runtime

- **One thread.** `setup`, every action, every event handler and every `rex do` call share the plugin thread. A blocking call (`rex.ui.pick`, `rex.exec`, `rex.wait`) stops all other plugins until it returns. Do not busy-wait or sleep in an action. For background work, start a detached process (`rex.exec.start(argv, { detach: true })`) or a shell job. Interactive flows (pickers, `rex.ui.input`) are meant to block while a person answers.
- **The app can only do what the host calls support.** Unsupported calls throw `Nex does not support … yet`. See 2.6 for the supported set.
- **No network API.** There is no `fetch`. Use `rex.exec(["curl", …])` or a program in `bin/`.
- **No Node.js modules.** `require` loads JavaScript files only (see 2.1). `fs` is a small synchronous file API.
- **No floating point precision quirks beyond ES2020 number**, and no BigInt-specific APIs.

### 1.7 State and files

Plugins keep state in one of these places:

| Kind | Location | Example |
|---|---|---|
| User config for another tool | the tool's own file | `~/.config/rex/routines.json` |
| Plugin state | `$XDG_STATE_HOME/<plugin>` (`~/.local/state/<plugin>`) | run records, caches |
| Plugin temporary files | `$TMPDIR` or `/tmp/<plugin>-…` | one-shot scripts |
| Credentials | macOS Keychain | API tokens |

Rules:

- Create directories with `fs.mkdir(path)` before writing.
- Write files atomically: write `path.tmp`, then `fs.rename(path.tmp, path)`.
- Keep directories holding personal data private: `mkdir` with mode `700` via `chmod` or a shell call.
- Prefer the user's tool configuration over a private copy. Read it at use time, not at load time.
- Use `process.env.HOME` and the XDG variables; do not hard-code `/Users/<name>`.

### 1.8 Long-running work

An action must return quickly. Two patterns work:

- **Open a pane and let the shell run the command.** Build a layout with a command; the pane stays alive after the action returns:

  ```js
  const split = rex.session.new_split({
    anchor_id: ctx.block_id,
    direction: "vertical",
    side: "after",
    focus: true,
    layout: rex.layout.block({
      flavor: "com.superlogical.terminal.shell",
      options: { cwd: dir, command: ["make", "test"] },
    }),
  });
  return { block_id: split.block_ids[0] };
  ```

- **Start a detached process.** Good for watchers and schedulers:

  ```js
  rex.exec.start([process.env.SHELL || "/bin/sh", "-c", "exec my-watcher"], {
    cwd: dir,
    detach: true,
  });
  ```

  Write a pid file and check it before starting a second instance.

### 1.9 Settings, tests and debugging

- **Reload:** edit the file, then reload plugins in Settings ▸ Plugins (or `rex config reload`). Nex builds a new VM and calls `setup` again.
- **Logs:** `rex.log("info" | "warn" | "error", message)`. Errors from actions show as toasts and in the log.
- **Syntax check:** `node --check file.js` for every file.
- **Load test:** the Rust integration test loads a config folder and reports each plugin's error:

  ```sh
  NEX_LOAD_DIR=$HOME/.config/nex cargo test --manifest-path ext/nex-native/Cargo.toml \
    --lib plugins::tests::load_dir_from_env -- --ignored --nocapture
  ```

  The output has `"errors": []` and each plugin's `error` field.

- **Unit test helpers in Node.** Pure modules (parsing, formatting, path logic) do not need the `rex` runtime. Stub the globals they use (`global.rex = { … }; global.fs = { … }`) and `require` the file:

  ```js
  global.fs = { read: () => undefined, exists: () => false };
  const pom = require("./lib/maven/pom.js");
  console.log(pom.parse("/x/pom.xml"));
  ```

- **Run an action from a shell:** `rex do my_action key=value`. Arguments arrive as strings.
- **Run a script:** `rex do path/to/script.js key=value`, `rex do -e 'code'`. Scripts get timers and `rex.wait`, but no `setup` (see 2.7).

---

## 2. API reference

All names below are globals in every plugin module unless marked otherwise.

### 2.1 Globals

| Global | Description |
|---|---|
| `module`, `exports`, `require`, `__filename`, `__dirname` | CommonJS. |
| `fs` | Synchronous file helpers (2.2). |
| `process.env` | Read-only environment variables. Missing names read as `undefined`. |
| `rex` | The plugin API. |

`require(name)` resolves in this order:

1. `./x`, `../x`, `/abs/x`: relative to the current file, with `.js`, `/init.js`, `/index.js` appended in turn.
2. `plugins.<id>`: `plugins/<id>/init.js`, `index.js`, `plugins/<id>.js`.
3. `plugins/<path>`: `plugins/<path>` with the same suffixes.
4. A bare name `foo`: the current folder, its `lib/`, its `js/`, then the config folder and its `lib/`/`js/`. A dotted name `a.b` also tries `a/b.js`.

Modules are cached per VM by resolved path.

### 2.2 `fs`

| Call | Returns |
|---|---|
| `fs.read(path)` | File text, or `undefined` when missing/unreadable. |
| `fs.write(path, text)` | `true`. Makes parent folders. |
| `fs.append(path, text)` | `true`. Makes parent folders. |
| `fs.mkdir(path)` | `true`. Makes all parent folders. |
| `fs.remove(path)` | `true`. Removes a file or folder tree; missing is fine. |
| `fs.rename(from, to)` | `true`. Makes the target's parent folders. |
| `fs.list(path)` | Sorted file names, or `[]` when missing. |
| `fs.exists(path)` | Boolean. |
| `fs.isDir(path)` | Boolean. |
| `fs.mtime(path)` | Seconds since the epoch, or `undefined`. |

Write failures throw an `Error`.

### 2.3 Registration and logging

| Call | Description |
|---|---|
| `rex.action(spec)` | Registers an action (see 1.3). Throws on a spec without `name` or `run`. A later action with the same name replaces the earlier one. |
| `rex.bind(key, target)` | Binds a key to an action name or function. |
| `rex.log(level, message)` | Logs at `"info"`, `"warn"` or `"error"`. |
| `rex.version`, `rex.app` | `"1.0.1"`, `"nex"`. |
| `rex.stop(code)` | Ends the current action or script. See 2.7 for script rules. |
| `rex.invoke(name, args)` | Runs an action by name. Inside an action it calls that action's `run` directly; in a script it asks the app. Returns the action's value; throws on error. |

### 2.4 JSON

| Call | Description |
|---|---|
| `rex.json.encode(value)` | JSON text. |
| `rex.json.decode(text)` | Value. Throws on bad JSON. |

### 2.5 UI

#### `rex.ui.pick(opts)`

Shows a Command Palette picker. Returns the chosen item or `undefined` when cancelled.

| Option | Description |
|---|---|
| `title` | Picker title. |
| `placeholder` | Text field placeholder. |
| `items` | Items: strings, or objects `{ id, value?, title, subtitle?, description? }`. `id` and `value` (default `id`) are returned as given. `description` is accepted as a subtitle alias. |
| `value` | Initial text in the filter field. |
| `multiple` | Ask for several items. The answer is an array. The palette currently answers one item per pick, so the array has one entry. |
| `allow_other` | Typed text is an answer too. Entering text and choosing it returns `{ text: "…" }` (not wrapped in an array even with `multiple`). |

#### `rex.ui.input(opts)`

Shows a single text field. Returns the text or `undefined` when cancelled.

| Option | Description |
|---|---|
| `title` / `prompt` | Prompt text. |
| `placeholder` | Placeholder. |
| `value` / `default` | Initial text. |

### 2.6 Rex calls

`rex.call(method, params)` asks the app to do something. `rex.session.<method>(params)` is the same with `session_id` filled from the current action's `ctx`; in a script, pass `session_id` explicitly.

`rex.call("session.attach")` and `rex.call("session.detach")` return `{}`: every session is already reachable. Any other unknown method throws `Nex does not support <method> yet`.

IDs in replies arrive as strings (`session_id`, `block_id`, `window_id`, `layer_id`, `block_ids`, …). Accept them as opaque values and pass them back unchanged.

#### Sessions, tabs and panes

| Method | Parameters | Returns |
|---|---|---|
| `session.list` | — | `{ sessions: [{ session_id, label, window_ids, active_window_id }] }` |
| `session.view` | `{ session_id? , block_id? }` | `{ session_id, label, active_window_id, window_id, windows: [Window] }` |
| `session.create` | `{ label, initial_windows: [{ window_label, layout }] }` | `{ session_id, window_id, window_ids, block_ids }` |
| `session.new_window` | `{ session_id, window_label?, focus?, layout }` | `{ window_id, block_ids }` |
| `session.new_split` | `{ anchor_id?, session_id?, direction, side, focus?, ratio?, layout }` | `{ block_ids }` (one pane) |
| `session.close_window` | `{ session_id?, window_id }` | `{}` |
| `session.focus_block` | `{ block_id }` | `{}` |
| `session.set_block_label` | `{ block_id, label }` | `{}` |
| `session.select` | `{ session_id, window_id? }` | `{}` |
| `session.list_blocks` | `{ session_id? }` | `{ blocks: [Block] }` |
| `session.describe_block` | `{ block_id }` | `{ block: Block }` |

`Window`: `{ window_id, label, focused_block_id, layers: [Layer] }`.

`Layer`: `{ layer_id, kind: "tiled" | "floating", blocks: [Block], state?: "normal" | "minimized", bounds?: [x, y, width, height] }`.

`Block`: `{ block_id, window_id, layer_id, session_id, label, title, focused, placed, creator_name, placement: "placed" | "detached", owner }`.

`direction` names the axis of the cut: `"vertical"` puts the new pane below the anchor, `"horizontal"` puts it to the right. `side: "before"` puts it above or left. `ratio` is the share the anchor keeps (0.1–0.9).

#### Floating panes and moving blocks

| Method | Parameters | Returns |
|---|---|---|
| `session.new_layer` | `{ anchor_id?, window_id?, bounds?, focus?, layout }` | `{ layer_id, block_ids }` |
| `session.float_block` | `{ block_id, bounds? }` | `{ layer_id, block_ids }` |
| `session.set_layer_state` | `{ layer_id, state: "normal" \| "minimized" }` | `{}` |
| `session.close_layer` | `{ layer_id }` | `{}` |
| `session.move_block` | `{ block_id, anchor_block_id, direction, side }` | `{}` |
| `session.new_block` | `{ session_id?, scope?, …Layout }` | `{ block_id }` (hidden pane, place it with `move_block`) |
| `session.detach_block` | `{ block_id }` | `{}` |
| `block.close` | `{ block_id }` (via `rex.call`) | `{}` |

`bounds` is `[x, y, width, height]` as fractions of the tab, or `{ x, y, width, height }`.

#### Layouts

`rex.layout.block(opts)` returns the layout object for a new pane:

```js
rex.layout.block({
  label: "build",                        // pane label
  options: {
    cwd: "/path",                        // pane folder
    command: ["make", "test"],           // array or string; typed into the new shell
    exit: { on_completion: true },       // close the pane when the command ends
    initial_input: "echo hi\n",          // or raw text typed into the pane
  },
})
```

Nex opens the pane with the shell and types the command into it. The command therefore runs with the person's `PATH`, and the shell stays after it ends unless `exit.on_completion` is true.

#### Blocks (`rex.block.call`)

`rex.block.call(creator, method, args)` calls a method of a pane. `creator` is `"com.superlogical.terminal"`. `args.block_id` defaults to the current action's pane; `args.session_id` is optional. In a script there is no default, so pass `block_id`.

| Method | Extra parameters | Returns |
|---|---|---|
| `process` | — | `{ foreground: { cwd, command, name, pid } }` |
| `pwd` | — | `{ path, pwd }` |
| `title` | — | `{ title }` |
| `program_status` | — | `{ records: [{ app, effective_app, state, msg }] }` |
| `list_dir` | `{ path?, files?, limit? }` | `{ status: "ok", path, entries: [{ name, file, size }], truncated }` or `{ status: "not_found", path }` |
| `download_begin` | `{ path }` | `{ path, name, size }` (the file to copy: its full path and size) |

Text in a pane is not readable through `rex.block.call` on Nex: there is no `block.text` method. A plugin that needs terminal output can run a program that writes a file, or use the app's `rex` command.

#### Clients and queued work

| Call | Description |
|---|---|
| `rex.call("client.list")` | `{ clients: [{ client_id: "nex", info: { kind: "app", name: "Nex" } }] }` |
| `rex.call("client.perform", { action: "session.select", args })` | Shows a tab, same as `session.select`. |
| `rex.client.queue(name, args)` | Runs an app action after the current action returns. Only `"session.select"` is supported. Inside an action only; dropped if the action throws. |

#### Not available on Nex

- `rex.servers()` returns `[]`; `rex.server(label)` throws. Nex runs one server.
- `session.attach` / `session.detach` are no-ops.

### 2.7 Running programs: `rex.exec`

```js
const r = rex.exec(["git", "-C", dir, "status", "--porcelain"], { timeout: 10 });
// { ok, code, stdout, stderr, timed_out }
```

- `argv` is an array of strings, or a string (run by `/bin/sh -c`; `cmd /C` on Windows).
- If `argv[0]` is `rex` or a path ending in `/rex`, Nex answers a few commands itself (`ls`, `new`, `window new`, `version`) and turns the rest into `rex …` on the PATH of the child. A plugin can call another plugin's action with `rex do <action>` through `rex.exec`.
- A spawn failure throws (no such program). A non-zero exit or a timeout does not throw: check `r.ok`; on timeout `timed_out` is `true` and `stderr` ends with `timed out`; `code` is `null` when killed by a signal.
- `stdout`/`stderr` are strings decoded as UTF-8 with lossy replacement.

Options: `cwd` (folder), `env` (object merged into the environment; `false` or `null` unsets), `stdin` (string), `timeout` (seconds).

`rex.exec.start(argv, opts)` returns `{ wait() }`. Without `detach`, `wait()` returns the same result as `rex.exec`. With `detach: true`, Nex starts the program with no stdin and drops its output; `wait()` returns `{ ok: true, code: null, stdout: "", stderr: "", timed_out: false }` at once.

### 2.8 Events: `rex.on`

`rex.on(event, handler)` calls `handler(ctx, data)` when the app sends an event. It returns `{ cancel() }`. A handler that throws is logged and does not stop other handlers.

| Event | `ctx` | `data` |
|---|---|---|
| `terminal.title_changed` | `{ session_id, window_id, block_id }` | `{ title, owner: { pid } }` |
| `terminal.pwd_changed` | same | `{ pwd, owner: { pid } }` |
| `terminal.process_changed` | same | `{ foreground: { cwd, command, name, pid } }` |
| `session_created` | `{ session_id }` | `{ session_id }` |
| `client_changed` | `{ session_id }` | `{ client_id: "nex", session_id, window_id }` |

Events arrive on the plugin thread between actions. Handlers must return quickly; they can be called for every title or folder change in every pane.

### 2.9 Scripts only (`rex do`)

`rex do file.js key=value`, `rex do -e 'code'` and `rex do <action>` run JavaScript in a VM with the `rex` API, but without `setup`:

- `rex.args`: the `key=value` pairs as strings; keys without `=` are `true`.
- `rex.block_id`: the pane the script runs for, if any. `rex.session_id` and `rex.client_id` are `undefined`.
- `rex.sleep(seconds)`: blocks the script.
- `rex.after(seconds, fn)`, `rex.every(seconds, fn)`: timers. The script keeps running until all timers and event handlers finish or `rex.stop(code)` ends it.
- `rex.wait(event, filter?, timeout?)`: waits for an event whose fields (in `data` or `ctx`) match `filter`. Returns the event data, or `undefined` on timeout or when the script is ended.
- `rex.stop(code)`: ends the script. Code 0 makes the command exit 0; another code exits with it.
- The script's return value (and what `rex do` prints) is JSON.

A script's `rex.log` lines print as `rex do` runs.

### 2.10 Host limits summary

| Rex API | On Nex |
|---|---|
| Actions, binds, pickers, input, layouts, sessions, tabs, splits, floats, `block.call` (`process`, `pwd`, `title`, `program_status`, `list_dir`, `download_begin`), `exec`, events, `invoke`, `stop` | Supported |
| Multiple clients | One: the Nex app (`client_id: 1`) |
| Remote servers | None (`rex.servers()` is empty) |
| Floating panes | Supported, one pane per floating layer |
| `session.attach` / `session.detach` | No-op |

If you need something missing here, add the host call in `ext/nex-native/src/plugins/mod.rs`, answer it in `answer()` in `src/state/plugins.ts`, and map the method in `rex.js`.
