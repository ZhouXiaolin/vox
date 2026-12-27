import { signal } from "nsh";
import { Nex, Preview } from "nex-native";
import { currentTab } from "../nex/client";
import { tabPanes } from "../nex/types";
import { terminalTheme } from "./appearance";

export interface PreviewBlock {
  key: string;
  kind: "math" | "mermaid";
  display: boolean;
  source: string;
  uri?: string;
  width?: number;
  height?: number;
  rowStart: number;
  rowEnd: number;
  col: number;
}

export interface PanePreview {
  cols: number;
  rows: number;
  cellW: number;
  cellH: number;
  padX: number;
  padY: number;
  blocks: PreviewBlock[];
}

interface BlockJson {
  kind: string;
  source: string;
  display: boolean;
  key: string;
  rowStart: number;
  rowEnd: number;
  col: number;
}

interface PreviewJson {
  cols: number;
  rows: number;
  cellW: number;
  cellH: number;
  padX: number;
  padY: number;
  blocks: BlockJson[];
}

export const mathPreviews = signal<Record<number, PanePreview>>({});

const INTERVAL = 300;
const CACHE_LIMIT = 200;
const FAIL_SKIP_MS = 30000;

let started = false;
const cache = new Map<string, string>();
const cacheOrder: string[] = [];
const inflight = new Set<string>();
const failedUntil = new Map<string, number>();

function darkGround(c: string): boolean {
  const m = /^#([0-9a-f]{6})/i.exec(c.trim());
  if (!m) return true;
  const v = parseInt(m[1], 16);
  const [r, g, b] = [(v >> 16) & 255, (v >> 8) & 255, v & 255];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b < 128;
}

function themeGround(): { dark: boolean; background: string } {
  const raw = String(terminalTheme().background ?? "").trim();
  const dark = darkGround(raw);
  const background = /^#[0-9a-f]{6}$/i.test(raw) ? raw.toLowerCase() : dark ? "#0c0e11" : "#f6f7f9";
  return { dark, background };
}

function cacheKeyOf(block: PreviewBlock, dark: boolean, background: string): string {
  return `${block.key}:${dark}:${background}:${block.display}`;
}

function cacheSet(key: string, uri: string) {
  cache.set(key, uri);
  cacheOrder.push(key);
  while (cacheOrder.length > CACHE_LIMIT) {
    const oldest = cacheOrder.shift()!;
    if (oldest !== key) cache.delete(oldest);
  }
}

function sameBlock(a: PreviewBlock, b: PreviewBlock): boolean {
  return (
    a.key === b.key &&
    a.kind === b.kind &&
    a.display === b.display &&
    a.uri === b.uri &&
    a.width === b.width &&
    a.height === b.height &&
    a.rowStart === b.rowStart &&
    a.rowEnd === b.rowEnd &&
    a.col === b.col
  );
}

function samePreview(a: PanePreview | undefined, b: PanePreview): boolean {
  if (!a) return false;
  return (
    a.cols === b.cols &&
    a.rows === b.rows &&
    a.cellW === b.cellW &&
    a.cellH === b.cellH &&
    a.padX === b.padX &&
    a.padY === b.padY &&
    a.blocks.length === b.blocks.length &&
    a.blocks.every((x, i) => sameBlock(x, b.blocks[i]))
  );
}

function patch(pane: number, key: string, fields: Partial<PreviewBlock>) {
  mathPreviews.update((all) => {
    const p = all[pane];
    if (!p) return all;
    const i = p.blocks.findIndex((b) => b.key === key);
    if (i < 0) return all;
    const blocks = p.blocks.slice();
    blocks[i] = { ...blocks[i], ...fields };
    return { ...all, [pane]: { ...p, blocks } };
  });
}

export function setPreviewImageSize(pane: number, key: string, width: number, height: number) {
  patch(pane, key, { width, height });
}

function startRender(pane: number, block: PreviewBlock, dark: boolean, background: string) {
  const ck = cacheKeyOf(block, dark, background);
  const hit = cache.get(ck);
  if (hit !== undefined) {
    patch(pane, block.key, { uri: hit });
    return;
  }
  const until = failedUntil.get(ck);
  if (until !== undefined && until > Date.now()) return;
  if (inflight.has(ck)) return;
  inflight.add(ck);
  const request =
    block.kind === "math" ? Preview.renderMath(block.source, dark, block.display) : Preview.renderDiagram(block.source, dark, background);
  request.then(
    (uri) => {
      inflight.delete(ck);
      failedUntil.delete(ck);
      cacheSet(ck, uri);
      patch(pane, block.key, { uri });
    },
    () => {
      inflight.delete(ck);
      failedUntil.set(ck, Date.now() + FAIL_SKIP_MS);
    },
  );
}

function poll() {
  const tab = currentTab();
  const ids = tab ? tabPanes(tab) : [];
  const { dark, background } = themeGround();
  const current = mathPreviews();
  const next: Record<number, PanePreview> = {};
  for (const id of ids) {
    const data = Nex.panePreview(id) as PreviewJson | null;
    if (!data) continue;
    const prevBlocks = current[id]?.blocks ?? [];
    const blocks: PreviewBlock[] = (data.blocks ?? []).map((b) => {
      const block: PreviewBlock = {
        key: b.key,
        kind: b.kind === "mermaid" ? "mermaid" : "math",
        display: !!b.display,
        source: b.source,
        rowStart: b.rowStart,
        rowEnd: b.rowEnd,
        col: b.col,
      };
      const prev = prevBlocks.find((x) => x.key === block.key);
      if (prev?.width !== undefined) block.width = prev.width;
      if (prev?.height !== undefined) block.height = prev.height;
      const uri = cache.get(cacheKeyOf(block, dark, background));
      if (uri !== undefined) block.uri = uri;
      return block;
    });
    next[id] = {
      cols: data.cols,
      rows: data.rows,
      cellW: data.cellW,
      cellH: data.cellH,
      padX: data.padX,
      padY: data.padY,
      blocks,
    };
    for (const b of blocks) if (!b.uri) startRender(id, b, dark, background);
  }
  let changed = Object.keys(current).length !== Object.keys(next).length;
  if (!changed) {
    for (const key of Object.keys(next)) {
      if (!samePreview(current[Number(key)], next[Number(key)])) {
        changed = true;
        break;
      }
    }
  }
  if (changed) mathPreviews.set(next);
}

export function startMathPreview() {
  if (started) return;
  started = true;
  setInterval(poll, INTERVAL);
}