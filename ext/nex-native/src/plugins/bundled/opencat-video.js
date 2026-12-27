const DEV_OPENCAT = "@OPENCAT_DEV@";
const VIDEO = /\.(mp4|mov|m4v|webm|mkv|avi)$/i;
const renderDirs = {};

function join(cwd, p) {
  if (/^~\//.test(p)) return ((process.env && process.env.HOME) || "") + p.slice(1);
  if (p.charAt(0) === "/") return p;
  return cwd ? cwd.replace(/\/+$/, "") + "/" + p : p;
}

function parent(p) {
  const i = p.lastIndexOf("/");
  return i < 0 ? "" : i === 0 ? "/" : p.slice(0, i);
}

function baseName(p) {
  const i = p.lastIndexOf("/");
  return i < 0 ? p : p.slice(i + 1);
}

function tempDir() {
  const dir = "/tmp/nex-video-" + Date.now() + "-" + Math.floor(Math.random() * 1000000);
  nex.fs.mkdir(dir);
  return dir;
}

function exportName(p) {
  const folder = baseName(parent(p) || ".");
  return folder && folder !== "." ? folder : "video";
}

function findOpencat(options, cwd) {
  if (findOpencat.found) return findOpencat.found;
  const candidates = [];
  if (options.opencatPath) candidates.push(join(cwd, options.opencatPath));
  const env = process.env || {};
  if (env.OPENCAT_PATH) candidates.push(env.OPENCAT_PATH);
  if (env.NEX_OPENCAT) candidates.push(env.NEX_OPENCAT);
  for (const dir of (env.PATH || "").split(":")) {
    if (dir) candidates.push(dir + "/opencat");
  }
  if (DEV_OPENCAT) candidates.push(DEV_OPENCAT);
  for (const c of candidates) {
    if (c && nex.fs.exists(c)) return (findOpencat.found = c);
  }
  return null;
}

function renderEnv(bin) {
  const env = { OC_GPU_PIPELINE: "1", OC_ANGLE_GPU: "1" };
  const dir = parent(bin) + "/../../tools/angle-mac";
  if (bin.charAt(0) === "/" && nex.fs.isDir(dir) && nex.fs.exists(dir + "/libEGL.dylib")) {
    env.OC_ANGLE_DIR = dir;
  }
  return env;
}

function setup(options) {
  nex.action({
    name: "opencat_video",
    title: "OpenCat: Video Preview",
    category: "OpenCat",
    description: "Opens an OpenCat HTML composition in a preview panel with a timeline; on macOS it renders live with Metal.",
    keywords: "opencat video render preview timeline metal",
    args: { source: "string?" },
    run(ctx, args) {
      const cwd = ctx.cwd || "";
      const windowId = ctx.windowId;
      if (!args || !args.source) {
        nex.client.queue("nex.video", { op: "open", window_id: windowId, kind: "blank", title: "OpenCat" });
        return null;
      }
      let wanted = join(cwd, String(args.source));
      if (nex.fs.isDir(wanted)) {
        const index = wanted.replace(/\/+$/, "") + "/index.html";
        if (!nex.fs.exists(index)) throw new Error(wanted + " is not a HyperFrames project: there is no index.html in it");
        wanted = index;
      }
      if (VIDEO.test(wanted)) {
        if (!nex.fs.exists(wanted)) throw new Error("There is no video at " + wanted);
        nex.client.queue("nex.video", { op: "open", window_id: windowId, kind: "video", title: baseName(wanted), source: wanted });
        return null;
      }
      if (!nex.fs.exists(wanted)) {
        throw new Error("There is no HTML at " + wanted);
      }
      const bin = findOpencat(options || {}, cwd);
      const plan = {
        op: "open",
        window_id: windowId,
        kind: "render",
        title: baseName(wanted),
        name: exportName(wanted),
        source: wanted,
      };
      if (bin) {
        const outDir = tempDir();
        const out = outDir + "/video.mp4";
        renderDirs[out] = outDir;
        plan.out = out;
        plan.cwd = parent(wanted) || ".";
        plan.argv = [bin, "render", wanted, out, "--scale", "0.5"];
        plan.exportArgv = [bin, "render", wanted];
        plan.env = renderEnv(bin);
      }
      nex.client.queue("nex.video", plan);
      return null;
    },
  });

  nex.on("video.panel_closed", function (ctx, data) {
    if (!data || !data.out) return;
    const dir = renderDirs[data.out];
    if (!dir) return;
    delete renderDirs[data.out];
    if (dir.indexOf("/tmp/nex-video-") !== 0) return;
    try {
      nex.fs.remove(dir + "/video.mp4");
      nex.fs.remove(dir);
    } catch (e) {}
  });
}

module.exports = { setup: setup };
