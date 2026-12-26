//! Where Nex's `rex` command (`nexd rex`) reaches the plugins: a loopback
//! TCP port whose address and token are in `plugins.json` beside the
//! server's files, readable by the user only.
//!
//! One JSON line in, JSON lines out: `{ "log": … }` while a script runs,
//! then `{ "value": … }` or `{ "error": …, "code": n }`. Requests:
//!
//! - `{ do, args, ctx }`: runs an action and answers with what it returned.
//! - `{ script, chunk, args, block_id }`: runs a JavaScript script, as
//!   `rex do file.js` does, in a VM of its own with timers, `sleep` and `stop`.
//! - `{ host, params }`: what only the app can do (`new_window`,
//!   `block_close`, `list_blocks`, …), as plugins ask for it.
//! - `{ config: "check" | "reload" }`.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::OnceLock;

use rquickjs::context::EvalOptions;
use rquickjs::function::{FromParam, IntoJsFunc, ParamRequirement, Params};
use rquickjs::{Coerced, Context, Ctx, Function as JsFunction, Value as JsValue};
use serde_json::{Value as Json, json};

use super::{config_dir, deliver, host_call, install, invoke, js_error, json_from_js, json_to_js, new_runtime, reload, subscribe};

/// The folder with Nex's `rex` command, made once.
pub fn rex_dir() -> Option<&'static PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(nex_core::paths::install_rex_command)
        .as_ref()
}

fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    // Each RandomState is seeded from the OS's random source.
    (0..4)
        .map(|i| {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u64(i ^ std::process::id() as u64);
            format!("{:016x}", h.finish())
        })
        .collect()
}

/// Starts listening (once) and writes `plugins.json`.
pub fn start() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = rex_dir();
        let listener = match TcpListener::bind("127.0.0.1:0") {
            Ok(l) => l,
            Err(e) => return log::warn!("plugins: rex command not available: {e}"),
        };
        let token = token();
        let info = json!({
            "address": listener.local_addr().map(|a| a.to_string()).unwrap_or_default(),
            "token": token,
            "pid": std::process::id(),
        });
        if let Err(e) = write_private(&nex_core::paths::plugins_file(), &info.to_string()) {
            return log::warn!("plugins: could not write plugins.json: {e}");
        }
        let _ = std::thread::Builder::new()
            .name("nex-plugins-rex".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let token = token.clone();
                    let _ = std::thread::Builder::new()
                        .name("nex-plugins-rex-conn".into())
                        .spawn(move || serve(stream, &token));
                }
            });
    });
}

fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        o.open(&tmp)?.write_all(text.as_bytes())?;
    }
    std::fs::rename(tmp, path)
}

fn serve(stream: TcpStream, token: &str) {
    use std::io::Read;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let Ok(read) = stream.try_clone() else { return };
    // One request line, of a bounded size, soon.
    let _ = read.set_read_timeout(Some(std::time::Duration::from_secs(10)));
    let mut reader = BufReader::new(read);
    let mut line = String::new();
    if (&mut reader).take(4 << 20).read_line(&mut line).is_err() {
        return;
    }
    // A `rex do` that is gone (Ctrl-C) ends its script.
    let gone = Arc::new(AtomicBool::new(false));
    {
        let gone = gone.clone();
        let _ = reader.get_ref().set_read_timeout(None);
        let _ = std::thread::Builder::new().name("nex-plugins-rex-watch".into()).spawn(move || {
            let mut buf = [0u8; 256];
            while matches!(reader.get_mut().read(&mut buf), Ok(n) if n > 0) {}
            gone.store(true, Ordering::SeqCst);
        });
    }
    let out = std::cell::RefCell::new(stream);
    let say = |v: Json| {
        let mut o = out.borrow_mut();
        let _ = writeln!(o, "{v}");
        let _ = o.flush();
    };
    let alive = || !gone.load(Ordering::SeqCst);
    let answer = match serde_json::from_str::<Json>(&line) {
        Err(_) => Err(("bad request".to_owned(), 2)),
        Ok(req) if req.get("token").and_then(Json::as_str) != Some(token) => {
            Err(("not allowed".to_owned(), 2))
        }
        Ok(req) => handle(&req, &mut |text| say(json!({ "log": text })), &alive),
    };
    say(answer.unwrap_or_else(|(e, code)| json!({ "error": e, "code": code })));
    if let Ok(o) = out.borrow().try_clone() {
        let _ = o.shutdown(std::net::Shutdown::Both);
    }
}

/// Answers one request; `log` gets what a script logs, and a script ends
/// once `alive` says its `rex do` is gone.
pub fn handle(req: &Json, log: &mut dyn FnMut(&str), alive: &dyn Fn() -> bool) -> Result<Json, (String, i32)> {
    let args = req.get("args").cloned().unwrap_or_else(|| json!({}));
    if let Some(name) = req.get("do").and_then(Json::as_str) {
        let ctx = req.get("ctx").cloned().unwrap_or_else(|| json!({}));
        return invoke(name.to_owned(), ctx, args)
            .map(|v| json!({ "value": v }))
            .map_err(|e| (e, 1));
    }
    if let Some(code) = req.get("script").and_then(Json::as_str) {
        let chunk = req
            .get("chunk")
            .and_then(Json::as_str)
            .unwrap_or("=(rex do)");
        let block = req.get("block_id").cloned().unwrap_or(Json::Null);
        return run_script(code, chunk, &args, &block, log, alive);
    }
    if let Some(method) = req.get("call").and_then(Json::as_str) {
        let Some(kind) = call_kind(method) else {
            return Err((format!("Nex does not support {method} yet"), 1));
        };
        if kind.is_empty() {
            // Nex has no attaching: every session is reachable.
            return Ok(json!({ "value": {} }));
        }
        return host(
            kind,
            req.get("params").cloned().unwrap_or_else(|| json!({})),
        );
    }
    if let Some(kind) = req.get("host").and_then(Json::as_str) {
        return host(
            kind,
            req.get("params").cloned().unwrap_or_else(|| json!({})),
        );
    }
    if let Some(block) = req.get("inspect") {
        // `rex block inspect`: the pane's entry in the list of blocks.
        let list = host("list_blocks", json!({}))?;
        let same = |b: &Json| {
            b["block_id"] == *block || b["block_id"].to_string() == block.as_str().unwrap_or("")
        };
        return match list["value"]["blocks"]
            .as_array()
            .and_then(|bs| bs.iter().find(|b| same(b)))
        {
            Some(b) => Ok(json!({ "value": b })),
            None => Err((format!("there is no block {block}"), 1)),
        };
    }
    match req.get("config").and_then(Json::as_str) {
        Some("check") => {
            let path = config_dir().join("init.js");
            Ok(json!({ "value": { "path": path.to_string_lossy(), "exists": path.is_file() } }))
        }
        Some("reload") => {
            reload();
            Ok(json!({ "value": null }))
        }
        _ => Err(("Nex's rex does not know this request".into(), 2)),
    }
}

/// The app's side of a Rex method, as `rex.call` maps it.
fn call_kind(method: &str) -> Option<&'static str> {
    Some(match method {
        "session.list" => "session_list",
        "session.describe_block" => "describe_block",
        "session.view" => "view",
        "session.new_layer" => "new_layer",
        "session.float_block" => "float_block",
        "session.set_layer_state" => "set_layer_state",
        "session.close_layer" => "close_layer",
        "session.move_block" => "move_block",
        "session.new_block" => "new_block",
        "session.detach_block" => "detach_block",
        "session.create" => "session_create",
        "session.close_window" => "close_window",
        "session.select" => "select",
        "session.attach" | "session.detach" => "",
        "client.list" => "client_list",
        "client.perform" => "client_perform",
        "session.list_blocks" => "list_blocks",
        "session.new_split" => "new_split",
        "session.new_window" => "new_window",
        "session.focus_block" => "focus_block",
        "session.set_block_label" => "set_block_label",
        "block.close" => "block_close",
        "block.method" => "block_method",
        _ => return None,
    })
}

fn host(kind: &str, params: Json) -> Result<Json, (String, i32)> {
    let answer = host_call(kind, params);
    match answer.get("error") {
        Some(e) if !e.is_null() => Err((
            e.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| e.to_string()),
            1,
        )),
        _ => Ok(json!({ "value": answer.get("value").cloned().unwrap_or(Json::Null) })),
    }
}

/// A borrowed callback erased to a `'static` trait-object pointer. The
/// VM that holds it is dropped before the borrow ends; see `run_script`.
struct LogPtr(*mut (dyn FnMut(&str) + 'static));
struct AlivePtr(*const (dyn Fn() -> bool + 'static));

fn show(v: &JsValue) -> String {
    if v.is_undefined() || v.is_null() {
        return String::new();
    }
    if let Some(s) = v.as_string() {
        return s.to_string().unwrap_or_default();
    }
    if let Some(b) = v.as_bool() {
        return b.to_string();
    }
    if let Some(i) = v.as_int() {
        return i.to_string();
    }
    if let Some(n) = v.as_number() {
        return n.to_string();
    }
    v.get::<Coerced<String>>().map(|s| s.0).unwrap_or_default()
}

/// Runs a `rex do` script: its body, then its timers. Answers with what the
/// body returned, or the `rex.stop` code.
pub fn run_script(
    code: &str,
    chunk: &str,
    args: &Json,
    block: &Json,
    log: &mut dyn FnMut(&str),
    alive: &dyn Fn() -> bool,
) -> Result<Json, (String, i32)> {
    let rt = new_runtime();
    let context = Context::full(&rt).map_err(|e| (e.to_string(), 1))?;
    // SAFETY: both borrows outlive `context`, and the VM is dropped before
    // this function returns; nothing keeps the closures past that point.
    let log_ptr = LogPtr(unsafe { std::mem::transmute::<*mut (dyn FnMut(&str) + '_), *mut (dyn FnMut(&str) + 'static)>(log as *mut dyn FnMut(&str)) });
    let alive_ptr = AlivePtr(unsafe { std::mem::transmute::<*const (dyn Fn() -> bool + '_), *const (dyn Fn() -> bool + 'static)>(alive as *const dyn Fn() -> bool) });
    context.with(|ctx| {
        let fail = |e: rquickjs::Error| (js_error(&ctx, e), 1);
        install(&ctx, &config_dir()).map_err(fail)?;
        let g = ctx.globals();

        let lp = LogPtr(log_ptr.0);
        let log_fn = JsFunction::new(ctx.clone(), move |level: JsValue, text: JsValue| -> rquickjs::Result<()> {
            let (level, text) = (show(&level), show(&text));
            let line = if text.is_empty() { level } else { format!("{level}: {text}") };
            // SAFETY: see `LogPtr`.
            unsafe { (*lp.0)(&line) };
            Ok(())
        })
        .map_err(fail)?;
        g.set("__nex_script_log", log_fn).map_err(fail)?;

        let ap = AlivePtr(alive_ptr.0);
        let alive_fn = JsFunction::new(ctx.clone(), move || -> bool {
            // SAFETY: see `AlivePtr`.
            unsafe { (*ap.0)() }
        })
        .map_err(fail)?;
        g.set("__nex_alive", alive_fn).map_err(fail)?;

        // Only a script that listens (`rex.on`) gets events.
        type Events = std::rc::Rc<std::cell::RefCell<Option<std::sync::mpsc::Receiver<(String, Json, Json)>>>>;
        let events: Events = std::rc::Rc::new(std::cell::RefCell::new(None));
        let ev = events.clone();
        let sub_fn = JsFunction::new(ctx.clone(), move || -> rquickjs::Result<()> {
            if ev.borrow().is_none() {
                *ev.borrow_mut() = Some(subscribe());
            }
            Ok(())
        })
        .map_err(fail)?;
        g.set("__nex_subscribe", sub_fn).map_err(fail)?;

        // Waits up to `secs` for events, running their handlers.
        struct PollFn(Events);
        impl<'js> IntoJsFunc<'js, (Ctx<'js>, f64)> for PollFn {
            fn param_requirements() -> ParamRequirement {
                ParamRequirement::none().combine(f64::param_requirement())
            }

            fn call(&self, params: Params<'_, 'js>) -> rquickjs::Result<JsValue<'js>> {
                let mut args = params.access();
                let cx = args.ctx().clone();
                let secs = f64::from_param(&mut args)?;
                let wait = std::time::Duration::from_secs_f64(secs.clamp(0.0, 1.0));
                let mut incoming: Option<(String, Json, Json)> = None;
                {
                    let mut slot = self.0.borrow_mut();
                    match slot.as_mut() {
                        Some(rx) => incoming = rx.recv_timeout(wait).ok(),
                        None => {
                            drop(slot);
                            std::thread::sleep(wait);
                        }
                    }
                }
                if let Some((name, ev_ctx, data)) = incoming {
                    deliver(&cx, &name, &ev_ctx, &data)?;
                    loop {
                        let next = self.0.borrow_mut().as_mut().and_then(|rx| rx.try_recv().ok());
                        let Some((name, ev_ctx, data)) = next else { break };
                        deliver(&cx, &name, &ev_ctx, &data)?;
                    }
                }
                Ok(JsValue::new_undefined(cx))
            }
        }
        let poll_fn = JsFunction::new(ctx.clone(), PollFn(events.clone())).map_err(fail)?;
        g.set("__nex_poll", poll_fn).map_err(fail)?;

        let setup: JsFunction = g.get("__nex_script").map_err(fail)?;
        let args_js = json_to_js(&ctx, args).map_err(fail)?;
        let block_id = nex_core::rexid::ids_as_text(json!({ "block_id": block }))["block_id"].clone();
        let block_js = json_to_js(&ctx, &block_id).map_err(fail)?;
        setup.call::<_, JsValue>((args_js, block_js)).map_err(fail)?;

        let mut options = EvalOptions::default();
        options.global = true;
        options.strict = false;
        options.filename = Some(chunk.to_owned().into());
        let wrapper = format!("(function() {{\n{code}\n}})");
        let body: JsFunction = ctx.eval_with_options(wrapper, options).map_err(fail)?;
        let runner: JsFunction = g.get("__nex_eval_script").map_err(fail)?;
        let out: JsValue = runner.call((body,)).map_err(fail)?;
        let out = json_from_js(&out).map_err(|m| (m, 1))?;
        if let Some(code) = out.get("stop_code").and_then(Json::as_i64) {
            if code == 0 {
                return Ok(json!({ "value": null }));
            }
            return Err((String::new(), code as i32));
        }
        // `rex.stop`, unless the script caught it and failed later.
        Ok(json!({ "value": out.get("value").cloned().unwrap_or(Json::Null) }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `rex api call` and JS's rex.call know the same methods.
    #[test]
    fn call_kind_matches_rex_js_calls() {
        let js = include_str!("rex.js");
        let table = &js[js.find("const calls = {").unwrap()..];
        let table = &table[..table.find("\n};").unwrap()];
        let mut n = 0;
        for line in table.lines().filter(|l| l.trim_start().starts_with('"')) {
            let mut q = line.split('"');
            let (method, kind) = (q.nth(1).unwrap(), q.nth(1).unwrap());
            assert_eq!(call_kind(method), Some(kind), "{method}");
            n += 1;
        }
        assert!(n > 10);
    }

    fn script(code: &str, args: Json) -> (Result<Json, (String, i32)>, Vec<String>) {
        let mut logs = Vec::new();
        let r = run_script(code, "=test", &args, &Json::Null, &mut |s| logs.push(s.to_owned()), &|| true);
        (r, logs)
    }

    #[test]
    fn script_gets_args_and_returns_its_value() {
        let (r, _) = script(
            r#"return { who: rex.args.who, n: 2 };"#,
            json!({ "who": "nex" }),
        );
        assert_eq!(r.unwrap(), json!({ "value": { "who": "nex", "n": 2 } }));
    }

    #[test]
    fn timers_run_in_order_then_the_script_ends() {
        let (r, logs) = script(
            r#"let n = 0;
               const t = rex.every(0.01, function() { n += 1; rex.log("info", "tick " + n); if (n === 3) t.cancel(); });
               rex.after(0.005, function() { rex.log("info", "after"); });
               const dead = rex.after(0.001, function() { rex.log("info", "never"); });
               dead.cancel();
               rex.sleep(0.001);
               return "ok";"#,
            json!({}),
        );
        assert_eq!(r.unwrap(), json!({ "value": "ok" }));
        assert_eq!(
            logs,
            [
                "info: after",
                "info: tick 1",
                "info: tick 2",
                "info: tick 3"
            ]
        );
    }

    #[test]
    fn stop_ends_with_its_code_and_errors_say_why() {
        let (r, _) = script(
            r#"rex.after(0, function() { rex.stop(3); }); rex.after(1, function() { throw new Error("late"); });"#,
            json!({}),
        );
        assert_eq!(r.unwrap_err().1, 3);
        let (r, _) = script(r#"rex.stop();"#, json!({}));
        assert_eq!(r.unwrap(), json!({ "value": null }));
        let (r, _) = script(r#"throw new Error("no luck");"#, json!({}));
        assert_eq!(r.unwrap_err(), ("no luck".to_owned(), 1));
    }

    #[test]
    fn a_script_whose_rex_do_is_gone_ends() {
        let ticks = std::cell::Cell::new(0);
        let r = run_script(
            r#"rex.every(0.001, function() { rex.log("tick"); }); return 1;"#,
            "=test",
            &json!({}),
            &Json::Null,
            &mut |_| ticks.set(ticks.get() + 1),
            &|| ticks.get() < 3,
        );
        assert_eq!(r.unwrap(), json!({ "value": 1 }));
        assert_eq!(ticks.get(), 3);
    }

    #[test]
    fn wait_times_out_and_on_is_accepted() {
        let (r, _) = script(
            r#"const h = rex.on("terminal.title_changed", function() {});
               const why = rex.wait("terminal.title_changed", 0.01);
               h.cancel();
               return why === undefined;"#,
            json!({}),
        );
        assert_eq!(r.unwrap(), json!({ "value": true }));
    }

    #[test]
    fn unknown_requests_and_bad_tokens_are_refused() {
        assert_eq!(
            handle(&json!({ "nothing": 1 }), &mut |_| {}, &|| true).unwrap_err().1,
            2
        );
        assert!(
            handle(&json!({ "call": "session.swap_blocks" }), &mut |_| {}, &|| true)
                .unwrap_err()
                .0
                .contains("does not support")
        );
        let path = config_dir().join("init.js");
        let r = handle(&json!({ "config": "check" }), &mut |_| {}, &|| true).unwrap();
        assert_eq!(r["value"]["path"], path.to_string_lossy().as_ref());
    }

    #[test]
    fn token_is_long_and_differs() {
        let (a, b) = (token(), token());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }
    #[test]
    fn scripts_get_events_until_they_stop() {
        let sender = std::thread::spawn(|| {
            for n in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(25));
                super::super::event(
                    "test.ticked".into(),
                    json!({ "block_id": 7, "session_id": 1 }),
                    json!({ "title": format!("t{n}") }),
                );
            }
        });
        let (r, logs) = script(
            r#"let n = 0;
               rex.on("test.ticked", function(ctx, ev) {
                 n += 1;
                 rex.log("info", ctx.block_id + " " + (n === 1 ? "first" : "next"));
                 if (n === 2) rex.stop(0);
               });
               rex.on("test.other", function() { rex.log("info", "never"); });
               return "listening";"#,
            json!({}),
        );
        sender.join().unwrap();
        assert_eq!(r.unwrap(), json!({ "value": null }));
        assert_eq!(logs, ["info: 7 first", "info: 7 next"]);
    }

    #[test]
    fn wait_gives_the_matching_event_or_times_out() {
        let sender = std::thread::spawn(|| {
            for n in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(25));
                super::super::event("test.waited".into(), json!({ "block_id": n % 3 }), json!({ "n": n }));
            }
        });
        let (r, _) = script(
            r#"const ev = rex.wait("test.waited", { block_id: 2 }, 5);
               const none = rex.wait("test.never", 0.05);
               return { block: ev.n % 3, none: none === undefined };"#,
            json!({}),
        );
        sender.join().unwrap();
        assert_eq!(r.unwrap(), json!({ "value": { "block": 2, "none": true } }));
    }
}

#[cfg(test)]
mod end_to_end {
    //! The real `rex` command against the real plugin runtime. Needs a
    //! built nexd: `NEX_TEST_NEXD=…/nexd cargo test -- --ignored rex_command`.
    use super::*;
    use std::time::Duration;

    #[cfg(unix)]
    #[test]
    #[ignore]
    fn rex_command_runs_actions_scripts_and_host_calls() {
        let nexd = PathBuf::from(std::env::var("NEX_TEST_NEXD").expect("NEX_TEST_NEXD"));
        let root = std::env::temp_dir().join(format!("nex-rex-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let config = root.join("config/nex");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("init.js"),
            r#"rex.action({ name: "demo_list", run(ctx, args) {
                 return { tasks: [{ id: args.id, block: ctx.block_id }] };
               } });
               rex.action({ name: "demo_fail", run() { throw new Error("no ClickUp key"); } });
               // A program the plugin thread waits on runs `rex do` itself.
               rex.action({ name: "demo_nested", run(ctx, args) {
                 let r;
                 try { r = rex.exec([args.rex, "do", "demo_list", "id=inner"], { timeout: 10 }); }
                 catch (e) { return String(e.message || e); }
                 return r.ok ? rex.json.decode(r.stdout) : r.stderr;
               } });"#,
        )
        .unwrap();
        // SAFETY: this test runs alone (`--ignored`), before any thread reads them.
        unsafe {
            std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
            std::env::set_var("NEX_HOME", root.join("home"));
            // A plugin's `rex` runs the first on PATH: this test's.
            std::env::set_var("PATH", nex_core::paths::path_with_first(&root.join("bin")));
        }
        let (tx, mut rx) = futures_channel::mpsc::unbounded::<Json>();
        super::super::start(tx);
        // The app's side: answers new_window.
        std::thread::spawn(move || {
            loop {
                match rx.try_recv() {
                    Ok(e) if e["type"] == "host" => super::super::reply(
                        e["id"].as_u64().unwrap(),
                        json!({ "value": { "window_id": 5, "block_ids": [6], "asked": e["params"] } }),
                    ),
                    Ok(_) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        std::thread::sleep(Duration::from_millis(300));
        let bin = nex_core::paths::install_rex_command_in(&root.join("bin"), &nexd).unwrap();
        let rex = |args: &[&str]| {
            let out = std::process::Command::new(bin.join("rex"))
                .args(args)
                .env("REX_BLOCK", "7")
                .output()
                .unwrap();
            (
                out.status.code().unwrap(),
                String::from_utf8_lossy(&out.stdout).into_owned(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            )
        };
        let (code, out, _) = rex(&["do", "demo_list", "id=86abc"]);
        assert_eq!(code, 0);
        assert_eq!(
            serde_json::from_str::<Json>(&out).unwrap(),
            json!({ "tasks": [{ "id": "86abc", "block": "7" }] })
        );
        let rex_path = format!("rex={}", bin.join("rex").display());
        let (code, out, err) = rex(&["do", "demo_nested", &rex_path]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(serde_json::from_str::<Json>(&out).unwrap()["tasks"][0]["id"], "inner", "{out}");
        let (code, _, err) = rex(&["do", "demo_fail"]);
        assert_eq!((code, err.trim()), (1, "rex: no ClickUp key"));
        let (code, out, err) = rex(&[
            "do",
            "-e",
            "rex.after(0.05, function() { rex.log('info', 'later'); }); return rex.invoke('demo_list', { id: rex.args.n });",
            "n=2",
        ]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(err.trim(), "info: later");
        assert_eq!(
            serde_json::from_str::<Json>(&out).unwrap()["tasks"][0]["id"],
            2
        );
        let (code, out, _) = rex(&[
            "window", "new", "Codex", "-c", "/tmp", "--json", "--", "codex", "hi",
        ]);
        assert_eq!(code, 0);
        let out: Json = serde_json::from_str(&out).unwrap();
        // Ids are text, as Rex prints them.
        assert_eq!(out["window_id"], "5");
        assert_eq!(
            out["asked"]["layout"]["options"]["command"],
            json!(["codex", "hi"])
        );
        // rex-tree's split, and an API call.
        let (code, out, err) = rex(&[
            "split", "-s", "7", "-b", "7", "--split", "left", "--focus=false", "--ratio", "25",
            "--label", "files", "-c", "/tmp", "--json", "--", "rextree", "/tmp",
        ]);
        assert_eq!(code, 0, "{err}");
        let out: Json = serde_json::from_str(&out).unwrap();
        assert_eq!(out["block_ids"], json!(["6"]));
        assert_eq!(out["asked"]["anchor_id"], "7");
        assert_eq!(out["asked"]["side"], "before");
        let (code, out, err) = rex(&["api", "call", "-s", "7", "session.describe_block", r#"{"block_id":"7"}"#]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(serde_json::from_str::<Json>(&out).unwrap()["asked"]["block_id"], "7");
        let (code, out, _) = rex(&["config", "check"]);
        assert_eq!(code, 0);
        assert!(
            out.starts_with(&format!("path: {}", config.join("init.js").display())),
            "{out}"
        );
        let (code, _, err) = rex(&["layer", "new"]);
        assert_eq!(code, 2, "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

}
