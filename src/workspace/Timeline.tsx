import { appearance } from "../state/appearance";
import { computed, signal, Text, View } from "nsh";
import { IconButton } from "../ui";

const CONTROLS_H = 32;
const RULER_H = 24;
const STRIP_TOP = 6;
const STRIP_BOTTOM = 10;
const LANE_GAP = 4;
const LABEL_W = 34;
const STEPS = [0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800, 3600];

function timecode(seconds: number, wide = false): string {
  const safe = Number.isFinite(seconds) && seconds > 0 ? seconds : 0;
  const total = Math.floor(safe);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  const head = hours > 0 ? `${hours}:${String(minutes).padStart(2, "0")}` : String(minutes);
  const base = `${head}:${String(secs).padStart(2, "0")}`;
  return wide ? `${base}.${Math.floor((safe - total) * 10)}` : base;
}

function palette() {
  const dark = appearance() === "dark";
  return {
    panel: dark ? "#17181d" : "#1e1f26",
    hairline: "#2a2b33",
    ruler: dark ? "#121318" : "#181920",
    tick: "#4c4d57",
    tickMinor: "#33343d",
    label: "#8b8c96",
    time: "#d6d7dd",
    video: "#2c3c56",
    videoBorder: "#3d5372",
    videoText: "#bcc8da",
    audio: "#2b4437",
    audioBorder: "#3b5d4a",
    audioText: "#b9d2c4",
    head: "#e8e9ee",
  };
}

export function Timeline(props: {
  time: number;
  duration: number;
  fps?: number;
  paused: boolean;
  hasAudio: boolean;
  title: string;
  disabled?: boolean;
  onTogglePlay: () => void;
  onScrub: (time: number) => void;
  onScrubEnd: (time: number) => void;
}) {
  const stripW = signal(0);
  const scrubbing = signal(false);
  const scrubAt = signal(0);
  const c = computed(() => palette());
  const lanes = computed(() => (props.hasAudio ? 2 : 1));
  const total = computed(() => (props.hasAudio ? 160 : 132));
  const laneArea = computed(() => total() - CONTROLS_H - RULER_H - STRIP_TOP - STRIP_BOTTOM);
  const laneH = computed(() => (laneArea() - (lanes() - 1) * LANE_GAP) / lanes());
  const shown = computed(() => {
    const t = scrubbing() ? scrubAt() : props.time;
    return Math.max(0, Math.min(t, props.duration));
  });
  const stepNow = computed(() => {
    const d = props.duration;
    const w = stripW();
    if (d <= 0 || w <= 0) return 1;
    for (const s of STEPS) {
      if ((s / d) * w >= 64) return s;
    }
    return STEPS[STEPS.length - 1];
  });
  const ticks = computed(() => {
    const d = props.duration;
    const w = stripW();
    if (d <= 0 || w <= 0) return [];
    const step = stepNow();
    const count = Math.floor(d / step + 1e-6);
    const out: { x: number; label: string }[] = [];
    for (let i = 0; i <= count; i++) {
      const t = i * step;
      out.push({ x: (t / d) * w, label: timecode(t) });
    }
    return out;
  });
  const minors = computed(() => {
    const d = props.duration;
    const w = stripW();
    if (d <= 0 || w <= 0) return [];
    const step = stepNow();
    const minor = step / 5;
    if ((minor / d) * w < 9) return [];
    const count = Math.floor(d / minor + 1e-6);
    const out: number[] = [];
    for (let i = 1; i <= count; i++) {
      const t = i * minor;
      if (Math.abs(t / step - Math.round(t / step)) > 1e-6) out.push((t / d) * w);
    }
    return out;
  });
  const timeAt = (x: number) => {
    const w = Math.max(1, stripW());
    return Math.max(0, Math.min(props.duration, (x / w) * props.duration));
  };
  const playX = () => {
    const w = stripW();
    if (w <= 0 || props.duration <= 0) return 0;
    return Math.max(0, Math.min(w - 1.5, (shown() / props.duration) * w - 0.75));
  };
  const headX = () => {
    const w = stripW();
    if (w <= 0 || props.duration <= 0) return 0;
    return Math.max(0, Math.min(w - 9, (shown() / props.duration) * w - 4.5));
  };
  const begin = (x: number) => {
    if (props.disabled || props.duration <= 0) return;
    const t = timeAt(x);
    scrubbing.set(true);
    scrubAt.set(t);
    props.onScrub(t);
  };
  const move = (x: number, held: boolean) => {
    if (!scrubbing() || !held || props.duration <= 0) return;
    const t = timeAt(x);
    scrubAt.set(t);
    props.onScrub(t);
  };
  const end = () => {
    if (!scrubbing()) return;
    scrubbing.set(false);
    props.onScrubEnd(scrubAt());
  };
  const laneTop = (i: number) => RULER_H + STRIP_TOP + i * (laneH() + LANE_GAP);
  return (
    <View
      testID="video-timeline"
      class="flex-col overflow-hidden"
      style={{ height: total(), backgroundColor: c().panel, borderTopWidth: 1, borderTopColor: c().hairline }}
    >
      <View class="flex-row items-center gap-2 px-2" style={{ height: CONTROLS_H, borderBottomWidth: 1, borderBottomColor: c().hairline }}>
        <IconButton
          variant="plain"
          icon={props.paused ? "play" : "pause"}
          label={props.paused ? "Play" : "Pause"}
          testID="video-play"
          disabled={!!props.disabled || props.duration <= 0}
          onPress={props.onTogglePlay}
        />
        <Text class="font-mono text-[11px]" style={{ color: c().time }}>
          {timecode(shown(), true)} / {timecode(props.duration)}
        </Text>
        <View class="flex-1" />
        {props.fps && props.fps > 0 ? (
          <Text class="text-[10px]" style={{ color: c().label }}>
            {props.fps} fps
          </Text>
        ) : null}
      </View>
      <View class="flex-1 overflow-hidden" onLayout={(e) => stripW.set(Math.max(1, e.bounds.size.width))}>
        <View
          class="absolute"
          style={{ left: 0, top: 0, width: stripW(), height: RULER_H, backgroundColor: c().ruler, pointerEvents: "none" }}
        >
          {minors().map((x) => (
            <View class="absolute" style={{ left: x, top: RULER_H - 6, width: 1, height: 6, backgroundColor: c().tickMinor }} />
          ))}
          {ticks().map((t) => (
            <View class="absolute" style={{ left: t.x, top: 0, width: 1, height: RULER_H, backgroundColor: c().tick }}>
              {t.x < stripW() - 44 ? (
                <Text class="absolute text-[9px]" style={{ left: 3, top: 4, color: c().label }}>
                  {t.label}
                </Text>
              ) : null}
            </View>
          ))}
        </View>
        <View class="absolute" style={{ left: 0, top: laneTop(0), width: stripW(), height: laneH(), pointerEvents: "none" }}>
          <View
            class="absolute inset-0 rounded-[4px]"
            style={{ backgroundColor: c().video, borderWidth: 1, borderColor: c().videoBorder }}
          >
            {ticks().slice(1).map((t) => (
              <View class="absolute" style={{ left: t.x, top: 0, width: 1, height: laneH(), backgroundColor: c().videoBorder, opacity: 0.55 }} />
            ))}
            <Text class="absolute text-[10px] font-medium" style={{ left: 6, top: (laneH() - 13) / 2, color: c().label }}>
              V1
            </Text>
            <Text
              class="absolute text-[11px] line-clamp-1"
              style={{ left: LABEL_W, top: (laneH() - 14) / 2, width: Math.max(0, stripW() - LABEL_W - 10), color: c().videoText }}
            >
              {props.title}
            </Text>
          </View>
        </View>
        {props.hasAudio ? (
          <View class="absolute" style={{ left: 0, top: laneTop(1), width: stripW(), height: laneH(), pointerEvents: "none" }}>
            <View
              class="absolute inset-0 rounded-[4px]"
              style={{ backgroundColor: c().audio, borderWidth: 1, borderColor: c().audioBorder }}
            >
              <Text class="absolute text-[10px] font-medium" style={{ left: 6, top: (laneH() - 13) / 2, color: c().label }}>
                A1
              </Text>
              <Text class="absolute text-[11px] line-clamp-1" style={{ left: LABEL_W, top: (laneH() - 14) / 2, color: c().audioText }}>
                Audio
              </Text>
            </View>
          </View>
        ) : null}
        <View
          class="absolute"
          style={{ left: playX(), top: 0, width: 1.5, height: RULER_H + STRIP_TOP + laneArea(), backgroundColor: c().head, pointerEvents: "none" }}
        />
        <View
          class="absolute"
          style={{ left: headX(), top: 3, width: 9, height: 8, borderRadius: 2, backgroundColor: c().head, pointerEvents: "none" }}
        />
        <View
          testID="video-timeline-scrub"
          class="absolute inset-0"
          style={{ cursor: props.disabled ? "default" : "col-resize" }}
          onPressDown={(e) => begin(e.position.x)}
          onMouseMove={(e) => move(e.position.x, !!e.pressedButton)}
          onMouseUp={() => end()}
          onMouseLeave={() => end()}
        />
      </View>
    </View>
  );
}