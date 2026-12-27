import { cleanup, computed, effect, keymap, signal, untracked, View, type InputRef } from "nsh";
import { FileDialog } from "nsh/desktop";
import { homedir } from "os";
import * as A from "../nex/actions";
import { canListAgents, focusedPaneId, paneInfo, status } from "../nex/client";
import { agents } from "../state/agentLaunch";
import { closeOverlay, dialogsOpen, overlay } from "../state/ui";
import { Button, color, EmptyRow, glassOn, IconButton, Keycap, PanelFrame, PanelHeader, PanelRow, PanelSearch, translucent } from "../ui";

interface Harness {
  key: string;
  label: string;
  detail?: string;
  command: string[] | null;
}

function homeDir(): string {
  try {
    return homedir();
  } catch {
    return "";
  }
}

function expand(p: string): string {
  if (p.startsWith("~")) {
    let home = "";
    try {
      home = homedir().replace(/\\/g, "/");
    } catch {}
    return home + p.slice(1);
  }
  return p;
}

function defaultDir(cwd: string | null): string {
  const dir = cwd ?? paneInfo(focusedPaneId())?.cwd ?? "";
  return dir || homeDir();
}

export function CreateDialog() {
  dialogsOpen.update((n) => n + 1);
  cleanup(() => dialogsOpen.update((n) => n - 1));

  const state = computed(() => {
    const o = overlay();
    return o?.kind === "create" ? o : null;
  });
  const path = signal(defaultDir(state()?.cwd ?? null));
  const selected = signal(0);
  const fieldFocused = signal(true);
  let field: InputRef | undefined;

  effect(() => {
    const o = state();
    if (!o) return;
    untracked(() => {
      path.set(defaultDir(o.cwd));
      selected.set(0);
    });
  });

  const harnesses = computed<Harness[]>(() => {
    const list = agents();
    if (list == null) return [];
    const out: Harness[] = list.map((a) => ({ key: `agent-${a.id}`, label: a.name, command: a.command }));
    const oldServer = status().server != null && !canListAgents();
    out.push(
      list.length === 0
        ? {
            key: "plain",
            label: "Plain Terminal",
            detail: oldServer
              ? "The server is older than this app. Run nexd --stop, then open Nex again."
              : "No coding agents found on this server",
            command: null,
          }
        : { key: "plain", label: "Plain Terminal", command: null },
    );
    return out;
  });

  const move = (d: number) => {
    const n = harnesses().length;
    if (n === 0) return;
    selected.set((selected() + d + n) % n);
  };

  function confirm() {
    const o = state();
    const row = harnesses()[selected()];
    if (!o || !row) return;
    let dir = path().trim();
    if (!dir) dir = defaultDir(o.cwd);
    const cwd = expand(dir) || null;
    closeOverlay();
    if (o.target.kind === "newSession") void A.newSession(o.target.name, cwd, row.command);
    else void A.newTab({ session: o.target.session, after: o.target.after, cwd, command: row.command });
  }

  let running = false;
  const confirmNow = () => {
    if (running) return;
    running = true;
    queueMicrotask(() => (running = false));
    confirm();
  };

  async function browse() {
    const raw = expand(path().trim());
    const directory = raw.startsWith("/") || /^[A-Za-z]:[\\/]/.test(raw) ? raw : null;
    try {
      const picked = await FileDialog.openFolder({ title: "Choose a folder", directory });
      if (picked) {
        path.set(picked);
        field?.focus();
      }
    } catch {}
  }

  cleanup(
    keymap.bind(
      {
        escape: closeOverlay,
        enter: confirmNow,
      },
      { when: "always", repeat: true, overFocused: true },
    ),
  );
  effect(() => {
    if (fieldFocused()) return;
    cleanup(keymap.bind({ left: () => move(-1), right: () => move(1) }, { when: "always", repeat: true, overFocused: true }));
  });

  const actionLabel = computed(() => (state()?.target.kind === "newTab" ? "New Tab" : "New Session"));

  return (
    <View
      class={`absolute inset-0 items-center justify-center ${glassOn() ? "" : "bg-scrim"}`}
      style={glassOn() ? { backgroundColor: translucent(color("scrim"), 0.35) } : undefined}
      onPress={closeOverlay}
      testID="create-dialog-backdrop"
    >
      <PanelFrame width={380} elevation="dialog" testID="create-dialog">
        <View onPress={() => {}}>
          <PanelSearch
            testID="create-dialog-dir"
            placeholder="Directory"
            icon="folder"
            value={path()}
            onChange={(v) => path.set(v)}
            onSubmit={confirmNow}
            ref={(r) => (field = r)}
            onFocus={() => fieldFocused.set(true)}
            onBlur={() => fieldFocused.set(false)}
            trailing={
              <IconButton icon="folder" label="Choose a folder…" variant="plain" testID="create-dialog-browse" onPress={() => void browse()} />
            }
          />
          <PanelHeader title="Agent" />
          {agents() == null ? (
            <EmptyRow text="Looking for agents…" />
          ) : (
            <Each of={harnesses()} key={(h) => h.key}>
              {(h, i) => (
                <PanelRow
                  testID={`create-dialog-harness-${h().key}`}
                  label={h().label}
                  detail={h().detail}
                  icon="terminal"
                  selected={i() === selected()}
                  onPress={() => selected.set(i())}
                />
              )}
            </Each>
          )}
          <View class="-mx-1.5 -mb-1.5 mt-1.5 px-3 py-2.5 flex-row justify-end items-center gap-2 border-t border-panel-separator bg-dialog-footer">
            <Button label="Cancel" variant="quiet" size="dialog" testID="create-dialog-cancel" onPress={closeOverlay} trailing={<Keycap label="Esc" muted />} />
            <Button label={actionLabel()} variant="primary" size="dialog" testID="create-dialog-create" onPress={confirmNow} />
          </View>
        </View>
      </PanelFrame>
    </View>
  );
}