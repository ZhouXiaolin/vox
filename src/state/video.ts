import { platform, signal } from "nsh";
import { FileDialog } from "nsh/desktop";
import { Nex } from "nex-native";
import { currentSession, currentTab } from "../nex/client";
import { closeTab, renameTab } from "../nex/actions";
import { showToast } from "./toasts";

export interface VideoPlan {
  kind: "render" | "video" | "blank";
  title: string;
  name?: string;
  source: string;
  out?: string;
  cwd?: string;
  argv?: string[];
  exportArgv?: string[];
  env?: Record<string, string>;
}

export type VideoDockZone = "Left" | "Right" | "Up" | "Down";

export interface VideoState extends VideoPlan {
  // The tab the panel was opened in: it lives with that tab.
  tab: number;
  page?: boolean;
  opening?: boolean;
  native?: boolean;
  reloadAt?: number;
  zone: VideoDockZone;
  share: number;
  status: "rendering" | "ready" | "error";
  error?: string;
  execId?: number;
  exportId?: number;
  exporting?: boolean;
  paused: boolean;
  currentTime: number;
  duration: number;
  fps?: number;
  hasAudio?: boolean;
}

export const videoPanel = signal<VideoState | null>(null);

export function updateVideoPanel(patch: Partial<VideoState>) {
  videoPanel.update((p) => (p ? { ...p, ...patch } : p));
}

function announceClosed(state: VideoState | null) {
  if (state?.out) Nex.pluginEvent("video.panel_closed", {}, { out: state.out });
}

export async function openVideoPanel(args: any) {
  const plan: VideoPlan = {
    kind: args.kind === "video" ? "video" : args.kind === "blank" ? "blank" : "render",
    title: String(args.title ?? ""),
    name: args.name ? String(args.name) : undefined,
    source: String(args.source ?? ""),
    out: args.out ? String(args.out) : undefined,
    cwd: args.cwd ? String(args.cwd) : undefined,
    argv: Array.isArray(args.argv) ? args.argv.map(String) : undefined,
    exportArgv: Array.isArray(args.exportArgv) ? args.exportArgv.map(String) : undefined,
    env: args.env && typeof args.env === "object" ? (args.env as Record<string, string>) : undefined,
  };
  const native = plan.kind === "render" && platform.os === "macos";
  if (plan.kind === "render" && !native && !plan.argv) {
    showToast({
      kind: "error",
      title: "OpenCat was not found",
      body: "Set its path in Settings, Plugins, OpenCat Video, or put opencat on PATH.",
    });
    return;
  }
  const existing = videoPanel();
  const current = currentTab()?.id ?? null;
  if (existing && current != null && existing.tab === current) {
    announceClosed(existing);
    videoPanel.set({
      ...plan,
      tab: current,
      page: true,
      native,
      zone: existing.zone,
      share: existing.share,
      reloadAt: (existing.reloadAt ?? 0) + 1,
      status: plan.kind === "render" ? "rendering" : "ready",
      paused: false,
      currentTime: 0,
      duration: 0,
    });
    startPlanRender(plan, native);
    return;
  }
  if (existing) announceClosed(existing);
  const session = currentSession()?.id;
  if (session == null) return;
  const reply = (await Nex.request({ NewTab: { session, cwd: null, after: current, command: null } })) as { Tab?: [number, number] };
  const tabId = reply?.Tab?.[0];
  if (tabId == null) return;
  await renameTab(tabId, plan.name || plan.title || "OpenCat");
  videoPanel.set({
    ...plan,
    tab: tabId,
    page: true,
    opening: true,
    native,
    zone: existing?.zone ?? "Right",
    share: existing?.share ?? 0.42,
    reloadAt: 1,
    status: plan.kind === "render" ? "rendering" : "ready",
    paused: false,
    currentTime: 0,
    duration: 0,
  });
  startPlanRender(plan, native);
}

function startPlanRender(plan: VideoPlan, native: boolean) {
  if (plan.kind === "render" && plan.argv && !native) {
    const execId = startRender(plan);
    updateVideoPanel({ execId });
  }
}

export function closeVideoPanel() {
  const s = videoPanel();
  if (s == null) return;
  announceClosed(s);
  videoPanel.set(null);
}

export function closeVideoPage() {
  const s = videoPanel();
  if (s == null) return;
  const { page, tab } = s;
  closeVideoPanel();
  if (page && tab != null) void closeTab(tab);
}

function startRender(plan: VideoPlan): number {
  return Nex.execAsync(plan.argv, { cwd: plan.cwd ?? null, env: plan.env ?? {} });
}

const EXPORT_SCRIPT = [
  "set -u",
  'tmp=$(mktemp -d "$(dirname "$1")/nex-export.XXXXXX") || exit 1',
  'out="$tmp/video.mp4"',
  'trap \'rm -f "$out"; rmdir "$tmp" 2>/dev/null\' EXIT',
  'if [ -n "$3" ]; then',
  '  "$3" render "$2" "$out" || exit $?',
  "else",
  '  cp -f "$2" "$out" || exit $?',
  "fi",
  'mv -f "$out" "$1" || exit $?',
].join("\n");

export function handleExecEvent(e: any) {
  const id = Number(e?.id);
  const s = videoPanel();
  if (!s || (s.execId !== id && s.exportId !== id)) return;
  if (s.exportId === id) {
    updateVideoPanel({ exportId: undefined, exporting: false });
    const ok = !e.error && e.result?.ok === true;
    const detail = String(e.error || e.result?.stderr || "").trim();
    if (ok) showToast({ kind: "success", title: "The video was exported" });
    else showToast({ kind: "error", title: "The video did not export", body: detail || undefined });
    return;
  }
  const result = e.result;
  if (e.error || !result || result.ok !== true) {
    const detail = String(e.error || result?.stderr || result?.stdout || "").trim();
    updateVideoPanel({ status: "error", error: detail || "rendering failed", execId: undefined });
    return;
  }
  updateVideoPanel({ status: "ready", execId: undefined, currentTime: 0, duration: 0 });
}

export async function exportVideoPanel() {
  const s = videoPanel();
  if (!s || s.kind === "blank" || s.status !== "ready" || s.exporting || s.exportId != null) return;
  const bin = s.kind === "render" ? (s.exportArgv ? s.exportArgv[0] ?? "" : "") : "";
  if (s.kind === "render" && !bin) return;
  const fileName = s.kind === "render" ? (s.name ? s.name + ".mp4" : "video.mp4") : s.source.slice(s.source.lastIndexOf("/") + 1);
  updateVideoPanel({ exporting: true });
  const dst = await askSaveDestination(fileName);
  const cur = videoPanel();
  if (!cur || !cur.exporting) {
    if (cur) updateVideoPanel({ exporting: false });
    return;
  }
  if (!dst) {
    updateVideoPanel({ exporting: false });
    return;
  }
  updateVideoPanel({
    exportId: Nex.execAsync(["/bin/sh", "-c", EXPORT_SCRIPT, "sh", dst, s.source, bin], { cwd: s.cwd ?? null, env: s.env ?? {} }),
  });
}

async function askSaveDestination(fileName: string): Promise<string | null> {
  try {
    return await FileDialog.saveFile({ fileName, filters: [{ name: "Video", extensions: ["mp4"] }], title: "Export Video" });
  } catch {
    return null;
  }
}

export function refreshVideoPanel() {
  const s = videoPanel();
  if (!s || s.kind === "blank" || s.status === "rendering") return;
  if (s.native) {
    updateVideoPanel({ status: "rendering", error: undefined, currentTime: 0, duration: 0, reloadAt: (s.reloadAt ?? 0) + 1 });
    return;
  }
  if (s.kind === "render" && s.argv) {
    updateVideoPanel({ status: "rendering", error: undefined, execId: startRender(s), currentTime: 0, duration: 0 });
  } else {
    updateVideoPanel({ currentTime: 0 });
  }
}

export function videoSrc(state: VideoState): string | null {
  if (state.kind === "blank" || state.status !== "ready") return null;
  const path = state.kind === "render" ? state.out : state.source;
  return path ? "file://" + encodeURI(path) : null;
}
