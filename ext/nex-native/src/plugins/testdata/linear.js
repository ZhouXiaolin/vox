// From https://github.com/bedirhangull/rex-linear (MIT, Copyright (c) 2026 bedirhangull), as JS: a test fixture.
// Linear for Nex
//
// Pick one of your Linear issues from the command palette. The issue moves
// to In Progress and a window opens for it, named after it.
//
//   require("plugins.linear").setup({
//     dir: "~/code/app",
//     command: "git switch -c {branch} 2>/dev/null || git switch {branch}",
//   })

const M = {};

const SHELL = "com.superlogical.terminal.shell";
const API = "https://api.linear.app/graphql";

// What `setup` can change.
const config = {
  team: false,
  states: ["unstarted", "started"],
  limit: 50,
  start: true,
  dir: false,
  command: false,
  bind: false,
  key_command: false,
  on_pick: false,
};

function fail(message) {
  throw new Error("Linear: " + message);
}

function trim(text) {
  return String(text === undefined || text === null ? "" : text)
    .replace(/^\s+/, "")
    .replace(/\s+$/, "");
}

function firstLine(text) {
  return text.split("\n")[0];
}

// Talking to Linear

function findKey() {
  if (config.key_command) {
    let r;
    try {
      r = rex.exec(config.key_command, { timeout: 15 });
    } catch (e) {
      fail("key_command could not run: " + String(e));
    }
    const key = trim(r.stdout);
    if (!r.ok || key === "") {
      fail("key_command did not print a key. " + trim(r.stderr));
    }
    return key;
  }

  const key = trim(process.env.LINEAR_API_KEY);
  if (key !== "") return key;

  const r = rex.exec(["/usr/bin/security", "find-generic-password", "-s", "linear-api-key", "-w"], { timeout: 15 });
  if (r && r.ok && trim(r.stdout) !== "") return trim(r.stdout);

  fail("no API key found.");
}

const HOLD = 30;
let held, heldAt;

function apiKey() {
  if (held && Date.now() / 1000 - heldAt < HOLD) return held;
  held = undefined;

  const key = findKey();
  if (/[\x00-\x1f\x7f]/.test(key)) fail("the API key has a line break or a control character in it");

  held = key;
  heldAt = Date.now() / 1000;
  return key;
}

function request(query, variables) {
  const body = rex.json.encode({ query: query, variables: variables });

  const key = apiKey().replace(/[\\"]/g, "\\$&");
  let r;
  try {
    r = rex.exec(
      [
        "curl", "--silent", "--show-error", "--max-time", "20",
        "--config", "-",
        "--header", "Content-Type: application/json",
        "--data-binary", body,
        API,
      ],
      { stdin: 'header = "Authorization: ' + key + '"\n', timeout: 25 }
    );
  } catch (e) {
    fail("curl could not run: " + String(e));
  }
  if (!r.ok) fail("could not reach Linear. " + trim(r.stderr));

  const reply = rex.json.decode(r.stdout);
  if (!reply || typeof reply !== "object") fail("the answer from Linear was not JSON");

  const problem = reply.errors && reply.errors[0];
  if (problem) {
    const more = problem.extensions || {};
    if (more.code === "AUTHENTICATION_ERROR") {
      held = undefined;
      fail("the API key was not accepted");
    }
    fail(more.userPresentableMessage || problem.message || "the request failed");
  }
  if (!reply.data || typeof reply.data !== "object") fail("the answer from Linear had no data");
  return reply.data;
}

const ISSUE = "identifier title url branchName priorityLabel updatedAt state { name type } team { key }";

function issueFrom(node) {
  const state = node.state || {};
  return {
    id: node.identifier,
    title: trim((node.title || "").replace(/[\x00-\x1f\x7f]/g, " ")),
    url: node.url || "",
    branch: node.branchName || "",
    priority: node.priorityLabel || "",
    updated: (node.updatedAt || "").slice(0, 10),
    state: state.name || "",
    state_type: state.type || "",
    team: (node.team || {}).key || "",
  };
}

// Your assigned issues in the configured states, most recently updated first.
M.issues = function () {
  const filter = { state: { type: { in: config.states } } };
  if (config.team) filter.team = { key: { eq: config.team } };

  const data = request(
    "query($filter: IssueFilter, $first: Int) { viewer { assignedIssues(first: $first, orderBy: updatedAt, filter: $filter) { nodes { " +
      ISSUE + " } } } }",
    { filter: filter, first: config.limit }
  );

  const list = [];
  for (const node of (data.viewer.assignedIssues.nodes || [])) {
    list.push(issueFrom(node));
  }
  return list;
};

// One issue, by its identifier, such as "ENG-123".
M.issue = function (id) {
  const data = request("query($id: String!) { issue(id: $id) { " + ISSUE + " } }", { id: id });
  if (!data.issue) fail("there is no issue " + id);
  return issueFrom(data.issue);
};

const NOT_STARTED = { triage: true, backlog: true, unstarted: true };

// Moves an issue that has not been started to its team's first started state.
// Returns [name, moved].
M.start = function (id) {
  const data = request(
    'query($id: String!) { issue(id: $id) { id state { name type } team { states(filter: { type: { eq: "started" } }) { nodes { id name position } } } } }',
    { id: id }
  );
  const issue = data.issue;
  if (!issue) fail("there is no issue " + id);
  if (!NOT_STARTED[issue.state.type]) return [issue.state.name, false];

  let first;
  for (const state of (issue.team.states.nodes || [])) {
    if (!first || state.position < first.position) first = state;
  }
  if (!first) fail(id + " has no started state to move to");

  const moved = request(
    "mutation($id: String!, $state: String!) { issueUpdate(id: $id, input: { stateId: $state }) { success } }",
    { id: issue.id, state: first.id }
  );
  if (!(moved.issueUpdate && moved.issueUpdate.success)) {
    fail(id + " could not be moved to " + first.name);
  }
  return [first.name, true];
};

// A window for an issue

function expand(path) {
  if (path.slice(0, 1) === "~") return (process.env.HOME || "") + path.slice(1);
  return path;
}

function quote(text) {
  return "'" + String(text).replace(/'/g, "'\\''") + "'";
}

function commandFor(issue) {
  let command = config.command;
  if (typeof command === "function") {
    command = command(issue);
  } else if (typeof command === "string") {
    const values = { id: issue.id, title: issue.title, branch: issue.branch, url: issue.url };
    command = command.replace(/\{([A-Za-z]+)\}/g, function (all, name) {
      const value = values[name];
      return value !== undefined ? quote(value) : all;
    });
  }
  if (typeof command !== "string" || command === "") return undefined;
  return command.replace(/\n*$/, "") + "\n";
}

// Opens a window named after the issue, in `dir`, and runs `command` in it.
M.open = function (issue, ctx) {
  const options = { initial_input: commandFor(issue) };
  if (config.dir) options.cwd = expand(config.dir);

  return rex.session.new_window({
    session_id: ctx && ctx.session_id,
    window_label: issue.id,
    layout: rex.layout.block({ flavor: SHELL, options: options }),
  });
};

function browse(url) {
  if (!/^https:\/\//.test(url)) fail("that issue has no link");
  for (const opener of ["open", "xdg-open"]) {
    const r = rex.exec([opener, url], { timeout: 10 });
    if (r && r.ok) return;
  }
  fail("could not open " + url);
}

// The command palette

function secondLine(issue) {
  const parts = [issue.state];
  if (issue.priority !== "" && issue.priority !== "No priority") parts.push(issue.priority);
  if (issue.updated !== "") parts.push(issue.updated);
  return parts.join(" · ");
}

// Shows your issues and returns the ones chosen, or undefined if you backed out.
function choose(title, multiple) {
  const issues = M.issues();
  if (issues.length === 0) {
    fail("you have no issues to show" + (config.team ? " in " + config.team : ""));
  }

  const items = [];
  const byId = {};
  for (const issue of issues) {
    byId[issue.id] = issue;
    items.push({
      id: issue.id,
      title: issue.id + " · " + issue.title,
      subtitle: secondLine(issue),
      icon: "tag",
    });
  }

  let picked = rex.ui.pick({ title: title, items: items, multiple: multiple });
  if (picked === undefined || picked === null) return undefined;
  if (!Array.isArray(picked)) picked = [picked];

  const chosen = [];
  for (const id of picked) {
    if (byId[id]) chosen.push(byId[id]);
  }
  if (chosen.length === 0) return undefined;
  return chosen;
}

function defineActions() {
  rex.action({
    name: "linear_start",
    title: "Linear: Start an Issue",
    description: "Pick from your issues. Each one moves to In Progress and gets its own window.",
    category: "Linear",
    keywords: "linear issue ticket task",
    args: { id: "string?" },
    run: function (ctx, args) {
      let chosen;
      if (args.id) {
        chosen = [M.issue(args.id)];
      } else {
        chosen = choose("Start a Linear issue", true);
      }
      if (!chosen) return undefined;

      const started = [];
      for (const issue of chosen) {
        if (config.start) issue.state = M.start(issue.id)[0];
        if (config.on_pick) config.on_pick(issue, ctx);
        else M.open(issue, ctx);
        started.push(issue.id);
      }
      return { started: started };
    },
  });

  rex.action({
    name: "linear_open",
    title: "Linear: Open an Issue in the Browser",
    description: "Pick one of your issues and open it on linear.app.",
    category: "Linear",
    keywords: "linear issue ticket browser",
    args: { id: "string?" },
    run: function (ctx, args) {
      let issue;
      if (args.id) {
        issue = M.issue(args.id);
      } else {
        const list = choose("Open a Linear issue", false);
        issue = list && list[0];
      }
      if (!issue) return undefined;

      browse(issue.url);
      return { opened: issue.id };
    },
  });
}

M.setup = function (opts) {
  opts = opts || {};
  for (const name of Object.keys(opts)) {
    if (!(name in config)) {
      rex.log("warn", "linear: there is no option named " + String(name));
    } else {
      config[name] = opts[name];
    }
  }

  if (!Array.isArray(config.states) || config.states.length === 0) {
    throw new Error('linear: states must be a list such as { "unstarted", "started" }');
  }
  if (config.key_command && !Array.isArray(config.key_command)) {
    throw new Error('linear: key_command must be a list such as { "pass", "show", "linear" }');
  }

  defineActions();
  if (config.bind) rex.bind(config.bind, "linear_start");
};

module.exports = M;
