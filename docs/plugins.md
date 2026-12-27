# Nex Plugins

A plugin is JavaScript code in `~/.config/nex/plugins/` (Windows: `%APPDATA%\nex\plugins\`). Nex runs each plugin in a QuickJS VM on a plugin thread. The plugin can register actions and keys, show pickers, open panes and tabs, read files, and run programs.

New plugins use the global `nex` API. It uses JavaScript names and `camelCase` data. The older global `rex` API remains available with its original `snake_case` interface. Both APIs use the same action registry and the same host protocol.

This document has two parts:

1. **Plugin guide**: plugin layout, loading, authoring, and type checking.
2. **API reference**: runtime behavior, calls, types, and compatibility.

The runtime is in `ext/nex-native/src/plugins/rex.js`. Author types are in `ext/nex-native/src/plugins/nex.d.ts`.

---

## 1. Plugin guide

### 1.1 Layout

```text
~/.config/nex/
  plugins.json
  init.js
  plugins/
    my-plugin/
      init.js
      lib/
      bin/
```

- An id names a folder and a module. It contains only ASCII letters, digits, `-`, and `_`.
- A single-file plugin may be `plugins/<id>.js` instead of a folder.
- Names that start with `.` are skipped.
- A folder with `init.js` wins over a file with the same id.
- `lib/` is on the plugin's require path.
- `@BINDIR@` is replaced with the plugin's `bin/` folder in downloaded plugins.

### 1.2 Entry point and lifecycle

```js
function setup(options, ctx) {
  nex.action({
    name: "my_hello",
    title: "My Plugin: Say Hello",
    category: "My Plugin",
    description: "Shows a message.",
    keywords: "hello example",
    args: { name: "string?" },
    run(ctx, args) {
      nex.ui.pick({
        title: `Hello, ${args.name ?? "world"}!`,
        items: [{ id: "ok", title: "OK" }],
      });
      return { ok: true };
    },
  });

  if (options.key) nex.bind(options.key, "my_hello");
}

module.exports = { setup };
```

`setup(options, ctx)` receives this context:

- `options`: the plugin's option object, covered in 1.4.
- `ctx`: `{ id, dir }`. `dir` is the plugin folder.

Nex loads plugins in this order:

1. `~/.config/nex/init.js` runs, if it exists. It may call `require("plugins.<id>").setup(options)` itself.
2. For each `plugins.json` entry with `enabled: true`, Nex calls `require("plugins.<id>").setup(options, ctx)` when `init.js` did not load that id.
3. On macOS, Nex loads the bundled `opencat-video` plugin from its own code when `plugins/` has no plugin of that id. See 1.11.

`init.js` options win. Nex does not load that plugin a second time.

On reload, Nex creates a new VM and runs setup again. Module-level state is lost. Keep persistent state in files. See 1.8.

Each plugin loads independently. A setup error appears in Settings ▸ Plugins and in the log. Other plugins still load.

### 1.3 Actions and keys

`nex.action(spec)` registers an action. The Command Palette lists it. `rex do <name>`, `nex.invoke`, and `rex.invoke` can run it.

| Field | Required | Meaning |
|---|---|---|
| `name` | yes | Unique id. `<plugin>_<action>` is a common convention. |
| `title` | no | Command Palette title. Defaults to `name`. |
| `description` | no | One sentence about the action. |
| `category` | no | Command Palette group. |
| `keywords` | no | Extra search words separated by spaces. |
| `args` | no | Argument metadata such as `{ dir: "string?", force: "boolean?" }`. Nex does not validate it. |
| `run` | yes | `function (ctx, args)`. Returns a JSON value or `undefined`. |

An action ends in one of these ways:

- Return a JSON value. `rex do` prints it as JSON. A function or non-JSON value throws.
- Throw an `Error`. Its message becomes an error toast or a `rex do` error.
- Call `nex.stop(code)`. This ends the action without an error.

`run(ctx, args)` receives a camelCase context:

```js
{
  sessionId: "7",
  windowId: "3",
  blockId: "9",
  clientId: "1",
  origin: "palette",
  cwd: "/path/to/project",
}
```

`origin` is `"palette"`, `"invoke"`, or `"rex do"`. Missing or absent fields keep `null` or `undefined`.

Inside `run`, the same values are available on `nex`. `nex.args`, `nex.sessionId`, `nex.windowId`, `nex.blockId`, `nex.clientId`, `nex.origin`, and `nex.cwd` read the active action context. Nested `nex.invoke` or `rex.invoke` calls switch these values while the inner action runs. The outer values return after the inner action ends.

`args` is the action argument object. Nex keeps its keys and values unchanged.

`nex.bind(key, target)` binds a key such as `"alt+cmd+g"` or `"ctrl+cmd+n"`. `target` is an action name or a function. A function target becomes a hidden action. It does not appear as a normal action in the palette.

### 1.4 Options and secrets

Options reach `setup(options, ctx)` from two sources:

- **Settings ▸ Plugins**: stored in `~/.config/nex/plugins.json`.

  ```json
  {
    "my-plugin": {
      "enabled": true,
      "options": { "dir": "~/code/app", "command": "make test" },
      "repository": "owner/repo",
      "commit": "0123abc"
    }
  }
  ```

- **`init.js`**: `require("plugins.my-plugin").setup({ ... })` passes the object directly.

Option keys belong to the plugin. Keep defaults in one object and merge them in `setup`.

```js
const defaults = { action: "my_hello", key: false, labelSuffix: "-my" };

function setup(options) {
  const config = { ...defaults, ...(options || {}) };
  return config;
}
```

Secrets never go in `plugins.json`. On macOS they live in the Keychain as generic passwords. The field key is the service name.

```js
const result = nex.exec([
  "security",
  "find-generic-password",
  "-s",
  "linear-api-key",
  "-w",
]);
const key = result.ok ? result.stdout.trim() : undefined;
```

The Settings form comes from `src/state/plugin-catalog.ts`.

### 1.5 TypeScript and JavaScript type checking

`nex.d.ts` is an exported type module. It does not declare application globals. A plugin opts in by referencing its types in the plugin project.

Create an ambient declaration beside the plugin sources. Use `NexPluginApi` for setup and action modules.

```ts
import type {
  EnvironmentVariables,
  FsApi,
  NexPluginApi,
} from "/absolute/path/to/ext/nex-native/src/plugins/nex.d.ts";

declare global {
  const nex: NexPluginApi;
  const fs: FsApi;
  const process: { readonly env: EnvironmentVariables };
}

export {};
```

Use `NexScriptApi` in a separate script project. It exposes the script-only `args`, timers, `sleep`, and `wait` members.

```ts
import type {
  EnvironmentVariables,
  FsApi,
  NexScriptApi,
} from "/absolute/path/to/ext/nex-native/src/plugins/nex.d.ts";

declare global {
  const nex: NexScriptApi;
  const fs: FsApi;
  const process: { readonly env: EnvironmentVariables };
}

export {};
```

Include that declaration in the plugin's `tsconfig.json`. Use `noEmit` for JavaScript checking so `checkJs` does not write next to the source files.

```json
{
  "compilerOptions": {
    "target": "ES2020",
    "module": "CommonJS",
    "strict": true,
    "allowJs": true,
    "checkJs": true,
    "noEmit": true
  },
  "include": ["**/*.ts", "**/*.js", "**/*.d.ts"]
}
```

A TypeScript plugin can annotate its CommonJS export.

```ts
import type { PluginModule } from "/absolute/path/to/ext/nex-native/src/plugins/nex.d.ts";

interface Options {
  key?: string;
}

const plugin: PluginModule<Options> = {
  setup(options) {
    nex.action({
      name: "my_action",
      title: "My plugin action",
      run() {
        return { ok: true };
      },
    });
    if (options.key) nex.bind(options.key, "my_action");
  },
};

export = plugin;
```

A JavaScript plugin can rely on the ambient `nex` type when `checkJs` is enabled.

```js
function setup() {
  nex.action({
    name: "my_action",
    title: "My plugin action",
    run(ctx, args) {
      return { blockId: ctx.blockId, name: args.name ?? "world" };
    },
  });
}

module.exports = { setup };
```

Run the project check without emitting files:

```sh
tsc --noEmit
```

Compile TypeScript sources to ES2020 CommonJS when the plugin loads emitted JavaScript:

```sh
tsc -p . --noEmit false --outDir dist
```

Copy the emitted `dist/init.js` into the plugin directory as `init.js`. Nex loads JavaScript files, so the plugin must contain that copied entry file.

The type module includes setup, action and bind callbacks, typed events, session methods and results, layouts, blocks, picker results, exec results, files, and the script-only API. Keep user action data typed in your own interfaces. The API does not use `any` or an open string map for protocol methods.

### 1.6 Coding conventions

**Modules.** Use CommonJS. Export `{ setup }` from an entry file. Export named helpers from `lib/` modules. Keep one purpose per module.

**Names.** Use `camelCase` for functions, variables, protocol fields, and API calls. Use `snake_case` for user option keys and action names when those names come from existing Rex plugins. Action argument names come from the caller. Custom data stays unchanged.

**Results.** Return plain objects or nullish values. Use explicit `{ error }` or `{ ok: false, error }` results inside helpers. Throw `Error` for failures that a person must see.

**JavaScript.** The VM supports ES2020 syntax. Use `?.`, `??`, spread, destructuring, `Map`, `Set`, and array methods. Avoid `??=`, `||=`, and `String.prototype.replaceAll`.

**Names in scope.** Do not shadow a function with a local of the same name. A declaration such as `const job = job(...)` causes a temporal dead zone error.

**Shell commands.** Quote each value placed in a shell string.

```js
const quoteShell = (value) => `'${String(value).replace(/'/g, "'\\''")}'`;
```

**Values sent out.** Omit optional keys instead of assigning `undefined`. Nex drops `undefined` object keys. It turns `undefined` array entries into `null`.

**Strings.** Keep user-facing text in one table per language. Build the table in a `makeStrings(language)` function. Select it from an option or the environment.

**Configuration.** Read options once in `setup`. Pass the resolved object to helpers.

### 1.7 Limits and synchronous behavior

- **Plugin VM.** Setup, actions, and event handlers share one plugin VM and one plugin thread. `rex do <action>` runs the registered action in that VM.
- **File scripts.** `rex do file.js` and `rex do -e` run in a separate VM on the command connection thread.
- **Host calls are synchronous.** `nex.ui.pick`, `nex.ui.input`, `nex.exec`, `nex.call`, `nex.invoke`, and `nex.wait` block the calling VM until they finish. They do not return promises.
- **Pickers block.** A picker or input blocks the calling VM while the person answers.
- **Exec start blocks without detach.** `nex.exec.start(argv, opts)` runs the program before it returns when `detach` is false. Its `wait()` returns the stored result. With `detach: true`, Nex starts the program and returns a handle whose `wait()` returns at once.
- **Timers belong to file scripts.** `nex.after`, `nex.every`, `nex.sleep`, and `nex.wait` exist in `rex do file.js` and `rex do -e`. They are `undefined` in plugin actions and `rex do <action>`.
- **Supported host calls.** Unsupported methods throw `Nex does not support ... yet`. See 2.6.
- **No network API.** There is no `fetch`. Use `nex.exec(["curl", ...])` or a program in `bin/`.
- **No Node.js modules.** `require` loads JavaScript files. `fs` is a small synchronous file API.
- **ES2020 values.** QuickJS uses ES2020 `number`. BigInt-specific APIs are outside the plugin contract.

### 1.8 State and files

| Kind | Location | Example |
|---|---|---|
| User config for another tool | the tool's own file | `~/.config/rex/routines.json` |
| Plugin state | `$XDG_STATE_HOME/<plugin>` (`~/.local/state/<plugin>`) | run records and caches |
| Temporary files | `$TMPDIR` or `/tmp/<plugin>-...` | one-shot scripts |
| Credentials | macOS Keychain | API tokens |

File rules:

- Call `fs.mkdir(path)` before writing into a new folder.
- Write atomically. Write `path.tmp`, then call `fs.rename(path.tmp, path)`.
- Keep personal data private. Use mode `700` through `chmod` or a shell call.
- Read a tool's configuration at use time.
- Use `process.env.HOME` and the XDG variables.

### 1.9 Long-running work

An action must return quickly. Use one of these patterns for long-running work.

Open a pane and let its shell run the command.

```js
const split = nex.session.newSplit({
  anchorId: ctx.blockId,
  direction: "vertical",
  side: "after",
  focus: true,
  layout: nex.layout.block({
    flavor: "com.superlogical.terminal.shell",
    options: { cwd: dir, command: ["make", "test"] },
  }),
});
return { blockId: split.blockIds[0] };
```

Start a detached process for a watcher or scheduler.

```js
nex.exec.start(
  [process.env.SHELL || "/bin/sh", "-c", "exec my-watcher"],
  { cwd: dir, detach: true },
);
```

Write a pid file and check it before starting a second instance.

### 1.10 Settings, tests, and debugging

- **Reload:** edit the file, then reload plugins in Settings ▸ Plugins or run `rex config reload`. Nex creates a new VM and calls `setup` again.
- **Logs:** call `nex.log("info" | "warn" | "error", message)`. Action errors also show as toasts.
- **Syntax check:** run `node --check file.js` on every JavaScript file.
- **Type check:** run `tsc --noEmit` in the plugin project with the settings in 1.5.
- **Load test:** this Rust test loads a config folder and reports plugin errors.

  ```sh
  NEX_LOAD_DIR=$HOME/.config/nex cargo test --manifest-path ext/nex-native/Cargo.toml \
    --lib plugins::tests::load_dir_from_env -- --ignored --nocapture
  ```

  Good output has `"errors": []` and `null` for each plugin `error` field.

- **Node helper tests:** pure modules can run in Node. Stub their globals.

  ```js
  global.fs = { read: () => undefined, exists: () => false };
  const pom = require("./lib/maven/pom.js");
  console.log(pom.parse("/x/pom.xml"));
  ```

- **Run an action:** use `rex do my_action key=value`. Nex parses `true` and `false` as booleans and integers as numbers. Other values arrive as strings. A `--flag` argument arrives as `true`. A bare word without `--` and without `=` is a usage error.
- **Run a script:** use `rex do path/to/script.js key=value` or `rex do -e 'code'`. Scripts have the script-only `nex` API and no setup call. See 2.9.

### 1.11 The bundled OpenCat Video plugin

On macOS, Nex ships one plugin inside its own binary: `opencat-video`. It renders an OpenCat HTML composition to a video with the OpenCat program and plays the video beside the terminal. Users install nothing.

- The code lives in `ext/nex-native/src/plugins/bundled/opencat-video.js`. Nex evaluates it in memory. Its `ctx.dir` names `plugins/opencat-video` as if the folder existed.
- It needs no `plugins.json` entry. Settings ▸ Plugins lists it as "OpenCat Video". The switch turns it off. The `opencatPath` option points at the OpenCat binary.
- The action `opencat_video` takes an optional `source`. Without `source`, it renders the pane's `index.html`. With a video path, it opens that video.
- The action finds OpenCat in this order: the `opencatPath` option, `OPENCAT_PATH`, `NEX_OPENCAT`, `PATH`, then the binary built in the folder beside the Nex source (`../opencat/target/release/opencat`).
- The action queues `"nex.video"` for the app, which renders it and shows a video panel beside the terminal. See "Clients and queued work" in 2.6. When the panel closes, the app sends `video.panel_closed`. The plugin removes the temporary render folder then.
- The preview renders at half the composition's size. The export button asks where to save first, then re-renders the composition at its full size into a temporary folder beside the chosen file, moves the result into place, and removes the temporary folder. Cancelling the dialog starts no render.

---

## 2. API reference

All names below are globals in every plugin module unless marked otherwise. Use `nex` for new code. Section 2.10 describes the retained `rex` interface.

### 2.1 Globals

| Global | Description |
|---|---|
| `module`, `exports`, `require`, `__filename`, `__dirname` | CommonJS. |
| `nex` | The camelCase plugin API. |
| `rex` | The retained Rex-compatible plugin API. |
| `fs` | Synchronous file helpers. `nex.fs` is the same object. |
| `process.env` | Read-only environment variables. Missing names read as `undefined`. |

`require(name)` resolves in this order:

1. `./x`, `../x`, or `/abs/x`: relative to the current file, with `.js`, `/init.js`, and `/index.js` appended in turn.
2. `plugins.<id>`: `plugins/<id>/init.js`, `index.js`, then `plugins/<id>.js`.
3. `plugins/<path>`: `plugins/<path>` with the same suffixes.
4. A bare name `foo`: current folder, its `lib/`, its `js/`, then the config folder and its `lib/` and `js/`. A dotted name `a.b` also tries `a/b.js`.

Nex caches modules per VM by resolved path.

### 2.2 `fs`

| Call | Returns |
|---|---|
| `fs.read(path)` | File text, or `undefined` when missing or unreadable. |
| `fs.write(path, text)` | `true`. Creates parent folders. |
| `fs.append(path, text)` | `true`. Creates parent folders. |
| `fs.mkdir(path)` | `true`. Creates all parent folders. |
| `fs.remove(path)` | `true`. Removes a file or folder tree. Missing paths are fine. |
| `fs.rename(from, to)` | `true`. Creates target parent folders. |
| `fs.list(path)` | Sorted file names, or `[]` when missing. |
| `fs.exists(path)` | Boolean. |
| `fs.isDir(path)` | Boolean. |
| `fs.mtime(path)` | Seconds since the epoch, or `undefined`. |

Write failures throw an `Error`.

### 2.3 Registration, logging, and invocation

| Call | Description |
|---|---|
| `nex.action(spec)` | Registers an action. Throws when `name` or `run` is missing. A later action with the same name replaces the earlier action. |
| `nex.bind(key, target)` | Binds a key to an action name or function. |
| `nex.log(level, message)` | Logs at `"info"`, `"warn"`, or `"error"`. |
| `nex.version`, `nex.app` | `"1.0.1"` and `"nex"`. |
| `nex.stop(code)` | Ends the current action or script. |
| `nex.invoke(name, args)` | Runs an action by name. Local actions run directly. A script asks the app. Throws on action errors. |
| `nex.servers()` | Returns `[]`. |
| `nex.server(label)` | Always throws because Nex has one server. |

`nex.invoke` preserves the action result. An action that returns `undefined` gives `undefined` for a local call and `null` through the app. Inside an action, `nex.args` and context fields switch to the inner action. They return to the outer action in a `finally` path.

### 2.4 JSON

| Call | Description |
|---|---|
| `nex.json.encode(value)` | JSON text. Throws for a function or non-JSON value. |
| `nex.json.decode(text)` | Decoded JSON value. Throws for invalid JSON. |

JSON functions do not rename keys. Your JSON data stays unchanged.

### 2.5 UI

#### `nex.ui.pick(options)`

This call shows a Command Palette picker. It returns `undefined` when cancelled.

| Option | Description |
|---|---|
| `title` | Picker title. |
| `placeholder` | Filter field placeholder. |
| `items` | Strings, or objects `{ id, title?, subtitle?, description? }`. |
| `value` | Initial filter text. |
| `multiple` | Returns an array of one selected value. |
| `allowOther` | Adds typed text as an answer. |

The picker returns the actual `id` value. A string item returns that string. An item object returns its `id` with the same type. With `multiple: true`, it returns an array with one value. With `allowOther: true`, typed text returns `{ text: "..." }`. Typed text is never wrapped in an array. The picker ignores an item's `value` property and uses `id`.

#### `nex.ui.input(options)`

This call shows one text field. It returns the text or `undefined` when cancelled.

| Option | Description |
|---|---|
| `title` or `prompt` | Prompt text. |
| `placeholder` | Placeholder. |
| `value` or `default` | Initial text. |

### 2.6 Host calls

`nex.call(method, params)` asks the app to perform a supported operation. The method name and fields use camelCase. `nex.session.<method>(params)` does the same and fills `sessionId` from `nex.sessionId` when the field is absent. In a script, pass `sessionId` explicitly.

`nex.session` has an enumerable method for every supported session operation. Use `Object.keys(nex.session)` to list them.

The mapper changes only known protocol fields. It does not rename user data in action arguments, action results, JSON, picker items, or arbitrary object fields. It preserves `null`, arrays, the order of data, and the runtime type of picker ids.

Host ids arrive as strings, including `sessionId`, `windowId`, `blockId`, `layerId`, and the `...Ids` arrays. Inputs accept strings or numbers. Treat returned ids as opaque strings and pass them back unchanged.

The main field mappings are:

| `nex` input | Host wire field |
|---|---|
| `sessionId` | `session_id` |
| `windowId` | `window_id` |
| `blockId` | `block_id` |
| `anchorId` | `anchor_id` |
| `anchorBlockId` | `anchor_block_id` |
| `layerId` | `layer_id` |
| `windowLabel` | `window_label` |
| `initialWindows` | `initial_windows` |
| layout `initialInput` | `initial_input` |
| layout `exit.onCompletion` | `exit.on_completion` |
| picker `allowOther` | `allow_other` |
| exec `timedOut` | `timed_out` |

Responses use camelCase for `sessionId`, `windowId`, `blockId`, `layerId`, `clientId`, `activeWindowId`, `windowIds`, `blockIds`, `focusedBlockId`, `creatorName`, and `effectiveApp`.

#### Sessions, tabs, and panes

| Method | Parameters | Returns |
|---|---|---|
| `nex.session.list()` | none | `{ sessions: [{ sessionId, label, windowIds, activeWindowId }] }` |
| `nex.session.view(params)` | `{ sessionId?, blockId? }` | `{ sessionId, label, activeWindowId, windowId, windows }` |
| `nex.session.create(params)` | `{ label?, initialWindows?: [{ windowLabel?, layout? }] }` | `{ sessionId, windowId, windowIds, blockIds }` |
| `nex.session.newWindow(params)` | `{ sessionId?, windowLabel?, focus?, layout }` | `{ windowId, blockIds }` |
| `nex.session.newSplit(params)` | `{ sessionId?, anchorId?, direction, side, focus?, ratio?, layout }` | `{ blockIds }` with one pane |
| `nex.session.closeWindow(params)` | `{ sessionId?, windowId }` | `{}` |
| `nex.session.focusBlock(params)` | `{ blockId }` | `{}` |
| `nex.session.setBlockLabel(params)` | `{ blockId, label }` | `{}` |
| `nex.session.select(params)` | `{ sessionId, windowId? }` | `{}` |
| `nex.session.listBlocks(params)` | `{ sessionId? }` | `{ blocks }` |
| `nex.session.describeBlock(params)` | `{ blockId }` | `{ block }` |

`Window` has `{ windowId, label, focusedBlockId, layers }`. `label` may be `null` when the tab uses its automatic title.

`Layer` has `{ layerId, kind: "tiled" | "floating", blocks, state?, bounds? }`.

`Block` has `{ blockId, windowId, layerId, sessionId, label, title, focused, placed, creatorName, placement, owner }`.

`direction` names the cut axis. `"vertical"` puts a new pane below the anchor. `"horizontal"` puts it to the right. `side: "before"` puts it above or left. `ratio` is the share the anchor keeps and is clamped to 0.1 through 0.9.

#### Floating panes and moving blocks

| Method | Parameters | Returns |
|---|---|---|
| `nex.session.newLayer(params)` | `{ sessionId?, anchorId?, windowId?, bounds?, focus?, layout }` | `{ layerId, blockIds }` |
| `nex.session.floatBlock(params)` | `{ blockId, bounds? }` | `{ layerId, blockIds }` |
| `nex.session.setLayerState(params)` | `{ layerId, state: "normal" \| "minimized" }` | `{}` |
| `nex.session.closeLayer(params)` | `{ layerId }` | `{}` |
| `nex.session.moveBlock(params)` | `{ blockId, anchorBlockId, direction, side }` | `{}` |
| `nex.session.newBlock(params)` | `{ sessionId?, scope?, ...layout }` | `{ blockId }` for a hidden pane |
| `nex.session.detachBlock(params)` | `{ blockId }` | `{}` |
| `nex.call("block.close", params)` | `{ blockId }` | `{}` |

`bounds` is `[x, y, width, height]` in fractions of the tab, or `{ x, y, width, height }`. `moveBlock` also accepts `anchorId` as an alias for `anchorBlockId`.

Use `moveBlock` to place a hidden pane. A floating layer holds one pane on Nex.

#### Layouts

`nex.layout.block(options)` returns a layout object for a new pane.

```js
const layout = nex.layout.block({
  label: "build",
  options: {
    cwd: "/path",
    command: ["make", "test"],
    exit: { onCompletion: true },
    initialInput: "echo hi\n",
  },
});
```

Nex opens the pane with a shell and types the command into that shell. The command uses the person's `PATH`. The shell stays after the command unless `exit.onCompletion` is true. `nex.layout.block` accepts the same nesting as the host, including `{ block: { ... } }`.

#### Blocks

`nex.block.call(creator, method, args)` calls a method on one pane. Use `"com.superlogical.terminal"` as `creator`. `args.blockId` defaults to the current action pane. `args.sessionId` is optional. In a script, pass `blockId`.

| Method | Extra parameters | Returns |
|---|---|---|
| `process` | none | `{ foreground: { cwd, command, name, pid } }` |
| `pwd` | none | `{ path, pwd }` |
| `title` | none | `{ title }` |
| `programStatus` | none | `{ records: [{ app, effectiveApp, state, msg }] }` |
| `listDir` | `{ path?, files?, limit? }` | `{ status: "ok", path, entries: [{ name, file, size }], truncated }` or `{ status: "not_found", path }` |
| `downloadBegin` | `{ path }` | `{ path, name, size }` with the file's full path |

`nex.call("block.method", { method, blockId, ... })` uses the same camelCase method names. This API cannot read pane text. To get terminal output, run a program that writes a file.

#### Clients and queued work

| Call | Description |
|---|---|
| `nex.client.list()` | Returns `{ clients: [{ clientId: "nex", info: { kind: "app", name: "Nex" } }] }`. |
| `nex.client.perform({ action: "session.select", args })` | Shows a tab. |
| `nex.client.queue("session.select", args)` | Runs an app action after the current action returns. |
| `nex.client.queue("nex.video", args)` | Opens a video panel beside the terminal. The bundled `opencat-video` plugin queues it. |

`nex.client.queue` works only inside an action. Nex drops queued work when an action throws. Nex supports `"session.select"` and `"nex.video"` as queued actions. `nex.video` takes `{ op: "open", window_id, kind, title, name?, source, out?, cwd?, argv?, env? }`. `kind: "render"` runs `argv` to render `source` into `out`. `kind: "video"` plays `source`. The arguments keep their keys unchanged.

#### Unsupported calls

- `nex.servers()` returns `[]` and `nex.server(label)` throws.
- `session.attach` and `session.detach` return `{}`.
- An unknown method throws `Nex does not support <method> yet`.

### 2.7 Running programs: `nex.exec`

```js
const result = nex.exec(
  ["git", "-C", dir, "status", "--porcelain"],
  { timeout: 10 },
);
```

The result has `{ ok, code, stdout, stderr, timedOut }`.

- `argv` is an array of strings or one string. A string runs through `/bin/sh -c` on Unix and `cmd /C` on Windows.
- If `argv[0]` is `rex` or a path ending in `/rex`, Nex handles `ls`, `new`, `window new`, and `version` itself. It passes other commands to `rex ...` on the child's `PATH`. This lets a plugin run another action through `rex do <action>`.
- A spawn failure throws. A non-zero exit or timeout returns a result. Check `result.ok`.
- On timeout, `timedOut` is `true`, `stderr` ends with `timed out`, and `code` can be `null`.
- `stdout` and `stderr` are UTF-8 strings decoded with replacement for invalid bytes.

Options are `cwd`, `env`, `stdin`, and `timeout` in seconds. `env` merges into the child environment. A `false` or `null` value removes that variable. Environment keys and values stay unchanged. Nex converts non-string JSON values to text for the child environment.

`nex.exec.start(argv, options)` returns `{ wait() }`. Without `detach`, Nex runs the program before `start` returns, and `wait()` returns the stored result. With `detach: true`, Nex starts the program with no input and drops its output. `wait()` returns `{ ok: true, code: null, stdout: "", stderr: "", timedOut: false }` at once.

### 2.8 Events

`nex.on(event, handler)` calls `handler(context, data)` when the app sends an event. It returns `{ cancel() }`. A handler error goes to the log and does not stop other handlers.

Use camelCase event names. Both flat names and dotted names are available.

| Event | `context` | `data` |
|---|---|---|
| `terminalTitleChanged` or `terminal.titleChanged` | `{ sessionId, windowId, blockId }` | `{ title, owner: { pid } }` |
| `terminalPwdChanged` or `terminal.pwdChanged` | same | `{ pwd, owner: { pid } }` |
| `terminalProcessChanged` or `terminal.processChanged` | same | `{ foreground: { cwd, command, name, pid } }` |
| `sessionCreated` | `{ sessionId }` | `{ sessionId }` |
| `clientChanged` | `{ sessionId }` | `{ clientId: "nex", sessionId, windowId }` |
| `video.panel_closed` | `{}` | `{ out }`, the render file the closed panel played |

Events arrive on the plugin thread between actions. A handler must return quickly. The handler receives the event context and data as its two arguments.

### 2.9 Scripts

`rex do file.js key=value` and `rex do -e 'code'` run a file script in a separate VM on the connection thread. A file script does not run setup. It has the same `nex` calls and these script-only members:

- `nex.args`: the parsed script arguments. `true` and `false` become booleans, integers become numbers, and other values become strings. A `--flag` argument becomes `true`.
- `nex.blockId`: the pane for the script, or `null`. `nex.sessionId`, `nex.windowId`, `nex.clientId`, `nex.origin`, and `nex.cwd` are `undefined`.
- `nex.sleep(seconds)`: blocks the script.
- `nex.after(seconds, callback)` and `nex.every(seconds, callback)`: timers with `cancel()` handles. The script runs until all timers and event handlers finish or `nex.stop(code)` ends it.
- `nex.wait(event, filter?, timeout?)`: waits for an event whose camelCase fields in `data` or `context` match `filter`. It returns camelCase event data. It returns `undefined` on timeout or when the script ends. A number in the second argument is the timeout in seconds.
- `nex.stop(code)`: ends the script. Code `0` exits successfully. Other codes become the command exit code.

The script return value and `rex do` output are JSON. `nex.log` lines print as the script runs.

`rex do <action> key=value` invokes a registered action in the plugin VM. Nex parses its arguments with the same rules. The action receives `origin: "rex do"` and can read the parsed values from `args` or `nex.args`.

The same script API is available on `rex` with its original names and fields: `rex.args`, `rex.block_id`, `rex.sleep`, `rex.after`, `rex.every`, `rex.wait`, and `rex.stop`.

### 2.10 Retained `rex` API

The global `rex` interface remains for existing plugins and the `rex` command. Its method names, parameters, results, options, and event names keep their Rex-compatible `snake_case` shape. The host mapping is the same one used by `nex`.

| `nex` | Retained `rex` |
|---|---|
| `nex.action(spec)` | `rex.action(spec)` with snake_case `run` context and `rex.args` |
| `nex.bind(key, target)` | `rex.bind(key, target)` |
| `nex.ui.pick({ allowOther })` | `rex.ui.pick({ allow_other })` |
| `nex.session.newSplit(params)` | `rex.session.new_split(params)` |
| `nex.session.listBlocks(params)` | `rex.session.list_blocks(params)` |
| `nex.call("session.newSplit", params)` | `rex.call("session.new_split", params)` |
| `nex.block.call(creator, "programStatus", args)` | `rex.block.call(creator, "program_status", args)` |
| `nex.exec.start(argv, options).wait().timedOut` | `rex.exec.start(argv, options).wait().timed_out` |
| `nex.on("terminalTitleChanged", handler)` | `rex.on("terminal.title_changed", handler)` |

`rex.call` accepts the original Rex method names. `rex.session` keeps its original behavior and fills `session_id` from the active action. `rex` results, events, errors, cancellation, `STOP`, and queued work keep their original semantics.

The command-line interface keeps its Rex-compatible JSON. `nex.json` also keeps action and user data unchanged. Only known host protocol fields cross the mapping boundary.

### 2.11 Host limits summary

| Area | Nex behavior |
|---|---|
| Actions, binds, pickers, input, layouts, sessions, tabs, splits, floating panes, block calls, exec, events, invoke, stop | Supported |
| Clients | One, the Nex app. The action context uses `clientId: "1"`. The client list uses `clientId: "nex"`. |
| Remote servers | None. `servers()` is empty and `server()` throws. |
| Floating panes | Supported. Each floating layer holds one pane. |
| `session.attach` and `session.detach` | Supported as no-ops. |
| String IDs | Host results arrive as strings. Inputs also accept numbers without changing plugin data. |

To add a host operation, add the call in `ext/nex-native/src/plugins/mod.rs`, answer it in `answer()` in `src/state/plugins.ts`, and map both its fields and its supported method name in `ext/nex-native/src/plugins/rex.js`.
