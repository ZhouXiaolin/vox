// From https://github.com/galihhhp/diffnote/blob/main/rex/diffnote.lua (MIT), as JS: a test fixture.
const M = {};

const TERMINAL = "com.superlogical.terminal";
const LABEL = "diffnote";

M.config = {
  key: undefined,
  command: "diffnote",
  ratio: 0.4,
  float: true,
  bounds: [0, 0, 1, 1],
};

function foreground(session_id, block_id) {
  let fg = {};
  try {
    const proc = rex.call("block.method", { session_id: session_id, block_id: block_id, method: "process" });
    if (proc && typeof proc === "object" && proc.foreground) fg = proc.foreground;
  } catch (e) {
    // no process: try pwd
  }
  if (typeof fg === "object" && !fg.cwd) {
    try {
      const res = rex.call("block.method", { session_id: session_id, block_id: block_id, method: "pwd" });
      if (res && typeof res === "object" && typeof res.pwd === "string" && res.pwd !== "") {
        fg.cwd = res.pwd.replace(/^file:\/\/[^/]*/, "");
      }
    } catch (e) {
      // no pwd either
    }
  }
  return fg;
}

function execStdout(args) {
  const r = rex.exec(args);
  if (r && typeof r === "object") {
    if (r.ok && typeof r.stdout === "string") return r.stdout;
    return undefined;
  }
  return undefined;
}

function repoRoot(cwd) {
  if (!cwd) return undefined;
  const out = execStdout(["git", "-C", cwd, "rev-parse", "--show-toplevel"]);
  if (out === undefined) return undefined;
  const root = out.split("\n")[0];
  if (root && root !== "") return root;
  return undefined;
}

function blocksOf(session_id) {
  try {
    const res = rex.call("session.list_blocks", { session_id: session_id });
    if (res && typeof res === "object" && Array.isArray(res.blocks)) return res.blocks;
  } catch (e) {
    // no blocks
  }
  return [];
}

function layersOf(session_id) {
  const map = {};
  let view;
  try {
    view = rex.call("session.view", { session_id: session_id });
  } catch (e) {
    return map;
  }
  if (!view || typeof view !== "object") return map;
  for (const window of view.windows || []) {
    for (const layer of window.layers || []) {
      for (const b of layer.blocks || []) {
        if (b.block_id !== undefined) map[b.block_id] = layer;
      }
    }
  }
  return map;
}

function visible(layer) {
  if (!layer) return false;
  return layer.kind !== "floating" || layer.state !== "minimized";
}

function isDiffnote(b) {
  return (b.label || "").slice(0, LABEL.length) === LABEL;
}

function openNew(session_id, anchor, window_id, cwd, label, paired) {
  const command = [M.config.command, "--repo", cwd];
  if (paired !== undefined) {
    command.push("--session", session_id, "--block", paired);
  }
  const layout = {
    block: {
      flavor: TERMINAL + ".shell",
      label: label,
      options: { command: command, cwd: cwd },
    },
  };
  if (M.config.float) {
    return rex.call("session.new_layer", {
      session_id: session_id,
      window_id: window_id,
      bounds: M.config.bounds,
      focus: true,
      layout: layout,
    });
  }
  return rex.call("session.new_split", {
    session_id: session_id,
    anchor_id: anchor,
    direction: "horizontal",
    side: "after",
    ratio: M.config.ratio,
    focus: true,
    layout: layout,
  });
}

function hide(session_id, b, layers) {
  const layer = layers[b.block_id];
  if (layer && layer.kind === "floating") {
    return rex.call("session.set_layer_state", {
      session_id: session_id,
      layer_id: layer.layer_id,
      state: "minimized",
    });
  }
  return rex.call("session.detach_block", { session_id: session_id, block_id: b.block_id });
}

function show(session_id, b, anchor, layers) {
  const layer = layers[b.block_id];
  if (layer && layer.kind === "floating") {
    return rex.call("session.set_layer_state", {
      session_id: session_id,
      layer_id: layer.layer_id,
      state: "normal",
      focus: true,
    });
  }
  const res = rex.call("session.move_block", {
    session_id: session_id,
    block_id: b.block_id,
    anchor_block_id: anchor,
    direction: "horizontal",
    side: "after",
    ratio: M.config.ratio,
  });
  rex.call("session.focus_block", { session_id: session_id, block_id: b.block_id });
  return res;
}

M.toggle = function (ctx) {
  const session_id = ctx.session_id || rex.session_id || process.env.REX_SESSION;
  const block_id = ctx.block_id || rex.block_id || process.env.REX_BLOCK;
  if (session_id === undefined) return undefined;
  const blocks = blocksOf(session_id);
  const layers = layersOf(session_id);
  let focused;
  for (const b of blocks) {
    if (b.block_id === block_id) focused = b;
  }
  if (focused && isDiffnote(focused)) return hide(session_id, focused, layers);
  const fg = foreground(session_id, block_id);
  let cwd = fg.cwd || "";
  if (cwd === "") cwd = process.env.HOME || ".";
  const repo = repoRoot(cwd) || cwd;
  const label = LABEL + ":" + String(block_id);
  for (const b of blocks) {
    if (b.label === label) {
      if (visible(layers[b.block_id])) return hide(session_id, b, layers);
      return show(session_id, b, block_id, layers);
    }
  }
  return openNew(session_id, block_id, focused && focused.window_id, repo, label, block_id);
};

M.open = M.toggle;

M.setup = function (opts) {
  opts = opts || {};
  for (const k of Object.keys(opts)) M.config[k] = opts[k];
  if (M.config.command === "diffnote" || M.config.command === "") {
    let out;
    try {
      out = execStdout(["/bin/zsh", "-lic", "command -v diffnote"]);
    } catch (e) {
      out = undefined;
    }
    const resolved = out && out.split("\n")[0];
    if (resolved) {
      M.config.command = resolved;
    } else {
      M.config.command = (process.env.HOME || "") + "/.local/bin/diffnote";
    }
  }
  rex.action({
    name: "diffnote_open",
    title: "Show or hide diffnote",
    run: function (ctx) {
      return M.toggle(ctx || {});
    },
  });
  if (M.config.key) {
    rex.bind(M.config.key, function (ctx) {
      M.toggle(ctx || {});
      return true;
    });
  }
};

module.exports = M;
