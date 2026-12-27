import { computed, createAnimatedValue, effect, nativeComponent, reduceMotion, signal, Text, View, Video, type NativeComponentRef, type VideoRef } from "nsh";
import { FileDialog } from "nsh/desktop";
import { Button, IconButton, WindowControls } from "../ui";
import { windowMaximized } from "../state/ui";
import { closeVideoPage, exportVideoPanel, refreshVideoPanel, updateVideoPanel, videoPanel, videoSrc } from "../state/video";
import { runPluginAction } from "../state/plugins";
import { focusedPaneId, paneInfo } from "../nex/client";
import { settings } from "../state/settings";
import { Timeline } from "./Timeline";

interface PreviewProps {
  source: string;
  reload: number;
  paused: boolean;
}

interface PreviewEvents {
  ready: { duration: number; fps: number; width: number; height: number; audio: boolean };
  progress: { time: number; frame: number; duration: number };
  end: Record<string, never>;
  error: { message: string };
}

const OpenCatPreview = nativeComponent<PreviewProps, PreviewEvents>("nex.opencat.preview", {
  props: ["source", "reload", "paused"],
  events: ["ready", "progress", "end", "error"],
});

function clock(seconds: number): string {
  const s = Number.isFinite(seconds) && seconds > 0 ? Math.floor(seconds) : 0;
  return Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0");
}

function IndeterminateBar(props: { class?: string }) {
  const trackW = signal(0);
  const x = createAnimatedValue(0);
  const still = () => reduceMotion() || settings().animationStyle === "off";
  const fillW = () => Math.round(trackW() * 0.4);
  effect(() => {
    x.stop();
    if (still() || trackW() <= 0) {
      x.set(0);
      return;
    }
    x.set(-fillW());
    x.keyframes([-fillW(), trackW()], { duration: 1200, easing: "linear", iterations: "infinite" });
  });
  return (
    <View class={`h-[2px] rounded-full bg-tab-hover overflow-hidden ${props.class ?? ""}`} onLayout={(e) => trackW.set(e.bounds.size.width)}>
      <View class="h-full bg-status-working" style={{ width: fillW(), translate: [x, 0] }} />
    </View>
  );
}

function BusyOverlay(props: { text: string; elapsed?: number }) {
  return (
    <View class="absolute inset-0 items-center justify-center px-4 gap-2">
      <Text class="text-[12px] text-fg-muted text-center">{props.text}</Text>
      <IndeterminateBar class="w-44" />
      {props.elapsed != null ? <Text class="text-[11px] text-fg-muted">{clock(props.elapsed)}</Text> : null}
    </View>
  );
}

function ErrorOverlay(props: { text: string }) {
  return (
    <View class="absolute inset-0 items-center justify-center px-4">
      <Text class="text-[12px] text-fg-muted text-center">{props.text}</Text>
    </View>
  );
}

export function VideoPanel(props: {
  onDockPressDown?: (at: { x: number; y: number }) => void;
  titleBar?: boolean;
  windowControls?: boolean;
  leadingInset?: number;
}) {
  const video = signal<VideoRef | null>(null);
  const preview = signal<NativeComponentRef | null>(null);
  const at = () => videoPanel();
  const blank = () => at()?.kind === "blank";
  const src = () => {
    const s = at();
    return s ? videoSrc(s) : null;
  };
  const useNative = computed(() => !!at()?.native);
  const isEmpty = computed(() => at()?.kind === "blank");
  const status = computed(() => at()?.status ?? null);
  const videoPath = computed(() => src());
  const useVideo = computed(() => !useNative() && videoPath() != null);
  const duration = () => Math.max(0.0001, at()?.duration ?? 0);
  const panelTitle = () => {
    const s = at();
    return s ? s.name || s.title || "" : "";
  };
  const exporting = () => !!at()?.exporting || at()?.exportId != null;
  const isExporting = computed(() => exporting());
  const canExport = () => {
    const s = at();
    if (!s || s.kind === "blank" || s.status !== "ready" || exporting()) return false;
    if (s.kind === "render") return !!(s.exportArgv && s.exportArgv.length > 0);
    return true;
  };
  const resetPreview = () => {
    const s = at();
    if (!s || s.kind === "blank" || s.status === "rendering") return;
    if (s.native || s.kind === "render") {
      refreshVideoPanel();
      return;
    }
    video()?.seek(0);
    updateVideoPanel({ currentTime: 0 });
  };
  const seekTo = (t: number) => {
    if (at()?.native) preview()?.command("seek", { time: t });
    else video()?.seek(t);
    updateVideoPanel({ currentTime: t });
  };
  const elapsed = signal(0);
  effect(() => {
    if (status() !== "rendering") return;
    const started = Date.now();
    const timer = setInterval(() => elapsed.set(Math.floor((Date.now() - started) / 1000)), 1000);
    return () => clearInterval(timer);
  });
  const chooseProject = async () => {
    let picked: string | null;
    try {
      picked = await FileDialog.openFolder({
        title: "Open HyperFrames Project",
        directory: paneInfo(focusedPaneId())?.cwd ?? null,
      });
    } catch {
      return;
    }
    if (!picked) return;
    runPluginAction("opencat_video", { source: picked });
  };
  return (
    <View testID="video-panel" class="absolute inset-0 overflow-hidden flex-col">
      <View
        class="flex-row items-center h-8 pr-1.5 gap-1"
        style={{ backgroundColor: "#00000014", paddingLeft: (props.leadingInset ?? 0) > 0 ? props.leadingInset : 6 }}
        desktop={{ windowDrag: props.titleBar ? true : undefined }}
        onPressDown={(e: any) =>
          props.onDockPressDown?.({ x: e.pagePosition?.x ?? e.position.x, y: e.pagePosition?.y ?? e.position.y })
        }
      >
        {props.windowControls ? <WindowControls class="self-start ml-1" maximized={windowMaximized()} height={32} /> : null}
        <Text class="text-[11px] text-fg-muted line-clamp-1 shrink">{panelTitle()}</Text>
        <View class="flex-1" />
        <IconButton variant="pane" icon="folder" label="Import" testID="video-import" onPress={() => void chooseProject()} />
        <IconButton variant="pane" icon="resetKey" label="Reset" testID="video-reset" disabled={blank() || at()?.status === "rendering"} onPress={resetPreview} />
        <IconButton variant="pane" icon="download" label="Export" testID="video-export" disabled={!canExport()} onPress={() => void exportVideoPanel()} />
        <IconButton variant="pane" icon="close" label="Close" testID="video-close" onPress={closeVideoPage} />
      </View>
      <View class="flex-1 overflow-hidden" style={{ backgroundColor: "#000000" }}>
        {useNative() ? (
          <View class="absolute inset-0">
            <OpenCatPreview
              ref={(r: any) => preview.set(r)}
              testID="opencat-preview"
              class="absolute inset-0"
              source={at()?.source ?? ""}
              reload={at()?.reloadAt ?? 0}
              paused={!!at()?.paused}
              onReady={(e) => updateVideoPanel({ status: "ready", duration: e.duration, fps: e.fps, currentTime: 0, hasAudio: !!e.audio })}
              onProgress={(e) => updateVideoPanel({ currentTime: e.time })}
              onEnd={() => updateVideoPanel({ paused: true })}
              onError={(e) => updateVideoPanel({ status: "error", error: e.message })}
            />
            {status() === "rendering" ? <BusyOverlay text={"Loading " + panelTitle() + "…"} elapsed={elapsed()} /> : null}
            {status() === "error" ? <ErrorOverlay text={at()?.error || ""} /> : null}
          </View>
        ) : useVideo() ? (
          <Video
            ref={(r: any) => video.set(r)}
            testID="video-player"
            src={videoPath()!}
            paused={!!at()?.paused}
            progressUpdateInterval={100}
            onProgress={(e) => updateVideoPanel({ currentTime: e.currentTime, duration: e.duration })}
            onEnd={() => updateVideoPanel({ paused: true })}
            onError={(e) => updateVideoPanel({ status: "error", error: e.message })}
          />
        ) : null}
        {useNative() || useVideo() ? null : isEmpty() ? (
          <View class="absolute inset-0 items-center justify-center px-4 gap-3">
            <Text class="text-[12px] text-fg-muted text-center">Choose a HyperFrames project folder to render with OpenCat.</Text>
            <Button label="Open Project…" variant="secondary" size="sm" testID="video-open-project" onPress={() => void chooseProject()} />
          </View>
        ) : status() === "rendering" ? (
          <BusyOverlay text={"Rendering " + panelTitle() + "…"} elapsed={elapsed()} />
        ) : (
          <ErrorOverlay text={at()?.error || ""} />
        )}
      </View>
      {isExporting() ? (
        <View class="flex-row items-center gap-2 px-3" style={{ height: 28 }}>
          <Text class="text-[11px] text-fg-muted">Exporting…</Text>
          <IndeterminateBar class="flex-1" />
        </View>
      ) : null}
      {isEmpty() ? null : (
        <Timeline
          time={at()?.currentTime ?? 0}
          duration={duration()}
          fps={at()?.fps}
          paused={!!at()?.paused}
          hasAudio={!!at()?.hasAudio}
          title={panelTitle()}
          disabled={at()?.status !== "ready"}
          onTogglePlay={() => updateVideoPanel({ paused: !at()?.paused })}
          onScrub={seekTo}
          onScrubEnd={seekTo}
        />
      )}
    </View>
  );
}
