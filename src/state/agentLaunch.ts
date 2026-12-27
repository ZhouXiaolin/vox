import { signal } from "nsh";
import * as A from "../nex/actions";
import { canListAgents, currentSession, currentTab, focusedPaneId, paneInfo } from "../nex/client";
import type { AgentChoice } from "../nex/types";
import { settings } from "./settings";
import { openCreate } from "./ui";

export const agents = signal<AgentChoice[] | null>(null);

let asked = 0;

export async function refreshAgents() {
  const token = ++asked;
  agents.set(null);
  if (!canListAgents()) {
    agents.set([]);
    return;
  }
  const list = await A.listAgents();
  if (token === asked) agents.set(list ?? []);
}

export function startNewSession(name?: string) {
  if (!settings().chooseAgentOnNew) {
    void A.newSession(name);
    return;
  }
  void refreshAgents();
  openCreate({ kind: "newSession", name }, null);
}

export function startNewTab(opts: { session?: number; after?: number | null } = {}) {
  if (!settings().chooseAgentOnNew) {
    void A.newTab(opts);
    return;
  }
  const session = opts.session ?? currentSession()?.id;
  if (session == null) {
    startNewSession();
    return;
  }
  void refreshAgents();
  openCreate({ kind: "newTab", session, after: opts.after ?? currentTab()?.id ?? null }, paneInfo(focusedPaneId())?.cwd ?? null);
}
