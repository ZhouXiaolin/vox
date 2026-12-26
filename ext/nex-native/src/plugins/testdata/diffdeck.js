// From https://github.com/sab1tm/rex-diffdeck (MIT, Copyright (c) 2026 Sabit Murzaliev), as JS: a test fixture.
// DiffDeck for Nex
// Adds a "Toggle DiffDeck" action: a pane on the right that shows the
// uncommitted Git changes of the folder the current terminal is in.
//
//   require("plugins.diffdeck").setup({ key: "alt+cmd+g" })
//
// Options:
//   key    bind the action to this key (default: no key)
//   ratio  share of the width the current pane keeps (default: 0.6)

const M = {};

const SHELL = "com.superlogical.terminal.shell";
const LABEL = "diffdeck";
const INSTALL = {
  brew: "brew install --cask sab1tm/tap/diffdeck",
  script: "curl -fsSL https://raw.githubusercontent.com/sab1tm/diffdeck/main/install.sh | sh",
};

const options = { ratio: 0.6 };

// Runs a command in the person's login shell, so PATH matches their terminal.
function loginShell(command) {
  const shell = process.env.SHELL || "/bin/sh";
  return [shell, "-lc", command];
}

// Reports which of diffdeck and brew the login shell can find.
function installed() {
  const r = rex.exec(
    loginShell("command -v diffdeck >/dev/null && echo diffdeck; command -v brew >/dev/null && echo brew"),
    { timeout: 10 }
  );
  const found = {};
  const text = (r && r.stdout) || "";
  for (const name of text.split(/\s+/)) {
    if (name) found[name] = true;
  }
  return found;
}

// Turns a file:// URL reported through OSC 7 into a plain path.
function fromUrl(url) {
  const path = url.replace(/^file:\/\/[^/]*/, "");
  return path.replace(/%([0-9a-fA-F]{2})/g, function (_, hex) {
    return String.fromCharCode(parseInt(hex, 16));
  });
}

// Returns the directory of the program running in the block, if known.
function directory(session_id, block_id) {
  let processErr, pwdErr;
  try {
    const proc = rex.call("block.method", { session_id: session_id, block_id: block_id, method: "process" });
    if (proc && proc.foreground && proc.foreground.cwd) return proc.foreground.cwd;
  } catch (e) {
    processErr = e;
  }
  try {
    const reported = rex.call("block.method", { session_id: session_id, block_id: block_id, method: "pwd" });
    if (reported && reported.pwd) return fromUrl(reported.pwd);
  } catch (e) {
    pwdErr = e;
  }
  if (processErr && pwdErr) {
    throw new Error("Could not find the pane's directory: " + String(processErr) + "; " + String(pwdErr));
  }
  return undefined;
}

// Returns the DiffDeck pane in the same window as block_id, if there is one.
function findPane(block_id) {
  const list = rex.session.list_blocks({});
  let window;
  for (const b of list.blocks || []) {
    if (b.block_id === block_id) window = b.window_id;
  }
  for (const b of list.blocks || []) {
    if (b.label === LABEL && b.window_id === window) return b.block_id;
  }
  return undefined;
}

// Asks how to install DiffDeck. Returns the shell command, or undefined if cancelled.
function askInstall(found) {
  const items = [];
  if (found.brew) {
    items.push({ id: "brew", title: "Install with Homebrew", subtitle: INSTALL.brew });
  }
  items.push({ id: "script", title: "Install with the install script", subtitle: INSTALL.script });
  const choice = rex.ui.pick({ title: "DiffDeck is not installed", items: items });
  if (choice === undefined || choice === null) return undefined;
  return INSTALL[choice];
}

M.toggle = function (block_id, session_id) {
  const open = findPane(block_id);
  if (open !== undefined) {
    rex.call("block.close", { session_id: session_id, block_id: open });
    return { closed: open };
  }

  let command = ["diffdeck"];
  const found = installed();
  if (!found.diffdeck) {
    const install = askInstall(found);
    if (install === undefined) return undefined;
    command = loginShell(install + " && exec diffdeck");
  }

  const pane = rex.session.new_split({
    anchor_id: block_id,
    direction: "horizontal",
    side: "after",
    ratio: options.ratio,
    focus: true,
    layout: rex.layout.block({
      flavor: SHELL,
      label: LABEL,
      options: { command: command, cwd: directory(session_id, block_id) },
    }),
  });
  return { opened: pane.block_ids[0] };
};

M.setup = function (opts) {
  opts = opts || {};
  if (opts.ratio) options.ratio = opts.ratio;

  rex.action({
    name: "diffdeck_toggle",
    title: "Toggle DiffDeck",
    description: "Show the uncommitted Git changes of this folder in a pane on the right.",
    keywords: "git diff changes review",
    run: function (ctx) {
      return M.toggle(ctx.block_id, ctx.session_id);
    },
  });

  if (opts.key) rex.bind(opts.key, "diffdeck_toggle");
  return M;
};

module.exports = M;
