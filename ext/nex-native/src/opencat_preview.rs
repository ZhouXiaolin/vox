use std::cell::RefCell;
use std::ffi::c_void;
use std::num::{NonZeroU16, NonZeroU32};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use log::error;
use nsh_core::JsonValue;
use nsh_platform_macos::{ComponentContext, NativeComponent};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class, msg_send, sel};
use objc2_app_kit::NSView;
use objc2_foundation::{NSAutoreleasePool, NSPoint, NSRect, NSSize, NSObject, NSObjectProtocol, NSTimer};
use objc2_quartz_core::CALayer;
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use serde_json::json;

use opencat_core::frame_ctx::duration_secs_to_frames;
use opencat_engine::EnginePipeline;
use opencat_engine::media::audio::build_audio_track_from_pipeline;
use opencat_engine::media::MediaContext;
use opencat_engine::pipeline::open_engine_pipeline;
use core_graphics_types::geometry::CGSize;
use foreign_types::{ForeignType, ForeignTypeRef};
use metal::{CommandQueue, Device, MTLPixelFormat, MetalDrawable, MetalLayer};
use opencat_engine::gpu::compositor::CompositorResolver;
use opencat_engine::gpu::{TextureId, TextureRegistry};
use opencat_engine::render::executor::EngineDrawExecutor;
use opencat_engine::render::frame::{GpuImageResolver, execute_render_frame_with_gpu};
use opencat_engine::render::{GeneratedImageCache, generated_image_cache_from_env};
use skia_safe::gpu::{self, SurfaceOrigin, backend_render_targets, mtl};
use skia_safe::{ColorType, Surface};

pub const NAME: &str = "nex.opencat.preview";

const TICK_INTERVAL: f64 = 0.05;
const PROGRESS_INTERVAL: f64 = 0.05;
const MAX_PIXEL_RATIO: f64 = 2.0;
const MEDIA_QUALITY: f32 = 0.5;
const MIN_SIZE: f64 = 2.0;
const ENGINE_STACK: usize = 16 * 1024 * 1024;

const ANGLE_EGL: &[u8] = include_bytes!("../resources/angle-mac/libEGL.dylib");
const ANGLE_GLES: &[u8] = include_bytes!("../resources/angle-mac/libGLESv2.dylib");

static GPU_ENV: Once = Once::new();

fn angle_dir_ready(dir: &Path) -> bool {
    dir.join("libEGL.dylib").is_file() && dir.join("libGLESv2.dylib").is_file()
}

fn write_angle_lib(dir: &Path, name: &str, data: &[u8]) -> bool {
    let path = dir.join(name);
    if std::fs::metadata(&path).map(|m| m.len() == data.len() as u64).unwrap_or(false) {
        return true;
    }
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, data).is_err() || std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}

fn ensure_gpu_env() {
    GPU_ENV.call_once(|| {
        if let Some(dir) = std::env::var_os("OC_ANGLE_DIR") {
            if angle_dir_ready(&PathBuf::from(&dir)) {
                return;
            }
        }
        let Some(home) = std::env::var_os("HOME") else { return };
        let dir = Path::new(&home).join("Library").join("Caches").join("nex").join("angle-mac");
        if !write_angle_lib(&dir, "libEGL.dylib", ANGLE_EGL) {
            return;
        }
        if !write_angle_lib(&dir, "libGLESv2.dylib", ANGLE_GLES) {
            return;
        }
        unsafe {
            std::env::set_var("OC_ANGLE_DIR", &dir);
            std::env::set_var("OC_ANGLE_GPU", "1");
            std::env::set_var("OC_GPU_PIPELINE", "1");
        }
    });
}

struct MetalPresenter {
    layer: MetalLayer,
    command_queue: CommandQueue,
    skia: gpu::DirectContext,
    current_drawable: Option<MetalDrawable>,
    current_surface: Option<Surface>,
}

impl MetalPresenter {
    fn create_layer(width: i32, height: i32) -> *const c_void {
        let Some(device) = Device::system_default() else {
            return std::ptr::null();
        };
        let layer = MetalLayer::new();
        layer.set_device(&device);
        layer.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
        layer.set_presents_with_transaction(false);
        layer.set_display_sync_enabled(true);
        layer.set_framebuffer_only(false);
        layer.set_drawable_size(CGSize::new(width.max(1) as f64, height.max(1) as f64));
        layer.into_ptr().cast()
    }

    fn for_layer(layer_ptr: *const c_void) -> anyhow::Result<Self> {
        if layer_ptr.is_null() {
            anyhow::bail!("no Metal layer was provided");
        }
        let layer = unsafe { MetalLayer::from_ptr(layer_ptr as *mut _) };
        let device = Device::system_default().ok_or_else(|| anyhow::anyhow!("no Metal device found"))?;
        let command_queue = device.new_command_queue();
        let backend = unsafe {
            mtl::BackendContext::new(
                device.as_ptr() as mtl::Handle,
                command_queue.as_ptr() as mtl::Handle,
            )
        };
        let skia = gpu::direct_contexts::make_metal(&backend, None)
            .ok_or_else(|| anyhow::anyhow!("failed to create Skia Metal direct context"))?;
        Ok(Self {
            layer,
            command_queue,
            skia,
            current_drawable: None,
            current_surface: None,
        })
    }

    fn begin_frame(&mut self) -> anyhow::Result<()> {
        let drawable_ref = self
            .layer
            .next_drawable()
            .ok_or_else(|| anyhow::anyhow!("CAMetalLayer failed to produce drawable"))?;
        let drawable = drawable_ref.to_owned();
        let drawable_size = self.layer.drawable_size();
        let (drawable_width, drawable_height) = (drawable_size.width as i32, drawable_size.height as i32);
        if drawable_width <= 0 || drawable_height <= 0 {
            anyhow::bail!("invalid drawable size {drawable_width}x{drawable_height}");
        }
        let texture_info = unsafe { mtl::TextureInfo::new(drawable.texture().as_ptr() as mtl::Handle) };
        let backend_render_target =
            backend_render_targets::make_mtl((drawable_width, drawable_height), &texture_info);
        let surface = gpu::surfaces::wrap_backend_render_target(
            &mut self.skia,
            &backend_render_target,
            SurfaceOrigin::TopLeft,
            ColorType::BGRA8888,
            None,
            None,
        )
        .ok_or_else(|| anyhow::anyhow!("failed to wrap metal backend render target"))?;
        self.current_drawable = Some(drawable);
        self.current_surface = Some(surface);
        Ok(())
    }

    fn end_frame(&mut self) -> anyhow::Result<()> {
        let surface = self
            .current_surface
            .take()
            .ok_or_else(|| anyhow::anyhow!("end_frame called before begin_frame"))?;
        let _ = self.skia.flush_submit_and_sync_cpu();
        drop(surface);
        Ok(())
    }

    fn present_frame(&mut self) -> anyhow::Result<()> {
        let drawable = self
            .current_drawable
            .take()
            .ok_or_else(|| anyhow::anyhow!("present_frame called before end_frame"))?;
        let command_buffer = self.command_queue.new_command_buffer();
        command_buffer.present_drawable(&drawable);
        command_buffer.commit();
        Ok(())
    }

    fn with_canvas_and_resolver(
        &mut self,
        textures: &TextureRegistry,
        f: &mut dyn FnMut(&mut skia_safe::Canvas, Option<&mut dyn GpuImageResolver>) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let surface = self
            .current_surface
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("skia canvas requested before drawable surface was ready"))?;
        #[allow(invalid_reference_casting)]
        let canvas: &mut skia_safe::Canvas =
            unsafe { &mut *(surface.canvas() as *const skia_safe::Canvas as *mut skia_safe::Canvas) };
        let mut resolver = CompositorResolver {
            skia: &mut self.skia,
            textures,
        };
        f(canvas, Some(&mut resolver))
    }
}

pub(crate) struct LayerPtr(pub(crate) *const c_void);
unsafe impl Send for LayerPtr {}

pub(crate) enum ToEngine {
    Geometry { rw: i32, rh: i32, scale: f32 },
    Play { frame: u32 },
    Pause,
    Seek { frame: u32 },
    Shutdown,
}

pub(crate) struct Command {
    pub(crate) seq: u64,
    pub(crate) kind: ToEngine,
}

pub(crate) enum FromEngine {
    Opened {
        comp_w: f64,
        comp_h: f64,
        duration: f64,
        fps: u32,
        total: u32,
    },
    Ready {
        duration: f64,
        fps: u32,
        width: u32,
        height: u32,
        seq: u64,
    },
    Frame {
        index: u32,
        time: f64,
        seq: u64,
    },
    Audio {
        samples: Vec<f32>,
        sample_rate: u32,
        channels: u16,
    },
    End {
        seq: u64,
    },
    Error {
        message: String,
    },
}

struct EngineSession {
    pipeline: EnginePipeline,
    media_ctx: MediaContext,
    executor: EngineDrawExecutor,
    generated_cache: GeneratedImageCache,
    presenter: MetalPresenter,
    textures: TextureRegistry,
    fps: u32,
    duration: f64,
}

impl EngineSession {
    fn render_frame(
        &mut self,
        frame_index: u32,
        render_scale: f32,
        decode_scale: Option<f32>,
    ) -> anyhow::Result<()> {
        let EngineSession {
            pipeline,
            media_ctx,
            executor,
            generated_cache,
            presenter,
            textures,
            ..
        } = self;
        presenter.begin_frame()?;
        let render = pipeline.render_frame(frame_index)?;
        let mut draw = render.draw;
        let mut media_plan = render.media;
        let gpu_section = render.gpu;
        if let Some(ref gpu) = gpu_section {
            opencat_engine::render::cpu_execute_gpu_streams(&mut media_plan, gpu, false)?;
        }
        if let Some(s) = decode_scale.filter(|s| *s > 0.0 && *s < 1.0) {
            for (w, h) in media_plan.image_draw_sizes.values_mut() {
                *w = ((*w as f32 * s).round() as u32).max(1);
                *h = ((*h as f32 * s).round() as u32).max(1);
            }
        }
        let gpu_tokens: Vec<TextureId> = media_plan
            .generated_images
            .iter()
            .filter_map(|g| g.gpu.map(|h| TextureId::from_raw(h.token)))
            .collect();
        let loader = pipeline.loader();
        let result = presenter.with_canvas_and_resolver(textures, &mut |canvas, resolver| {
            canvas.reset_matrix();
            if render_scale != 1.0 {
                canvas.scale((render_scale, render_scale));
            }
            execute_render_frame_with_gpu(
                &mut draw,
                &media_plan,
                loader,
                opencat_engine::render::frame::FrameExec {
                    executor,
                    media_ctx,
                    generated_cache,
                },
                resolver,
                canvas,
            )
            .map_err(|e| anyhow::anyhow!("{e}"))
        });
        for id in gpu_tokens {
            textures.release(id);
        }
        result?;
        presenter.end_frame()?;
        presenter.present_frame()?;
        Ok(())
    }
}

struct EngineCtrl {
    geometry: Option<(i32, i32, f32)>,
    frame: u32,
    anchor: Instant,
    anchor_frame: u32,
    playing: bool,
    ended: bool,
    dirty: bool,
    fps64: f64,
    total: u32,
    total_f: f64,
}

impl EngineCtrl {
    fn apply(&mut self, kind: ToEngine) -> bool {
        match kind {
            ToEngine::Geometry { rw, rh, scale } => {
                self.geometry = Some((rw, rh, scale));
                self.dirty = true;
            }
            ToEngine::Play { frame: from } => {
                self.frame = if from + 1 >= self.total { 0 } else { from };
                self.ended = false;
                self.anchor_frame = self.frame;
                self.anchor = Instant::now();
                self.playing = true;
                self.dirty = true;
            }
            ToEngine::Pause => {
                if self.playing {
                    let elapsed = self.anchor.elapsed().as_secs_f64() * self.fps64;
                    let now = self.anchor_frame as f64 + elapsed;
                    self.frame = if now >= self.total_f { self.total - 1 } else { (now.floor() as u32).min(self.total - 1) };
                }
                self.playing = false;
                self.dirty = true;
            }
            ToEngine::Seek { frame: to } => {
                self.frame = to.min(self.total - 1);
                self.ended = false;
                self.anchor_frame = self.frame;
                self.anchor = Instant::now();
                self.dirty = true;
            }
            ToEngine::Shutdown => {
                return true;
            },
        }
        false
    }
}

struct PreviewAudioSource {
    samples: Arc<Vec<f32>>,
    sample_rate: NonZeroU32,
    channels: NonZeroU16,
    position: usize,
}

impl Iterator for PreviewAudioSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let sample = self.samples.get(self.position).copied()?;
        self.position += 1;
        Some(sample)
    }
}

impl Source for PreviewAudioSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        self.channels
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        let per_second = (self.sample_rate.get() as f64) * (self.channels.get() as f64);
        let left = (self.samples.len().saturating_sub(self.position)) as f64;
        Some(Duration::from_secs_f64(left / per_second))
    }
}

struct PreviewAudio {
    _sink: MixerDeviceSink,
    player: Player,
    samples: Arc<Vec<f32>>,
    sample_rate: u32,
    channels: u16,
}

impl PreviewAudio {
    fn open(samples: Vec<f32>, sample_rate: u32, channels: u16) -> Option<Self> {
        if samples.is_empty() {
            return None;
        }
        let sink = match DeviceSinkBuilder::open_default_sink() {
            Ok(sink) => sink,
            Err(e) => {
                error!("nex.opencat.preview: the audio output device could not be opened: {e}");
                return None;
            }
        };
        let player = Player::connect_new(sink.mixer());
        Some(Self {
            _sink: sink,
            player,
            samples: Arc::new(samples),
            sample_rate,
            channels,
        })
    }

    fn play_from(&mut self, time: f64, playing: bool) {
        self.player.stop();
        let start = ((time.max(0.0) * self.sample_rate as f64) as usize * self.channels as usize).min(self.samples.len());
        if start >= self.samples.len() {
            return;
        }
        let (Some(sample_rate), Some(channels)) = (NonZeroU32::new(self.sample_rate), NonZeroU16::new(self.channels)) else {
            return;
        };
        self.player.append(PreviewAudioSource {
            samples: self.samples.clone(),
            sample_rate,
            channels,
            position: start,
        });
        if playing {
            self.player.play();
        }
    }

    fn pause(&mut self) {
        self.player.pause();
    }
}

struct Session {
    to_engine: mpsc::Sender<Command>,
    from_engine: mpsc::Receiver<FromEngine>,
    cancel: Arc<AtomicBool>,
    child: Option<Retained<NSView>>,
    layer: *const c_void,
    comp_w: f64,
    comp_h: f64,
    duration: f64,
    fps: u32,
    total: u32,
    geometry: Option<(i32, i32, f32)>,
    view: Option<(f64, f64, f64, f64)>,
    ready: bool,
    ended: bool,
    frame: u32,
    last_progress: Instant,
}

struct State {
    cx: ComponentContext,
    container: Retained<NSView>,
    target: Retained<TimerTarget>,
    timer: Option<Retained<NSTimer>>,
    source: Option<String>,
    paused: bool,
    last_reload: Option<u64>,
    session: Option<Session>,
    audio: Option<PreviewAudio>,
    has_audio: bool,
    pending_seek: Option<f64>,
    dropped: bool,
    seq: u64,
}

struct TimerIvars {
    state: RefCell<Option<Weak<RefCell<State>>>>,
}

use std::rc::Weak;


define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TimerIvars]
    #[name = "NexOpencatPreviewTimer"]
    struct TimerTarget;

    unsafe impl NSObjectProtocol for TimerTarget {}

    impl TimerTarget {
        #[unsafe(method(tick:))]
        fn tick(&self, timer: &NSTimer) {
            let Some(state) = self.ivars().state.borrow().as_ref().and_then(|w| w.upgrade()) else {
                timer.invalidate();
                return;
            };
            tick(state);
        }
    }
);

impl TimerTarget {
    fn new() -> Retained<Self> {
        let mtm = main_mtm();
        let this = Self::alloc(mtm).set_ivars(TimerIvars { state: RefCell::new(None) });
        unsafe { msg_send![super(this), init] }
    }
}

fn main_mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("nex.opencat.preview must run on the main thread")
}

pub struct OpencatPreview {
    state: Rc<RefCell<State>>,
}

impl OpencatPreview {
    pub fn new(cx: ComponentContext) -> Self {
        let mtm = main_mtm();
        let container = NSView::new(mtm);
        let target = TimerTarget::new();
        let state = Rc::new(RefCell::new(State {
            cx,
            container,
            target: target.clone(),
            timer: None,
            source: None,
            paused: false,
            last_reload: None,
            session: None,
            audio: None,
            has_audio: false,
            pending_seek: None,
            dropped: false,
            seq: 0,
        }));
        *target.ivars().state.borrow_mut() = Some(Rc::downgrade(&state));
        OpencatPreview { state }
    }
}

impl NativeComponent for OpencatPreview {
    fn view(&self) -> Retained<NSView> {
        self.state.borrow().container.clone()
    }

    fn set_prop(&mut self, name: &str, value: Option<&JsonValue>) {
        let mut s = self.state.borrow_mut();
        match name {
            "source" => {
                let new = value.and_then(|v| v.as_str()).map(str::to_owned);
                if new == s.source {
                    return;
                }
                s.source = new;
                if s.source.is_some() {
                    begin_open(&mut s);
                } else {
                    discard(&mut s);
                }
            }
            "paused" => {
                s.paused = value.and_then(|v| v.as_bool()).unwrap_or(false);
                if s.paused {
                    send_cmd(&mut s, ToEngine::Pause);
                    audio_pause(&mut s);
                } else {
                    let frame = s.session.as_ref().map_or(0, |session| if session.ended { 0 } else { session.frame });
                    send_cmd(&mut s, ToEngine::Play { frame });
                    audio_play(&mut s);
                }
            }
            "reload" => {
                let n = value.and_then(|v| v.as_u64());
                if n == s.last_reload {
                    return;
                }
                let first = s.last_reload.is_none();
                s.last_reload = n;
                if s.source.is_some() && !(first && s.session.is_some()) {
                    begin_open(&mut s);
                }
            }
            _ => {}
        }
    }

    fn command(&mut self, name: &str, args: &JsonValue) {
        let mut s = self.state.borrow_mut();
        match name {
            "seek" => {
                if let Some(time) = args.get("time").and_then(JsonValue::as_f64) {
                    seek(&mut s, time);
                }
            }
            "play" => {
                s.paused = false;
                let frame = s.session.as_ref().map_or(0, |session| if session.ended { 0 } else { session.frame });
                send_cmd(&mut s, ToEngine::Play { frame });
                audio_play(&mut s);
            }
            "pause" => {
                s.paused = true;
                send_cmd(&mut s, ToEngine::Pause);
                audio_pause(&mut s);
            }
            "reload" => {
                if s.source.is_some() {
                    begin_open(&mut s);
                }
            }
            _ => {}
        }
    }
}

impl Drop for OpencatPreview {
    fn drop(&mut self) {
        let mut s = self.state.borrow_mut();
        s.dropped = true;
        discard(&mut s);
    }
}


fn tick(state: Rc<RefCell<State>>) {
    let mut s = state.borrow_mut();
    if s.dropped {
        return;
    }
    if s.session.is_none() {
        return;
    }
    drain(&mut s);
    update_geometry(&mut s);
}

fn restart_timer(s: &mut State) {
    if let Some(t) = s.timer.take() {
        t.invalidate();
    }
    if s.session.is_none() {
        return;
    }
    let selector = sel!(tick:);
    let timer: Option<Retained<NSTimer>> = unsafe {
        msg_send![
            NSTimer::class(),
            scheduledTimerWithTimeInterval: TICK_INTERVAL,
            target: &*s.target,
            selector: selector,
            userInfo: None::<&AnyObject>,
            repeats: true
        ]
    };
    match timer {
        Some(t) => s.timer = Some(t),
        None => error!("nex.opencat.preview: the run loop would not schedule its timer"),
    }
}

fn discard(s: &mut State) {
    if let Some(session) = s.session.take() {
        if let Some(child) = &session.child {
            child.removeFromSuperview();
        }
        session.cancel.store(true, Ordering::Relaxed);
        let _ = session.to_engine.send(Command { seq: 0, kind: ToEngine::Shutdown });
    }
    if let Some(audio) = s.audio.take() {
        audio.player.stop();
    }
    s.has_audio = false;
    if let Some(t) = s.timer.take() {
        t.invalidate();
    }
    s.pending_seek = None;
}

fn send_cmd(s: &mut State, kind: ToEngine) {
    if s.session.is_none() {
        return;
    }
    s.seq += 1;
    if let Some(session) = s.session.as_ref() {
        let _ = session.to_engine.send(Command { seq: s.seq, kind });
    }
}

fn session_time(s: &State) -> f64 {
    let Some(session) = s.session.as_ref() else { return 0.0 };
    let fps = session.fps.max(1) as f64;
    let frame = if session.ended { 0 } else { session.frame };
    ((frame as f64) / fps).min(session.duration.max(0.0))
}

fn audio_play(s: &mut State) {
    let time = session_time(s);
    if let Some(audio) = &mut s.audio {
        audio.play_from(time, true);
    }
}

fn audio_pause(s: &mut State) {
    if let Some(audio) = &mut s.audio {
        audio.pause();
    }
}

fn audio_seek(s: &mut State, time: f64) {
    if let Some(audio) = &mut s.audio {
        audio.play_from(time, !s.paused);
    }
}

fn begin_open(s: &mut State) {
    let Some(source) = s.source.clone() else { return };
    discard(s);
    let layer = MetalPresenter::create_layer(640, 360);
    if layer.is_null() {
        s.cx.emit("error", json!({ "message": "the preview Metal layer could not be created" }));
        return;
    }
    let layer_ptr = layer;
    let layer = LayerPtr(layer);
    let (tx, rx) = mpsc::channel();
    let (etx, erx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let path = PathBuf::from(&source);
    let engine_cancel = cancel.clone();
    if std::thread::Builder::new()
        .stack_size(ENGINE_STACK)
        .spawn(move || engine_main(path, etx, rx, engine_cancel, layer))
        .is_err()
    {
        unsafe {
            drop(Retained::<CALayer>::from_raw(layer_ptr as *mut CALayer));
        }
        s.cx.emit("error", json!({ "message": "the preview engine thread could not start" }));
        return;
    }
    s.seq = 0;
    s.session = Some(Session {
        to_engine: tx,
        from_engine: erx,
        cancel,
        child: None,
        layer: layer_ptr,
        comp_w: 0.0,
        comp_h: 0.0,
        duration: 0.0,
        fps: 1,
        total: 1,
        geometry: None,
        view: None,
        ready: false,
        ended: false,
        frame: 0,
        last_progress: Instant::now(),
    });
    restart_timer(s);
}

fn drain(s: &mut State) {
    loop {
        let msg = match s.session.as_mut() {
            Some(session) => match session.from_engine.try_recv() {
                Ok(msg) => msg,
                Err(_) => return,
            },
            None => return,
        };
        match msg {
            FromEngine::Opened {
                comp_w,
                comp_h,
                duration,
                fps,
                total,
            } => {
                let Some(layer) = s.session.as_ref().map(|session| session.layer) else { return };
                let mtm = main_mtm();
                let child = NSView::new(mtm);
                unsafe {
                    child.setLayer(Some(&*(layer as *const CALayer)));
                    child.setWantsLayer(true);
                }
                s.container.addSubview(&child);
                if let Some(session) = s.session.as_mut() {
                    session.child = Some(child);
                    session.comp_w = comp_w;
                    session.comp_h = comp_h;
                    session.duration = duration;
                    session.fps = fps;
                    session.total = total;
                    session.geometry = None;
                    session.view = None;
                    session.ready = false;
                    session.ended = false;
                    session.frame = 0;
                }
                if let Some(time) = s.pending_seek.take() {
                    let fps64 = fps.max(1) as f64;
                    let total = total.max(1);
                    let frame = ((time.max(0.0) * fps64).floor() as u32).min(total.saturating_sub(1));
                    if let Some(session) = s.session.as_mut() {
                        session.frame = frame;
                    }
                    send_cmd(s, ToEngine::Seek { frame });
                }
                update_geometry(s);
            }
            FromEngine::Audio {
                samples,
                sample_rate,
                channels,
            } => {
                s.has_audio = true;
                s.audio = PreviewAudio::open(samples, sample_rate, channels);
                let ready = s.session.as_ref().map_or(false, |session| session.ready);
                if s.audio.is_some() && ready && !s.paused {
                    audio_play(s);
                }
            }
            FromEngine::Ready {
                duration,
                fps,
                width,
                height,
                seq,
            } => {
                if let Some(session) = s.session.as_mut() {
                    session.ready = true;
                }
                let has_audio = s.has_audio;
                s.cx.emit("ready", json!({ "duration": duration, "fps": fps, "width": width, "height": height, "audio": has_audio }));
                if seq >= s.seq {
                    emit_progress(s, 0.0, true);
                }
                if !s.paused {
                    let frame = s.session.as_ref().map_or(0, |session| session.frame);
                    send_cmd(s, ToEngine::Play { frame });
                    audio_play(s);
                }
            }
            FromEngine::Frame { index, time, seq } => {
                if seq < s.seq {
                    continue;
                }
                if let Some(session) = s.session.as_mut() {
                    session.frame = index;
                }
                emit_progress(s, time, s.paused);
            }
            FromEngine::End { seq } => {
                if seq < s.seq {
                    continue;
                }
                if let Some(session) = s.session.as_mut() {
                    session.ended = true;
                }
                audio_pause(s);
                s.cx.emit("end", json!({}));
            }
            FromEngine::Error { message } => {
                s.cx.emit("error", json!({ "message": message }));
                discard(s);
            }
        }
    }
}

fn update_geometry(s: &mut State) {
    let Some(session) = s.session.as_ref() else { return };
    if session.comp_w <= 0.0 || session.comp_h <= 0.0 {
        return;
    }
    let bounds = s.container.bounds();
    let cw = bounds.size.width as f64;
    let ch = bounds.size.height as f64;
    if cw < MIN_SIZE || ch < MIN_SIZE {
        return;
    }
    let fit = (cw / session.comp_w).min(ch / session.comp_h).min(1.0);
    let pixel = s
        .container
        .window()
        .map(|w| w.backingScaleFactor() as f64)
        .unwrap_or(MAX_PIXEL_RATIO)
        .min(MAX_PIXEL_RATIO);
    let scale = fit * pixel;
    let vw = (session.comp_w * fit).round().max(1.0);
    let vh = (session.comp_h * fit).round().max(1.0);
    let vx = ((cw - vw) / 2.0).max(0.0);
    let vy = ((ch - vh) / 2.0).max(0.0);
    let view_frame = NSRect::new(NSPoint::new(vx, vy), NSSize::new(vw, vh));
    let cap_w = ((session.comp_w * MAX_PIXEL_RATIO).ceil() as i32).max(1);
    let cap_h = ((session.comp_h * MAX_PIXEL_RATIO).ceil() as i32).max(1);
    let rw = ((session.comp_w * scale).round() as i32).min(cap_w).max(1);
    let rh = ((session.comp_h * scale).round() as i32).min(cap_h).max(1);
    let eff = ((rw as f64) / session.comp_w).min((rh as f64) / session.comp_h) as f32;
    let geom = (rw, rh, eff);
    let view = (vx, vy, vw, vh);
    if session.geometry == Some(geom) && session.view == Some(view) {
        return;
    }
    let layer = session.layer;
    if session.view != Some(view) {
        if let Some(child) = s.session.as_ref().and_then(|session| session.child.as_ref()) {
            child.setFrame(view_frame);
        }
        unsafe {
            let layer_ref: &CALayer = &*(layer as *const CALayer);
            let _: () = msg_send![class!(CATransaction), begin];
            let _: () = msg_send![class!(CATransaction), setDisableActions: true];
            let _: () = msg_send![layer_ref, setContentsScale: pixel];
            let _: () = msg_send![layer_ref, setFrame: view_frame];
            let _: () = msg_send![class!(CATransaction), commit];
        }
    }
    if let Some(session) = s.session.as_mut() {
        session.view = Some(view);
        if session.geometry != Some(geom) {
            unsafe {
                let layer_ref: &CALayer = &*(layer as *const CALayer);
                let _: () = msg_send![layer_ref, setDrawableSize: NSSize::new(rw as f64, rh as f64)];
            }
            session.geometry = Some(geom);
            send_cmd(s, ToEngine::Geometry { rw, rh, scale: eff });
        }
    }
}

fn seek(s: &mut State, time: f64) {
    let Some(session) = s.session.as_ref() else {
        s.pending_seek = Some(time);
        return;
    };
    let fps = session.fps.max(1) as f64;
    let total = session.total.max(1);
    let frame = ((time.max(0.0) * fps).floor() as u32).min(total.saturating_sub(1));
    if let Some(session) = s.session.as_mut() {
        session.frame = frame;
        session.ended = false;
    }
    send_cmd(s, ToEngine::Seek { frame });
    let duration = s.session.as_ref().map_or(0.0, |session| session.duration);
    let at = (frame as f64 / fps).min(duration);
    audio_seek(s, at);
    emit_progress(s, at, true);
}

fn emit_progress(s: &mut State, time: f64, force: bool) {
    let now = Instant::now();
    {
        let Some(session) = s.session.as_ref() else { return };
        if !force && now.duration_since(session.last_progress) < Duration::from_secs_f64(PROGRESS_INTERVAL) {
            return;
        }
    }
    if let Some(session) = s.session.as_mut() {
        session.last_progress = now;
    }
    let Some(session) = s.session.as_ref() else { return };
    let duration = session.duration;
    let frame = session.frame;
    s.cx.emit(
        "progress",
        json!({ "time": time, "frame": frame, "duration": duration }),
    );
}


pub(crate) fn engine_main(source: PathBuf, cmd_tx: mpsc::Sender<FromEngine>, cmd_rx: mpsc::Receiver<Command>, cancel: Arc<AtomicBool>, layer: LayerPtr) {
    ensure_gpu_env();
    let presenter = match MetalPresenter::for_layer(layer.0) {
        Ok(presenter) => presenter,
        Err(e) => {
            let _ = cmd_tx.send(FromEngine::Error { message: format!("the preview renderer failed to start: {e:#}") });
            return;
        }
    };
    let text = match std::fs::read_to_string(&source) {
        Ok(text) => text,
        Err(e) => {
            let _ = cmd_tx.send(FromEngine::Error { message: format!("could not read {}: {e}", source.display()) });
            return;
        }
    };
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let base = Path::new(&source).parent().map(Path::to_path_buf);
    let mut pipeline = match open_engine_pipeline(&text, base.as_deref()) {
        Ok(pipeline) => pipeline,
        Err(e) => {
            let _ = cmd_tx.send(FromEngine::Error { message: format!("OpenCat could not open the composition: {e:#}") });
            return;
        }
    };
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let info = pipeline.info().clone();
    let total = duration_secs_to_frames(info.duration, info.fps).max(1);
    let fps = info.fps.max(1);
    let video_assets: Vec<_> = pipeline.pipeline().catalog().videos.keys().cloned().collect();
    let mut assets: Vec<PathBuf> = Vec::new();
    for asset_id in &video_assets {
        if let Some(path) = pipeline.loader().handle(asset_id).and_then(|h| h.local_path()).map(Path::to_path_buf) {
            assets.push(path);
        }
    }
    let mut media_ctx = MediaContext::new();
    media_ctx.set_composition_fps(fps);
    media_ctx.enable_realtime_decode();
    for path in &assets {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        media_ctx.warmup_video(path);
    }
    let _ = cmd_tx.send(FromEngine::Opened {
        comp_w: info.width as f64,
        comp_h: info.height as f64,
        duration: info.duration,
        fps,
        total,
    });
    if !cancel.load(Ordering::Relaxed) {
        match build_audio_track_from_pipeline(&pipeline) {
            Ok(Some(track)) => {
                let _ = cmd_tx.send(FromEngine::Audio {
                    samples: track.samples,
                    sample_rate: track.sample_rate,
                    channels: track.channels,
                });
            }
            Ok(None) => {},
            Err(e) => {
                error!("nex.opencat.preview: the audio mix could not be built: {e:#}");
            }
        }
    }
    let mut session = EngineSession {
        pipeline,
        media_ctx,
        executor: EngineDrawExecutor::new(),
        generated_cache: generated_image_cache_from_env(),
        presenter,
        textures: TextureRegistry::new(),
        fps,
        duration: info.duration,
    };
    let fps64 = fps as f64;
    let mut ctrl = EngineCtrl {
        geometry: None,
        frame: 0,
        anchor: Instant::now(),
        anchor_frame: 0,
        playing: false,
        ended: false,
        dirty: true,
        fps64,
        total,
        total_f: total as f64,
    };
    let mut ready_sent = false;
    let mut errored = false;
    let mut rendered: Option<u32> = None;
    let mut last_seq: u64 = 0;

    'engine: loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut shutdown = false;
        let mut merged_seek: Option<u32> = None;
        loop {
            match cmd_rx.try_recv() {
                Ok(Command { seq, kind }) => {
                    last_seq = seq;
                    match kind {
                        ToEngine::Seek { frame } => merged_seek = Some(frame),
                        ToEngine::Shutdown => {
                            shutdown = true;
                            break;
                        }
                        other => {
                            if ctrl.apply(other) {
                                shutdown = true;
                                break;
                            }
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    shutdown = true;
                    break;
                }
            }
        }
        if shutdown {
            break;
        }
        if let Some(frame) = merged_seek {
            ctrl.apply(ToEngine::Seek { frame });
        }
        if ctrl.playing {
            let elapsed = ctrl.anchor.elapsed().as_secs_f64() * ctrl.fps64;
            let now = ctrl.anchor_frame as f64 + elapsed;
            if now >= ctrl.total_f {
                ctrl.frame = ctrl.total - 1;
                ctrl.ended = true;
                ctrl.playing = false;
                ctrl.dirty = true;
                let _ = cmd_tx.send(FromEngine::End { seq: last_seq });
            } else {
                let want = now.floor() as u32;
                if want != ctrl.frame {
                    ctrl.frame = want;
                }
            }
        }
        if ctrl.dirty || rendered != Some(ctrl.frame) {
            if let Some((rw, rh, scale)) = ctrl.geometry {
                if rw > 0 && rh > 0 {
                    ctrl.dirty = false;
                    let media_scale = scale * MEDIA_QUALITY;
                    let decode_scale = if media_scale > 0.0 && media_scale < 1.0 { Some(media_scale) } else { None };
                    let pool = unsafe { NSAutoreleasePool::new() };
                    let result = session.render_frame(ctrl.frame, scale, decode_scale);
                    drop(pool);
                    rendered = Some(ctrl.frame);
                    match result {
                        Ok(()) => {
                            if !ready_sent {
                                ready_sent = true;
                                let _ = cmd_tx.send(FromEngine::Ready {
                                    duration: session.duration,
                                    fps: session.fps,
                                    width: rw as u32,
                                    height: rh as u32,
                                    seq: last_seq,
                                });
                            }
                            let _ = cmd_tx.send(FromEngine::Frame {
                                index: ctrl.frame,
                                time: (ctrl.frame as f64 / ctrl.fps64).min(session.duration),
                                seq: last_seq,
                            });
                        }
                        Err(e) => {
                            if !errored {
                                errored = true;
                                let _ = cmd_tx.send(FromEngine::Error { message: format!("{e:#}") });
                            }
                            ctrl.playing = false;
                        }
                    }
                    continue 'engine;
                }
            }
        }
        if ctrl.playing {
            let elapsed = ctrl.anchor.elapsed().as_secs_f64() * ctrl.fps64;
            let now = ctrl.anchor_frame as f64 + elapsed;
            if now < ctrl.total_f {
                let want = now.floor() as u32;
                let remain = (want as f64 + 1.0 - ctrl.anchor_frame as f64) / ctrl.fps64 - elapsed;
                if remain > 0.0 {
                    match cmd_rx.recv_timeout(Duration::from_secs_f64(remain)) {
                        Ok(Command { seq, kind }) => {
                            last_seq = seq;
                            match kind {
                                ToEngine::Seek { frame } => {
                                    ctrl.apply(ToEngine::Seek { frame });
                                }
                                ToEngine::Shutdown => break,
                                other => {
                                    if ctrl.apply(other) {
                                        break;
                                    }
                                }
                            }
                            continue 'engine;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => continue 'engine,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            }
        }
        match cmd_rx.recv() {
            Ok(Command { seq, kind }) => {
                last_seq = seq;
                match kind {
                    ToEngine::Seek { frame } => {
                        ctrl.apply(ToEngine::Seek { frame });
                    }
                    ToEngine::Shutdown => break,
                    other => {
                        if ctrl.apply(other) {
                            break;
                        }
                    }
                }
            }
            Err(_) => break,
        }
    }
    drop(session);
}
