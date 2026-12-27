//! Rex plugins: JavaScript (QuickJS with JIT, through rquickjs) code that
//! adds actions and keys, as in Rex (`~/.config/nex/init.js`, which
//! `require`s what's in `~/.config/nex/plugins/`). The code runs on a
//! thread of its own, since the `rex` API blocks (a picker returns the
//! choice); what only the app can do (pickers, windows, splits) goes to
//! TSX as a host call and waits for its answer.
//!
//! The plugins installed in Settings need no init.js: `manage` downloads
//! them and remembers their options, and they load after it.

pub mod manage;
pub mod secret;
pub mod serve;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_channel::mpsc::UnboundedSender;
use rquickjs::context::EvalOptions;
use rquickjs::{
    Array as JsArray, Context, Coerced, Ctx, Exception, Function as JsFunction, Object as JsObject,
    String as JsString, Value as JsValue,
};
use rquickjs_jit::JitRuntime;
use serde_json::{Map, Value as Json, json};

const PRELUDE: &str = include_str!("rex.js");

/// Messages to the plugin thread.
enum Msg {
    Run { name: String, ctx: Json, args: Json },
    ExecAsync { argv: Json, opts: Json, id: u64 },
    /// `rex do <action>`: runs it and answers with what it returned.
    Do { name: String, ctx: Json, args: Json, reply: mpsc::Sender<Result<Json, String>> },
    /// A Rex event (`terminal.title_changed`, …) for `rex.on` handlers.
    Event { name: String, ctx: Json, data: Json },
    Reload,
}

struct Runtime {
    tx: mpsc::Sender<Msg>,
}

static RUNTIME: OnceLock<Mutex<Option<Runtime>>> = OnceLock::new();
static EVENTS: OnceLock<Mutex<Option<UnboundedSender<Json>>>> = OnceLock::new();
static PENDING: OnceLock<Mutex<HashMap<u64, mpsc::Sender<Json>>>> = OnceLock::new();
static NEXT_CALL: AtomicU64 = AtomicU64::new(1);

fn pending() -> &'static Mutex<HashMap<u64, mpsc::Sender<Json>>> {
    PENDING.get_or_init(Default::default)
}

fn emit(event: Json) {
    if let Some(tx) = EVENTS.get_or_init(Default::default).lock().unwrap().as_ref() {
        let _ = tx.unbounded_send(event);
    }
}

/// Where Nex's config lives: `$XDG_CONFIG_HOME/nex`, `~/.config/nex`
/// (macOS too, as Rex's `~/.config/rex`), `%APPDATA%\nex` on Windows.
/// Not `NEX_HOME`: that is where the server keeps its data.
pub fn config_dir() -> PathBuf {
    if cfg!(windows) {
        if let Ok(d) = std::env::var("APPDATA") {
            return PathBuf::from(d).join("nex");
        }
    }
    if let Ok(d) = std::env::var("XDG_CONFIG_HOME") {
        if !d.is_empty() {
            return PathBuf::from(d).join("nex");
        }
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join(".config").join("nex")
}

/// Starts the plugin thread (once) and sends its events to `events`:
/// `{ type: "state", ... }` after each load, `{ type: "host", id, kind,
/// params }` for host calls, `{ type: "error", ... }` and `{ type: "log", ...
/// }`.
pub fn start(events: UnboundedSender<Json>) {
    *EVENTS.get_or_init(Default::default).lock().unwrap() = Some(events);
    let mut rt = RUNTIME.get_or_init(Default::default).lock().unwrap();
    if let Some(rt) = rt.as_ref() {
        let _ = rt.tx.send(Msg::Reload);
        return;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("nex-plugins".into())
        .spawn(move || thread_main(rx))
        .expect("plugin thread");
    *rt = Some(Runtime { tx });
    serve::start();
}

fn send(msg: Msg) {
    if let Some(rt) = RUNTIME.get_or_init(Default::default).lock().unwrap().as_ref() {
        let _ = rt.tx.send(msg);
    }
}

/// Loads the plugins again. A call still waiting on the app (an open
/// picker) is answered "cancelled" first, so the reload doesn't wait on it.
pub fn reload() {
    for (_, tx) in pending().lock().unwrap().drain() {
        let _ = tx.send(json!({ "error": "cancelled" }));
    }
    send(Msg::Reload);
}

pub fn run(name: String, ctx: Json, args: Json) {
    send(Msg::Run { name, ctx, args });
}

pub fn exec_async(argv: Json, opts: Json) -> u64 {
    static NEXT_EXEC: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_EXEC.fetch_add(1, Ordering::Relaxed);
    send(Msg::ExecAsync { argv, opts, id });
    id
}

/// Runs action `name` and waits for what it returns (`rex do`).
///
/// While the plugin thread waits in `rex.exec`, the program it runs may
/// itself run `rex do`: the request then goes to [`NESTED`], which that
/// wait serves, instead of the queue the busy thread would never reach.
pub fn invoke(name: String, ctx: Json, args: Json) -> Result<Json, String> {
    let (reply, rx) = mpsc::channel();
    {
        let mut nested = NESTED.lock().unwrap();
        if nested.depth > 0 {
            nested.queue.push(Msg::Do { name, ctx, args, reply });
        } else {
            drop(nested);
            send(Msg::Do { name, ctx, args, reply });
        }
    }
    rx.recv().unwrap_or_else(|_| Err("Nex's plugins are not running".into()))
}

/// Scripts (`rex do`) waiting for events, each in its own VM.
type Subscriber = mpsc::Sender<(String, Json, Json)>;
static SUBSCRIBERS: Mutex<Vec<Subscriber>> = Mutex::new(Vec::new());

/// Sends a Rex event to the `rex.on` handlers: init.js's and running
/// scripts'. `ctx` is `{ session_id, window_id, block_id }`.
pub fn event(name: String, ctx: Json, data: Json) {
    SUBSCRIBERS
        .lock()
        .unwrap()
        .retain(|tx| tx.send((name.clone(), ctx.clone(), data.clone())).is_ok());
    if RUNTIME.get().is_some_and(|rt| rt.lock().unwrap().is_some()) {
        send(Msg::Event { name, ctx, data });
    }
}

/// Events from now on, for a script that listens (`rex.on`); it stops
/// getting them once the receiver is dropped.
fn subscribe() -> mpsc::Receiver<(String, Json, Json)> {
    let (tx, rx) = mpsc::channel();
    SUBSCRIBERS.lock().unwrap().push(tx);
    rx
}

/// Calls the JS `rex.on` handlers for an event. A handler's failure is
/// logged; what comes back is a script's `rex.stop`.
fn deliver(ctx: &Ctx, name: &str, ev_ctx: &Json, data: &Json) -> rquickjs::Result<()> {
    use nex_core::rexid::ids_as_text;
    let f: JsFunction = ctx.globals().get("__nex_event")?;
    f.call::<_, JsValue>((name, json_to_js(ctx, &ids_as_text(ev_ctx.clone()))?, json_to_js(ctx, &ids_as_text(data.clone()))?))?;
    Ok(())
}

/// `rex do` requests that arrive while the plugin thread is in `rex.exec`.
struct Nested {
    /// How many `rex.exec` calls the plugin thread is waiting in.
    depth: usize,
    queue: Vec<Msg>,
}

static NESTED: Mutex<Nested> = Mutex::new(Nested { depth: 0, queue: Vec::new() });

fn is_plugin_thread() -> bool {
    std::thread::current().name() == Some("nex-plugins")
}

/// Runs the `rex do` requests waiting in [`NESTED`] on this context.
fn serve_nested(ctx: &Ctx) {
    let queue = std::mem::take(&mut NESTED.lock().unwrap().queue);
    for msg in queue {
        if let Msg::Do { name, ctx: ev_ctx, args, reply } = msg {
            let _ = reply.send(do_action(ctx, &name, &ev_ctx, &args));
        }
    }
}

fn do_action(ctx: &Ctx, name: &str, ev_ctx: &Json, args: &Json) -> Result<Json, String> {
    call_action(ctx, name, ev_ctx, args)
        .and_then(|v| json_from_js(&v).map_err(|m| throw(ctx, m)))
        .map_err(|e| js_error(ctx, e))
}

/// The app's answer to host call `id`: `{ value }` or `{ error }`.
pub fn reply(id: u64, answer: Json) {
    if let Some(tx) = pending().lock().unwrap().remove(&id) {
        let _ = tx.send(answer);
    }
}

/// A QuickJS runtime with the JIT backend attached when the platform has
/// one; the interpreter alone otherwise.
fn new_runtime() -> JitRuntime {
    match JitRuntime::builder().build() {
        Ok(rt) => rt,
        Err(e) => {
            log::warn!("plugins: QuickJS JIT unavailable: {e}");
            JitRuntime::builder().build_interpreter().expect("QuickJS runtime")
        }
    }
}

/// One plugin context's QuickJS runtime and context, dropped together in
/// the right order (the JIT guard before the runtime it is attached to).
struct Vm {
    // Declared first so it is dropped first: the context must go before the
    // runtime it uses.
    ctx: Context,
    _rt: JitRuntime,
}

impl Vm {
    fn new() -> Self {
        let rt = new_runtime();
        let ctx = Context::full(&rt).expect("QuickJS context");
        Self { ctx, _rt: rt }
    }
}

fn thread_main(rx: mpsc::Receiver<Msg>) {
    loop {
        let vm = Vm::new();
        let state = load(&vm.ctx);
        emit(state);
        loop {
            match rx.recv() {
                Ok(Msg::ExecAsync { argv, opts, id }) => {
                    std::thread::spawn(move || {
                        let event = match exec(&argv, &opts) {
                            Ok(result) => json!({ "type": "exec", "id": id, "result": result }),
                            Err(e) => json!({ "type": "exec", "id": id, "error": e }),
                        };
                        emit(event);
                    });
                }
                Ok(Msg::Run { name, ctx, args }) => {
                    let err = vm.ctx.with(|cx| run_action(&cx, &name, &ctx, &args).err().map(|e| js_error(&cx, e)));
                    if let Some(message) = err {
                        emit(json!({ "type": "error", "action": name, "message": message }));
                    }
                }
                Ok(Msg::Do { name, ctx, args, reply }) => {
                    let r = vm.ctx.with(|cx| do_action(&cx, &name, &ctx, &args));
                    let _ = reply.send(r);
                }
                Ok(Msg::Event { name, ctx, data }) => {
                    let err = vm.ctx.with(|cx| deliver(&cx, &name, &ctx, &data).err().map(|e| js_error(&cx, e)));
                    if let Some(message) = err {
                        log::warn!("plugins: {name} handler: {message}");
                    }
                }
                Ok(Msg::Reload) => break,
                Err(_) => return,
            }
        }
    }
}

/// The message a person reads from a failed JS call: the exception's
/// message, without QuickJS's stack trace.
fn value_message(v: &JsValue) -> String {
    if let Some(obj) = v.as_object() {
        if let Some(ex) = Exception::from_object(obj.clone()) {
            if let Some(m) = ex.message() {
                return m;
            }
        }
        if let Ok(Some(m)) = obj.get::<_, Option<Coerced<String>>>("message") {
            return m.0;
        }
    }
    if v.is_string() {
        if let Ok(s) = v.as_string().expect("string").to_string() {
            return s;
        }
    }
    if v.is_undefined() || v.is_null() {
        return String::new();
    }
    v.get::<Coerced<String>>().map(|s| s.0).unwrap_or_else(|_| format!("{v:?}"))
}

fn js_error(ctx: &Ctx, e: rquickjs::Error) -> String {
    if e.is_exception() {
        let v = ctx.catch();
        value_message(&v)
    } else {
        e.to_string()
    }
}

/// Throws `message` as a JS Error; use as `map_err(|m| throw(&ctx, m))`.
fn throw(ctx: &Ctx, message: impl AsRef<str>) -> rquickjs::Error {
    Exception::throw_message(ctx, message.as_ref())
}

fn json_to_js<'js>(ctx: &Ctx<'js>, v: &Json) -> rquickjs::Result<JsValue<'js>> {
    Ok(match v {
        Json::Null => JsValue::new_null(ctx.clone()),
        Json::Bool(b) => JsValue::new_bool(ctx.clone(), *b),
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                match i32::try_from(i) {
                    Ok(i) => JsValue::new_int(ctx.clone(), i),
                    Err(_) => JsValue::new_float(ctx.clone(), i as f64),
                }
            } else {
                JsValue::new_float(ctx.clone(), n.as_f64().unwrap_or(0.0))
            }
        }
        Json::String(s) => JsString::from_str(ctx.clone(), s)?.into_value(),
        Json::Array(a) => {
            let arr = JsArray::new(ctx.clone())?;
            for (i, item) in a.iter().enumerate() {
                arr.set(i, json_to_js(ctx, item)?)?;
            }
            arr.into_value()
        }
        Json::Object(o) => {
            let obj = JsObject::new(ctx.clone())?;
            for (k, item) in o {
                obj.set(k.as_str(), json_to_js(ctx, item)?)?;
            }
            obj.into_value()
        }
    })
}

fn json_from_js(v: &JsValue) -> Result<Json, String> {
    if v.is_undefined() || v.is_null() {
        return Ok(Json::Null);
    }
    if let Some(b) = v.as_bool() {
        return Ok(Json::Bool(b));
    }
    if v.is_int() {
        if let Some(i) = v.as_int() {
            return Ok(Json::from(i));
        }
    }
    if let Some(f) = v.as_number() {
        return Ok(serde_json::Number::from_f64(f).map(Json::Number).unwrap_or(Json::Null));
    }
    if v.is_string() {
        let s = v.as_string().ok_or("not a string")?.to_string().map_err(|e| e.to_string())?;
        return Ok(Json::String(s));
    }
    if v.is_array() {
        let arr = v.as_array().ok_or("not an array")?;
        let mut out = Vec::with_capacity(arr.len());
        for item in arr.iter::<JsValue>() {
            let item = item.map_err(|e| e.to_string())?;
            out.push(json_from_js(&item)?);
        }
        return Ok(Json::Array(out));
    }
    if v.is_function() {
        return Err("cannot convert a function to JSON".into());
    }
    if v.is_object() {
        let obj = v.as_object().ok_or("not an object")?;
        let mut map = Map::new();
        for key in obj.keys::<std::string::String>() {
            let key = key.map_err(|e| e.to_string())?;
            let val: JsValue = obj.get(&key).map_err(|e| e.to_string())?;
            if val.is_undefined() {
                continue;
            }
            map.insert(key, json_from_js(&val)?);
        }
        return Ok(Json::Object(map));
    }
    Ok(Json::Null)
}

fn run_action(ctx: &Ctx, name: &str, ev_ctx: &Json, args: &Json) -> rquickjs::Result<()> {
    call_action(ctx, name, ev_ctx, args).map(drop)
}

/// Runs an action and gives back what it returned.
fn call_action<'js>(ctx: &Ctx<'js>, name: &str, ev_ctx: &Json, args: &Json) -> rquickjs::Result<JsValue<'js>> {
    let run: JsFunction = ctx.globals().get("__nex_run")?;
    let ev_ctx = nex_core::rexid::ids_as_text(ev_ctx.clone());
    run.call::<_, JsValue>((name, json_to_js(ctx, &ev_ctx)?, json_to_js(ctx, args)?))
}

/// Sets up `rex`, runs init.js, loads the plugins Nex manages and reports
/// what they registered.
fn load(context: &Context) -> Json {
    let dir = config_dir();
    // Rex plugins keep their files in Rex's config folder beside ours
    // (rex-routines locks `~/.config/rex/routines.json` with a mkdir), which
    // Rex makes on install and a Mac without Rex doesn't have.
    if let Some(parent) = dir.parent() {
        let _ = std::fs::create_dir_all(parent.join("rex"));
    }
    load_from(context, &dir)
}

fn load_from(context: &Context, dir: &std::path::Path) -> Json {
    let init = dir.join("init.js");
    context.with(|ctx| {
        let mut errors: Vec<String> = Vec::new();
        if let Err(e) = install(&ctx, dir) {
            errors.push(js_error(&ctx, e));
        } else if init.is_file() {
            let loaded = std::fs::read_to_string(&init)
                .map_err(|e| e.to_string())
                .and_then(|code| {
                    let path = init.to_string_lossy().replace('\\', "/");
                    let eval: JsFunction = ctx.globals().get("__nex_eval_file").map_err(|e| js_error(&ctx, e))?;
                    eval.call::<_, JsValue>((path, code)).map(|_| ()).map_err(|e| js_error(&ctx, e))
                });
            if let Err(e) = loaded {
                errors.push(e);
            }
        }
        let manifest = manage::read(dir).unwrap_or_else(|e| {
            errors.push(e);
            Default::default()
        });
        let mut ids = installed_plugins(dir);
        #[cfg(target_os = "macos")]
        if !ids.iter().any(|n| n == BUNDLED_PLUGIN.0) {
            ids.push(BUNDLED_PLUGIN.0.to_owned());
        }
        ids.sort();
        let plugins: Vec<Json> = ids
            .into_iter()
            .map(|id| {
                let mut entry = manifest.get(&id).cloned().unwrap_or_default();
                #[cfg(target_os = "macos")]
                if id == BUNDLED_PLUGIN.0 && !manifest.contains_key(&id) {
                    entry.enabled = true;
                }
                // init.js's own options win: loading it twice would undo them.
                let by_init = is_loaded(&ctx, &id);
                let error = (entry.enabled && !by_init)
                    .then(|| plugin_setup_error(&ctx, dir, &id, &entry.options))
                    .flatten();
                json!({
                    "id": id,
                    "enabled": entry.enabled || by_init,
                    "byInit": by_init,
                    "options": entry.options,
                    "repository": entry.repository,
                    "commit": entry.commit,
                    "error": error,
                })
            })
            .collect();
        let state = state_of(&ctx);
        json!({
            "type": "state",
            "configDir": dir.to_string_lossy(),
            "init": init.is_file(),
            "plugins": plugins,
            "actions": state.get("actions").cloned().filter(Json::is_array).unwrap_or_else(|| json!([])),
            "binds": state.get("binds").cloned().filter(Json::is_array).unwrap_or_else(|| json!([])),
            "errors": errors,
        })
    })
}

fn state_of(ctx: &Ctx) -> Json {
    let state = ctx
        .globals()
        .get::<_, JsFunction>("__nex_state")
        .and_then(|f| f.call::<_, JsValue>(()))
        .and_then(|v| json_from_js(&v).map_err(|m| throw(ctx, m)));
    match state {
        Ok(s) => s,
        Err(e) => {
            let m = js_error(ctx, e);
            if !m.is_empty() {
                log::warn!("plugins: state: {m}");
            }
            json!({})
        }
    }
}

fn is_loaded(ctx: &Ctx, id: &str) -> bool {
    match ctx.globals().get::<_, JsFunction>("__nex_loaded_plugin").and_then(|f| f.call::<_, bool>((id,))) {
        Ok(v) => v,
        Err(e) => {
            let _ = js_error(ctx, e);
            false
        }
    }
}

/// `require("plugins.<id>").setup(options, ctx)`. A plugin keeps its
/// modules in its own folder and its `lib/` folder (on the require path
/// first); `ctx.dir` is the plugin's folder, as Rex plugin managers pass it.
fn set_up(ctx: &Ctx, dir: &std::path::Path, id: &str, options: &Map<String, Json>) -> rquickjs::Result<()> {
    let f: JsFunction = ctx.globals().get("__nex_setup")?;
    let root = dir.to_string_lossy().replace('\\', "/");
    f.call::<_, JsValue>((id, root, json_to_js(ctx, &Json::Object(options.clone()))?)).map(|_| ())
}

#[cfg(target_os = "macos")]
const BUNDLED_PLUGIN: (&str, &str) = ("opencat-video", include_str!("bundled/opencat-video.js"));

fn bundled_default_on(id: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        return id == BUNDLED_PLUGIN.0;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = id;
        false
    }
}

#[cfg(target_os = "macos")]
fn bundled_on_disk(dir: &std::path::Path, id: &str) -> bool {
    let plugins = dir.join("plugins");
    plugins.join(id).exists() || plugins.join(format!("{id}.js")).exists()
}

#[cfg(target_os = "macos")]
fn dev_sibling_opencat() -> String {
    match std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().and_then(|p| p.parent()).and_then(|nex| nex.parent()) {
        Some(projects) => projects.join("opencat").join("target").join("release").join("opencat").to_string_lossy().into_owned(),
        None => String::new(),
    }
}

#[cfg(target_os = "macos")]
fn bundled_setup(ctx: &Ctx, dir: &std::path::Path, id: &str, options: &Map<String, Json>) -> rquickjs::Result<()> {
    let code = BUNDLED_PLUGIN.1.replace("@OPENCAT_DEV@", &dev_sibling_opencat());
    let eval: JsFunction = ctx.globals().get("__nex_eval_file")?;
    let virtual_path = format!("{}/plugins/{}/init.js", dir.to_string_lossy().replace('\\', "/"), id);
    let exports = eval.call::<_, JsValue>((virtual_path.clone(), code))?;
    let exports = exports.as_object().ok_or_else(|| throw(ctx, "the bundled plugin has no setup"))?;
    let setup: JsFunction = exports.get::<_, JsFunction>("setup")?;
    let meta = JsObject::new(ctx.clone())?;
    meta.set("id", id)?;
    meta.set("dir", virtual_path.rsplit_once('/').map(|(d, _)| d.to_owned()).unwrap_or_default())?;
    setup.call::<_, JsValue>((json_to_js(ctx, &Json::Object(options.clone()))?, meta))?;
    Ok(())
}

fn plugin_setup_error(ctx: &Ctx, dir: &std::path::Path, id: &str, options: &Map<String, Json>) -> Option<String> {
    #[cfg(target_os = "macos")]
    if id == BUNDLED_PLUGIN.0 && !bundled_on_disk(dir, id) {
        return bundled_setup(ctx, dir, id, options).err().map(|e| js_error(ctx, e));
    }
    set_up(ctx, dir, id, options).err().map(|e| js_error(ctx, e))
}

/// What's in plugins/: directories and .js files, by name.
fn installed_plugins(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join("plugins"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let path = e.path();
            if path.is_dir() {
                Some(name)
            } else {
                name.strip_suffix(".js").map(str::to_owned)
            }
        })
        .collect();
    names.sort();
    names
}

#[rquickjs::function]
fn nex_json_encode<'js>(cx: Ctx<'js>, value: JsValue<'js>) -> rquickjs::Result<String> {
    let j = json_from_js(&value).map_err(|m| throw(&cx, m))?;
    serde_json::to_string(&j).map_err(|e| throw(&cx, e.to_string()))
}

#[rquickjs::function]
fn nex_json_decode<'js>(cx: Ctx<'js>, text: Coerced<String>) -> rquickjs::Result<JsValue<'js>> {
    let j: Json = serde_json::from_str(&text.0).map_err(|e| throw(&cx, e.to_string()))?;
    json_to_js(&cx, &j)
}

#[rquickjs::function]
fn nex_host<'js>(cx: Ctx<'js>, kind: Coerced<String>, params: JsValue<'js>) -> rquickjs::Result<JsValue<'js>> {
    let params = json_from_js(&params).map_err(|m| throw(&cx, m))?;
    let params = if params.is_null() { json!({}) } else { params };
    let answer = nex_core::rexid::ids_as_text(host_call(&kind.0, params));
    json_to_js(&cx, &answer)
}

#[rquickjs::function]
fn nex_exec<'js>(cx: Ctx<'js>, argv: JsValue<'js>, opts: JsValue<'js>) -> rquickjs::Result<JsValue<'js>> {
    let argv = json_from_js(&argv).map_err(|m| throw(&cx, m))?;
    let opts = json_from_js(&opts).map_err(|m| throw(&cx, m))?;
    let opts = if opts.is_null() { json!({}) } else { opts };
    let r = if is_plugin_thread() {
        NESTED.lock().unwrap().depth += 1;
        let r = exec_polling(&argv, &opts, &mut || serve_nested(&cx));
        NESTED.lock().unwrap().depth -= 1;
        // One that came in as the wait ended.
        serve_nested(&cx);
        r
    } else {
        exec(&argv, &opts)
    };
    let r = r.map_err(|e| throw(&cx, e))?;
    json_to_js(&cx, &r)
}

#[rquickjs::function]
fn nex_invoke<'js>(
    cx: Ctx<'js>,
    name: Coerced<String>,
    ev_ctx: JsValue<'js>,
    args: JsValue<'js>,
) -> rquickjs::Result<JsValue<'js>> {
    let ev_ctx = json_from_js(&ev_ctx).map_err(|m| throw(&cx, m))?;
    let args = json_from_js(&args).map_err(|m| throw(&cx, m))?;
    let r = match invoke(name.0, ev_ctx, args) {
        Ok(v) => json!({ "value": v }),
        Err(e) => json!({ "error": e }),
    };
    json_to_js(&cx, &r)
}

#[rquickjs::function]
fn nex_spawn<'js>(cx: Ctx<'js>, argv: JsValue<'js>, opts: JsValue<'js>) -> rquickjs::Result<bool> {
    let argv = json_from_js(&argv).map_err(|m| throw(&cx, m))?;
    let opts = json_from_js(&opts).map_err(|m| throw(&cx, m))?;
    let opts = if opts.is_null() { json!({}) } else { opts };
    spawn(&argv, &opts).map_err(|e| throw(&cx, e))?;
    Ok(true)
}

#[rquickjs::function]
fn nex_eval<'js>(cx: Ctx<'js>, code: Coerced<String>, filename: Coerced<String>) -> rquickjs::Result<JsValue<'js>> {
    let mut options = EvalOptions::default();
    options.global = true;
    options.strict = false;
    options.filename = Some(filename.0.clone().into());
    cx.eval_with_options::<JsValue, _>(code.0, options)
}

fn install(ctx: &Ctx, dir: &std::path::Path) -> rquickjs::Result<()> {
    let n = JsObject::new(ctx.clone())?;

    n.set(
        "log",
        JsFunction::new(ctx.clone(), |level: Coerced<String>, text: Coerced<String>| -> rquickjs::Result<()> {
            let (level, text) = (level.0, text.0);
            match level.as_str() {
                "error" => log::error!("plugin: {text}"),
                "warn" => log::warn!("plugin: {text}"),
                _ => log::info!("plugin: {text}"),
            }
            emit(json!({ "type": "log", "level": level, "message": text }));
            Ok(())
        })?,
    )?;
    // These take the call's `Ctx` as their first parameter, not a clone
    // kept in the closure: a clone would keep the context alive in a cycle
    // and the VM could never free it.
    n.set("json_encode", js_nex_json_encode)?;
    n.set("json_decode", js_nex_json_decode)?;
    n.set("host", js_nex_host)?;
    n.set("exec", js_nex_exec)?;
    n.set("invoke", js_nex_invoke)?;
    n.set("spawn", js_nex_spawn)?;
    n.set("eval", js_nex_eval)?;

    n.set(
        "now",
        JsFunction::new(ctx.clone(), || -> f64 {
            static T0: OnceLock<Instant> = OnceLock::new();
            T0.get_or_init(Instant::now).elapsed().as_secs_f64()
        })?,
    )?;

    n.set(
        "env",
        JsFunction::new(ctx.clone(), |name: Coerced<String>| -> Option<String> { std::env::var(name.0).ok() })?,
    )?;

    n.set(
        "sleep",
        JsFunction::new(ctx.clone(), |secs: f64| {
            if secs.is_finite() && secs > 0.0 {
                std::thread::sleep(Duration::from_secs_f64(secs.min(86_400.0)));
            }
        })?,
    )?;

    n.set(
        "read",
        JsFunction::new(ctx.clone(), |path: Coerced<String>| -> Option<String> { std::fs::read_to_string(&path.0).ok() })?,
    )?;

    n.set(
        "write",
        JsFunction::new(ctx.clone(), |cx: Ctx, path: Coerced<String>, text: Coerced<String>| -> rquickjs::Result<()> {
            let p = std::path::Path::new(&path.0);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).map_err(|e| throw(&cx, format!("could not write {}: {e}", path.0)))?;
            }
            std::fs::write(p, text.0).map_err(|e| throw(&cx, format!("could not write {}: {e}", path.0)))
        })?,
    )?;

    n.set(
        "append",
        JsFunction::new(ctx.clone(), |cx: Ctx, path: Coerced<String>, text: Coerced<String>| -> rquickjs::Result<()> {
            let p = std::path::Path::new(&path.0);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).map_err(|e| throw(&cx, format!("could not write {}: {e}", path.0)))?;
            }
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
                .map_err(|e| throw(&cx, format!("could not write {}: {e}", path.0)))?;
            f.write_all(text.0.as_bytes()).map_err(|e| throw(&cx, format!("could not write {}: {e}", path.0)))
        })?,
    )?;

    n.set(
        "mkdir",
        JsFunction::new(ctx.clone(), |cx: Ctx, path: Coerced<String>| -> rquickjs::Result<()> {
            std::fs::create_dir_all(&path.0).map_err(|e| throw(&cx, format!("could not create {}: {e}", path.0)))
        })?,
    )?;

    n.set(
        "remove",
        JsFunction::new(ctx.clone(), |cx: Ctx, path: Coerced<String>| -> rquickjs::Result<()> {
            let p = std::path::Path::new(&path.0);
            let r = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
            match r {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(throw(&cx, format!("could not remove {}: {e}", path.0))),
            }
        })?,
    )?;

    n.set(
        "rename",
        JsFunction::new(ctx.clone(), |cx: Ctx, from: Coerced<String>, to: Coerced<String>| -> rquickjs::Result<()> {
            if let Some(parent) = std::path::Path::new(&to.0).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::rename(&from.0, &to.0).map_err(|e| throw(&cx, format!("could not rename {}: {e}", from.0)))
        })?,
    )?;

    n.set(
        "list",
        JsFunction::new(ctx.clone(), |path: Coerced<String>| -> Option<Vec<String>> {
            let mut names: Vec<String> = std::fs::read_dir(&path.0)
                .ok()?
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            Some(names)
        })?,
    )?;

    n.set(
        "exists",
        JsFunction::new(ctx.clone(), |path: Coerced<String>| -> bool { std::path::Path::new(&path.0).exists() })?,
    )?;

    n.set(
        "is_dir",
        JsFunction::new(ctx.clone(), |path: Coerced<String>| -> bool { std::path::Path::new(&path.0).is_dir() })?,
    )?;

    n.set(
        "mtime",
        JsFunction::new(ctx.clone(), |path: Coerced<String>| -> Option<f64> {
            let m = std::fs::metadata(&path.0).ok()?.modified().ok()?;
            Some(m.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64())
        })?,
    )?;

    let config = dir.to_string_lossy().replace('\\', "/");
    n.set("config_dir", JsFunction::new(ctx.clone(), move || -> String { config.clone() })?)?;

    ctx.globals().set("__nex", n)?;
    let mut options = EvalOptions::default();
    options.global = true;
    options.strict = false;
    options.filename = Some("nex/rex.js".into());
    ctx.eval_with_options::<JsValue, _>(PRELUDE, options)?;
    Ok(())
}

/// Asks the app and waits for its answer (a person may take a while to
/// pick, so up to ten minutes).
fn host_call(kind: &str, params: Json) -> Json {
    let id = NEXT_CALL.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    pending().lock().unwrap().insert(id, tx);
    emit(json!({ "type": "host", "id": id, "kind": kind, "params": params }));
    match rx.recv_timeout(Duration::from_secs(600)) {
        Ok(answer) => answer,
        Err(_) => {
            pending().lock().unwrap().remove(&id);
            json!({ "error": "timeout" })
        }
    }
}

fn command(argv: &Json, opts: &Json) -> Result<Command, String> {
    let args: Vec<String> = match argv {
        Json::Array(a) => a.iter().map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())).collect(),
        Json::String(s) if cfg!(windows) => vec!["cmd".into(), "/C".into(), s.clone()],
        Json::String(s) => vec!["/bin/sh".into(), "-c".into(), s.clone()],
        _ => return Err("rex.exec needs a list such as { \"git\", \"status\" }".into()),
    };
    let Some((program, rest)) = args.split_first() else {
        return Err("rex.exec needs a program to run".into());
    };
    let mut cmd = Command::new(program);
    cmd.args(rest);
    // Programs plugins run find Nex's `rex` first, as in a pane, and it
    // talks to Nex: a Rex endpoint or block Nex was started with (from a Rex
    // terminal) is not theirs. With none, `rex` finds Nex's own server.
    if let Some(dir) = serve::rex_dir() {
        cmd.env("PATH", nex_core::paths::path_with_first(dir));
    }
    for name in ["REX_SERVER", "REX_SESSION", "REX_BLOCK"] {
        cmd.env_remove(name);
    }
    if let Some(cwd) = opts.get("cwd").and_then(Json::as_str) {
        cmd.current_dir(cwd);
    }
    if let Some(env) = opts.get("env").and_then(Json::as_object) {
        for (k, v) in env {
            match v {
                Json::Bool(false) | Json::Null => {
                    cmd.env_remove(k);
                }
                Json::String(s) => {
                    cmd.env(k, s);
                }
                v => {
                    cmd.env(k, v.to_string());
                }
            }
        }
    }
    Ok(cmd)
}

/// Starts `argv` and leaves it running (`rex.exec.start` with `detach`):
/// no input, its output dropped, reaped on a thread of its own.
pub fn spawn(argv: &Json, opts: &Json) -> Result<(), String> {
    let mut cmd = command(argv, opts)?;
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.spawn().map_err(|e| format!("could not run {program}: {e}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Runs `argv` (a list, or a string run by the shell) and waits:
/// `{ ok, code, stdout, stderr }`. Options: `cwd`, `env` (a `false` value
/// unsets), `stdin`, `timeout` (seconds).
pub fn exec(argv: &Json, opts: &Json) -> Result<Json, String> {
    exec_polling(argv, opts, &mut || {})
}

/// [`exec`], calling `poll` while it waits.
fn exec_polling(argv: &Json, opts: &Json, poll: &mut dyn FnMut()) -> Result<Json, String> {
    let mut cmd = command(argv, opts)?;
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.spawn().map_err(|e| format!("could not run {program}: {e}"))?;
    let input = opts.get("stdin").and_then(Json::as_str).unwrap_or("").to_owned();
    let mut stdin = child.stdin.take();
    let feeder = std::thread::spawn(move || {
        if let Some(s) = stdin.as_mut() {
            let _ = s.write_all(input.as_bytes());
        }
    });
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = out.read_to_end(&mut s);
        s
    });
    let ereader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = err.read_to_end(&mut s);
        s
    });
    let timeout = opts.get("timeout").and_then(Json::as_f64).map(Duration::from_secs_f64);
    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {
                if timeout.is_some_and(|t| started.elapsed() >= t) {
                    let _ = child.kill();
                    timed_out = true;
                    break child.wait().ok();
                }
                poll();
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let _ = feeder.join();
    let stdout = String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&ereader.join().unwrap_or_default()).into_owned();
    let code = status.and_then(|s| s.code());
    Ok(json!({
        "ok": !timed_out && code == Some(0),
        "code": code,
        "stdout": stdout,
        "stderr": if timed_out { format!("{stderr}timed out") } else { stderr },
        "timed_out": timed_out,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vm_with_rex() -> Vm {
        let vm = Vm::new();
        vm.ctx.with(|ctx| install(&ctx, std::path::Path::new("/nonexistent")).unwrap());
        vm
    }

    /// Runs `code` as a function body and gives back what it returned.
    fn run_js(vm: &Vm, code: &str) -> Result<Json, String> {
        vm.ctx.with(|ctx| {
            let wrapped = format!("(function() {{\n{code}\n}})()");
            match ctx.eval::<JsValue, _>(wrapped) {
                Ok(v) => json_from_js(&v),
                Err(e) => Err(js_error(&ctx, e)),
            }
        })
    }

    fn run_js_bool(vm: &Vm, code: &str) -> bool {
        match run_js(vm, code) {
            Ok(Json::Bool(b)) => b,
            other => panic!("expected a boolean, got {other:?}"),
        }
    }

    #[test]
    fn loads_managed_plugins_with_their_options() {
        let dir = std::env::temp_dir().join(format!("nex-plugins-load-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let plugin = |id: &str, code: &str| {
            std::fs::create_dir_all(dir.join("plugins").join(id)).unwrap();
            std::fs::write(dir.join("plugins").join(id).join("init.js"), code).unwrap();
        };
        let greet = |id: &str| {
            format!(
                r#"module.exports = {{ setup(o) {{ rex.action({{ name: "{id}", title: "Hi " + (o.who || "?"), run() {{}} }}); }} }};"#
            )
        };
        for id in ["on", "off", "mine"] {
            plugin(id, &greet(id));
        }
        plugin("broken", r#"throw new Error("no luck");"#);
        std::fs::write(dir.join("init.js"), r#"require("plugins.mine").setup({ who: "init" });"#).unwrap();
        let options: serde_json::Map<String, Json> = serde_json::from_str(r#"{"who":"Nex"}"#).unwrap();
        for id in ["on", "mine", "broken"] {
            manage::set_options(&dir, id, options.clone()).unwrap();
            manage::set_enabled(&dir, id, true).unwrap();
        }

        let vm = Vm::new();
        let s = load_from(&vm.ctx, &dir);
        let _ = std::fs::remove_dir_all(&dir);
        let titles: Vec<_> = s["actions"].as_array().unwrap().iter().map(|a| a["title"].as_str().unwrap()).collect();
        // One that fails doesn't keep the next from loading.
        let expected: Vec<&str> = if cfg!(target_os = "macos") {
            vec!["Hi init", "Hi Nex", "OpenCat: Video Preview"]
        } else {
            vec!["Hi init", "Hi Nex"]
        };
        assert_eq!(titles, expected, "{s}");
        let by = |id: &str| s["plugins"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap().clone();
        assert_eq!(by("broken")["error"], "no luck");
        assert_eq!(by("mine")["byInit"], true);
        assert_eq!(by("off")["enabled"], false);
        assert_eq!(by("on")["error"], Json::Null);
    }

    /// A plugin with its modules in lib/, its folder as setup's ctx.dir
    /// and its id in ctx.id.
    #[test]
    fn loads_plugins_with_a_lib_folder() {
        let dir = std::env::temp_dir().join(format!("nex-plugins-layout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("plugins").join("panes-rex");
        std::fs::create_dir_all(root.join("lib").join("panes")).unwrap();
        std::fs::write(root.join("lib").join("panes").join("layout.js"), r#"module.exports = { name: "layout" };"#).unwrap();
        std::fs::write(
            root.join("init.js"),
            r#"const Layout = require("panes.layout");
               module.exports = { setup(o, ctx) {
                 const mine = /plugins\/panes-rex$/.test(ctx.dir) && ctx.id === "panes-rex";
                 rex.action({ name: "p", title: Layout.name + (mine ? " here" : " lost"), run() {} });
               } };"#,
        )
        .unwrap();
        manage::set_enabled(&dir, "panes-rex", true).unwrap();

        let vm = Vm::new();
        let s = load_from(&vm.ctx, &dir);
        let _ = std::fs::remove_dir_all(&dir);
        let titles: Vec<_> = s["actions"].as_array().unwrap().iter().map(|a| a["title"].as_str().unwrap()).collect();
        let expected: Vec<&str> = if cfg!(target_os = "macos") {
            vec!["OpenCat: Video Preview", "layout here"]
        } else {
            vec!["layout here"]
        };
        assert_eq!(titles, expected, "{s}");
    }

    #[test]
    fn registers_actions_and_binds_with_their_plugin() {
        let vm = vm_with_rex();
        vm.ctx.with(|ctx| {
            let eval: JsFunction = ctx.globals().get("__nex_eval_file").unwrap();
            eval.call::<_, JsValue>((
                "/home/x/.config/nex/plugins/diffdeck/init.js",
                r#"rex.action({ name: "a", title: "Do A", run() {} });
                   rex.bind("alt+cmd+g", "a");
                   rex.bind("ctrl+b", function() {});"#,
            ))
            .unwrap();
        });
        let state = vm.ctx.with(|ctx| state_of(&ctx));
        assert_eq!(state["actions"][0]["name"], "a");
        assert_eq!(state["actions"][0]["plugin"], "diffdeck");
        assert_eq!(state["actions"][1]["hidden"], true);
        assert_eq!(state["binds"][0]["key"], "alt+cmd+g");
        assert_eq!(state["binds"][1]["action"], "__bind1");
    }

    #[test]
    fn config_dir_is_in_the_home_folder() {
        if cfg!(windows) || std::env::var_os("XDG_CONFIG_HOME").is_some() {
            return;
        }
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(config_dir(), home.join(".config/nex"));
    }

    #[test]
    fn json_round_trips_and_undefined_is_absent() {
        let vm = vm_with_rex();
        assert!(run_js_bool(
            &vm,
            r#"const t = rex.json.decode('{"a":1,"b":null,"c":[1,2]}');
               return t.a === 1 && t.b === null && t.c.length === 2
                 && rex.json.encode({ x: true, gone: undefined }) === '{"x":true}';"#
        ));
    }

    #[cfg(unix)]
    #[test]
    fn exec_reports_output_stdin_and_timeout() {
        let vm = vm_with_rex();
        assert!(run_js_bool(
            &vm,
            r#"const r = rex.exec(["cat"], { stdin: "hi" });
               const t = rex.exec(["sleep", "5"], { timeout: 0.2 });
               let err;
               try { rex.exec(["/no/such/program"]); } catch (e) { err = e; }
               return r.ok && r.stdout === "hi" && !t.ok && err !== undefined;"#
        ));
    }

    #[test]
    fn unsupported_calls_throw_a_reason() {
        let vm = vm_with_rex();
        assert!(run_js_bool(
            &vm,
            r#"try { rex.call("session.swap_blocks", {}); return false; }
               catch (e) { return e.message.indexOf("does not support") >= 0; }"#
        ));
    }

    #[test]
    fn actions_see_their_args_and_ids_and_can_stop() {
        let vm = vm_with_rex();
        vm.ctx.with(|ctx| {
            let eval: JsFunction = ctx.globals().get("__nex_eval_file").unwrap();
            eval.call::<_, JsValue>((
                "/cfg/init.js",
                r#"rex.action({ name: "a", run(ctx, args) {
                     globalThis.seen = [rex.args.x, rex.session_id, rex.block_id];
                     rex.stop();
                     globalThis.seen = "not stopped";
                   } });
                   rex.action({ name: "b", run() { return rex.args; } });"#,
            ))
            .unwrap();
        });
        vm.ctx.with(|cx| {
            run_action(&cx, "a", &json!({ "session_id": 4, "block_id": 9 }), &json!({ "x": "y" })).unwrap()
        });
        assert!(run_js_bool(
            &vm,
            r#"return seen[0] === "y" && seen[1] === "4" && seen[2] === "9"
                 && rex.args === undefined && rex.block_id === undefined;"#
        ));
        // Outside an action there is no client to queue for.
        assert!(run_js_bool(
            &vm,
            r#"try { rex.client.queue("session.select", {}); return false; }
               catch (e) { return e.message.indexOf("only in an action") >= 0; }"#
        ));
    }

    #[test]
    fn there_are_no_other_servers() {
        let vm = vm_with_rex();
        assert!(run_js_bool(
            &vm,
            r#"try { rex.server("devbox"); return false; }
               catch (e) { return rex.servers().length === 0 && e.message.indexOf("devbox") >= 0; }"#
        ));
    }

    #[cfg(unix)]
    #[test]
    fn exec_start_detached_leaves_it_running() {
        let vm = vm_with_rex();
        let file = std::env::temp_dir().join(format!("nex-detach-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let code = format!(
            r#"const h = rex.exec.start(["/bin/sh", "-c", "sleep 0.1; echo hi > {}"], {{ detach: true }});
               return h !== undefined && h.wait().ok;"#,
            file.display()
        );
        assert!(run_js_bool(&vm, &code));
        let started = Instant::now();
        while !file.exists() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "hi\n");
        let _ = std::fs::remove_file(&file);
    }

    /// Loads a config folder from `NEX_LOAD_DIR` and prints its state: a
    /// way to check local plugins load.
    #[test]
    #[ignore]
    fn load_dir_from_env() {
        let dir = PathBuf::from(std::env::var("NEX_LOAD_DIR").expect("NEX_LOAD_DIR"));
        let vm = Vm::new();
        let s = load_from(&vm.ctx, &dir);
        println!("{}", serde_json::to_string_pretty(&s).unwrap());
        assert_eq!(s["errors"], json!([]));
    }

    #[test]
    fn layout_block_keeps_its_options() {
        let vm = vm_with_rex();
        assert!(run_js_bool(
            &vm,
            r#"const b = rex.layout.block({ flavor: "x", options: { command: ["diffdeck"] } });
               return b.type === "block" && b.options.command[0] === "diffdeck";"#
        ));
    }
}

#[cfg(test)]
mod catalog_tests {
    //! The catalog's DiffDeck and Linear plugins, loaded as Nex loads them,
    //! with the app's side answered here.
    use super::*;

    /// The app's side is one channel: one test at a time answers it.
    static HOST: Mutex<()> = Mutex::new(());

    const DIFFDECK: &str = include_str!("testdata/diffdeck.js");
    const LINEAR: &str = include_str!("testdata/linear.js");
    const DIFFNOTE: &str = include_str!("testdata/diffnote.js");

    /// Writes `files` into a fresh config folder and loads it.
    fn with_plugins(name: &str, files: &[(&str, &str)]) -> (Vm, PathBuf) {
        let dir = std::env::temp_dir().join(format!("nex-catalog-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, code) in files {
            let p = dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, code).unwrap();
        }
        let vm = Vm::new();
        let state = load_from(&vm.ctx, &dir);
        assert_eq!(state["errors"], json!([]), "{}", state["errors"]);
        (vm, dir)
    }

    /// Answers host calls on another thread, recording their kinds.
    fn answer_host(answers: Vec<(&'static str, Json)>) -> std::thread::JoinHandle<Vec<Json>> {
        let (tx, mut rx) = futures_channel::mpsc::unbounded::<Json>();
        *EVENTS.get_or_init(Default::default).lock().unwrap() = Some(tx);
        std::thread::spawn(move || {
            let mut seen = Vec::new();
            let mut answers = answers.into_iter();
            while let Some((kind, value)) = answers.next() {
                let e = loop {
                    match rx.try_recv() {
                        Ok(e) if e["type"] == "host" => break e,
                        Ok(_) => continue,
                        _ => std::thread::sleep(Duration::from_millis(2)),
                    }
                };
                assert_eq!(e["kind"], kind, "{e}");
                seen.push(e.clone());
                reply(e["id"].as_u64().unwrap(), value);
            }
            seen
        })
    }

    /// The calls the new plugins make, and what the app is asked.
    #[test]
    fn session_block_and_client_calls_reach_the_app() {
        let _serial = HOST.lock().unwrap_or_else(|e| e.into_inner());
        let (vm, dir) = with_plugins(
            "calls",
            &[(
                "init.js",
                r#"rex.action({ name: "go", run(ctx) {
                     const view = rex.session.view({});
                     const proc = rex.block.call("com.superlogical.terminal", "process", { block_id: ctx.block_id });
                     const list = rex.call("session.list");
                     const made = rex.call("session.create", { label: "app", initial_windows: [{ window_label: "t" }] });
                     rex.session.close_window({ window_id: 2 });
                     rex.client.queue("session.select", { session_id: made.session_id });
                     return Number(view.windows[0].window_id) + list.sessions.length + proc.foreground.cwd.length;
                   } });"#,
            )],
        );
        let h = answer_host(vec![
            ("view", json!({ "value": { "windows": [{ "window_id": 2 }] } })),
            ("block_method", json!({ "value": { "foreground": { "cwd": "/tmp" } } })),
            ("session_list", json!({ "value": { "sessions": [{ "session_id": 1, "label": "a" }] } })),
            ("session_create", json!({ "value": { "session_id": 5 } })),
            ("close_window", json!({ "value": {} })),
            ("client_queue", json!({ "value": {} })),
        ]);
        vm.ctx.with(|cx| {
            run_action(&cx, "go", &json!({ "session_id": 1, "block_id": 7 }), &json!({})).unwrap()
        });
        let seen = h.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        // Ids reach JS as text, as Rex gives them.
        assert_eq!(seen[0]["params"]["session_id"], "1", "session filled in");
        assert_eq!(seen[1]["params"]["block_id"], "7");
        assert_eq!(seen[1]["params"]["method"], "process");
        assert_eq!(seen[4]["params"]["session_id"], "1");
        assert_eq!(seen[5]["params"], json!({ "name": "session.select", "args": { "session_id": "5" } }));
    }

    /// `rex ls` and `rex window new` from a plugin are answered by Nex.
    #[test]
    fn the_rex_command_is_answered_by_nex() {
        let _serial = HOST.lock().unwrap_or_else(|e| e.into_inner());
        let (vm, dir) = with_plugins(
            "rexcmd",
            &[(
                "init.js",
                r#"rex.action({ name: "go", run() {
                     const ls = rex.exec(["/opt/homebrew/bin/rex", "--autostart", "false", "ls", "--json"]);
                     const w = rex.exec(["rex", "--autostart=false", "window", "new", "-s", "3", "Fix it", "--cwd", "/src", "--json", "--", "sh", "-c", "claude --resume x"]);
                     // The rest go to Nex's rex command (none here), not to the Rex named.
                     // No rex on PATH, and no pane to close: the test must not reach the host's rex.
                     let bad, why;
                     try { bad = rex.exec(["/no/such/dir/rex", "block", "close"], { env: { PATH: "/nonexistent", REX_BLOCK: false } }); }
                     catch (e) { why = e; }
                     globalThis.result = [
                       rex.json.decode(ls.stdout).sessions[0].label,
                       rex.json.decode(w.stdout).window_id,
                       bad === undefined,
                       String(why),
                     ];
                   } });"#,
            )],
        );
        let h = answer_host(vec![
            ("session_list", json!({ "value": { "sessions": [{ "session_id": 3, "label": "src" }] } })),
            ("new_window", json!({ "value": { "window_id": 11, "block_ids": [12] } })),
        ]);
        vm.ctx.with(|cx| run_action(&cx, "go", &json!({}), &json!({})).unwrap());
        let seen = h.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(seen[1]["params"]["session_id"], 3);
        assert_eq!(seen[1]["params"]["window_label"], "Fix it");
        assert_eq!(seen[1]["params"]["layout"]["options"], json!({ "cwd": "/src", "command": ["sh", "-c", "claude --resume x"] }));
        let ok = vm.ctx.with(|ctx| {
            ctx.eval::<bool, _>(
                r#"result[0] === "src" && result[1] === "11" && result[2] && result[3].indexOf("could not run rex:") >= 0"#,
            )
        });
        assert_eq!(ok.ok(), Some(true));
    }

    #[test]
    fn diffdeck_and_linear_register_and_diffdeck_asks_to_install() {
        let _serial = HOST.lock().unwrap_or_else(|e| e.into_inner());
        let (vm, dir) = with_plugins(
            "catalog",
            &[
                ("plugins/diffdeck/init.js", DIFFDECK),
                ("plugins/linear/init.js", LINEAR),
                (
                    "init.js",
                    r#"require("plugins.diffdeck").setup({ key: "alt+cmd+g" });
                       require("plugins.linear").setup();"#,
                ),
            ],
        );
        let state = vm.ctx.with(|ctx| state_of(&ctx));
        let names: Vec<_> = state["actions"].as_array().unwrap().iter().map(|a| (a["name"].as_str().unwrap().to_owned(), a["plugin"].as_str().unwrap().to_owned())).collect();
        assert!(names.contains(&("diffdeck_toggle".into(), "diffdeck".into())), "{names:?}");
        assert!(names.contains(&("linear_start".into(), "linear".into())), "{names:?}");
        assert_eq!(state["binds"][0]["key"], "alt+cmd+g");

        // Toggle with no DiffDeck pane open: lists panes, asks the pane's
        // directory, then (diffdeck not installed here) asks how to install
        // — cancelled — so nothing opens.
        let h = answer_host(vec![
            ("list_blocks", json!({ "value": { "blocks": [{ "block_id": 7, "window_id": 3, "label": null }] } })),
            ("pick", json!({ "error": "cancelled" })),
        ]);
        vm.ctx.with(|cx| {
            run_action(&cx, "diffdeck_toggle", &json!({ "session_id": 1, "block_id": 7 }), &json!({})).unwrap()
        });
        let seen = h.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(seen[1]["params"]["title"], "DiffDeck is not installed");
    }

    #[test]
    fn diffnote_opens_and_hides_a_floating_layer() {
        let _serial = HOST.lock().unwrap_or_else(|e| e.into_inner());
        let (vm, dir) = with_plugins(
            "diffnote",
            &[
                ("plugins/diffnote/init.js", DIFFNOTE),
                (
                    "init.js",
                    r#"require("plugins.diffnote").setup({ key: "cmd+shift+r", command: "/usr/bin/true" });"#,
                ),
            ],
        );

        // No diffnote yet: it opens one in a floating layer over the window.
        let tmp = std::env::temp_dir().to_string_lossy().into_owned();
        let h = answer_host(vec![
            ("list_blocks", json!({ "value": { "blocks": [{ "block_id": 7, "window_id": 3, "label": null }] } })),
            ("view", json!({ "value": { "windows": [{ "window_id": 3, "layers": [{ "layer_id": "tiled-3", "kind": "tiled", "blocks": [{ "block_id": 7 }] }] }] } })),
            ("block_method", json!({ "value": { "foreground": { "cwd": tmp } } })),
            ("new_layer", json!({ "value": { "layer_id": 9, "block_ids": [9] } })),
        ]);
        vm.ctx.with(|cx| {
            run_action(&cx, "diffnote_open", &json!({ "session_id": 1, "block_id": 7 }), &json!({})).unwrap()
        });
        let seen = h.join().unwrap();
        let p = &seen[3]["params"];
        assert_eq!(p["window_id"], "3");
        assert_eq!(p["bounds"], json!([0, 0, 1, 1]));
        assert_eq!(p["layout"]["block"]["label"], "diffnote:7");
        assert_eq!(p["layout"]["block"]["options"]["command"][0], "/usr/bin/true");

        // Toggled from the diffnote pane: its floating layer is minimized.
        let h = answer_host(vec![
            ("list_blocks", json!({ "value": { "blocks": [{ "block_id": 9, "window_id": 3, "label": "diffnote:7" }] } })),
            ("view", json!({ "value": { "windows": [{ "window_id": 3, "layers": [{ "layer_id": 9, "kind": "floating", "state": "normal", "blocks": [{ "block_id": 9 }] }] }] } })),
            ("set_layer_state", json!({ "value": {} })),
        ]);
        vm.ctx.with(|cx| {
            run_action(&cx, "diffnote_open", &json!({ "session_id": 1, "block_id": 9 }), &json!({})).unwrap()
        });
        let seen = h.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(seen[2]["params"]["layer_id"], "9");
        assert_eq!(seen[2]["params"]["state"], "minimized");
    }

    #[test]
    fn session_methods_reach_the_host() {
        let _serial = HOST.lock().unwrap_or_else(|e| e.into_inner());
        let h = answer_host(vec![
            ("close_layer", json!({ "value": {} })),
            ("float_block", json!({ "value": { "layer_id": 4 } })),
        ]);
        let (vm, dir) = with_plugins(
            "methods",
            &[(
                "init.js",
                r#"rex.session.close_layer({ layer_id: 5 });
                   const layer = rex.session.float_block({ block_id: 4 });
                   if (String(layer.layer_id) !== "4") throw new Error("no layer 4");
                   let failed = false;
                   try { rex.session.swap_blocks({ block_id: 4 }); }
                   catch (e) { failed = e.message.indexOf("does not support") >= 0; }
                   if (!failed) throw new Error("swap_blocks should be refused");"#,
            )],
        );
        let seen = h.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(seen[0]["params"]["layer_id"], 5);
        drop(vm);
    }
}
