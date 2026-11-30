// Reads and changes the mcpServers entries of one Claude profile folder.
// Every write backs up the file first and edits only the text of the one entry being changed
// (jsonc-parser text edits), so Claude's other settings and their formatting stay exactly as they were.
import fs from "node:fs";
import path from "node:path";
import { modify, applyEdits, format, parseTree, findNodeAtLocation } from "jsonc-parser";

export const CONFIG_FILE = "claude_desktop_config.json";

export class ConfigError extends Error {
  constructor(code, message) {
    super(message || code);
    this.code = code;
  }
}

function samePath(a, b) {
  if (typeof a !== "string" || typeof b !== "string") return false;
  const norm = (p) => path.resolve(p).replace(/\\/g, "/");
  return process.platform === "win32" ? norm(a).toLowerCase() === norm(b).toLowerCase() : norm(a) === norm(b);
}

export function isBridgeEntry(entry, exe) {
  return Boolean(entry && samePath(entry.command, exe) && Array.isArray(entry.args) && entry.args[0] === "bridge"
    && typeof entry.args[1] === "string");
}

const MAX_BACKUPS = 10;

function load(dir) {
  let file = path.join(dir, CONFIG_FILE);
  if (!fs.existsSync(file)) return { file, raw: null, config: {}, indent: 2, newline: true, bom: false };
  file = fs.realpathSync(file); // a symlinked config stays a symlink; its target is edited
  let raw = fs.readFileSync(file, "utf8");
  const bom = raw.charCodeAt(0) === 0xfeff; // Windows Notepad adds one
  if (bom) raw = raw.slice(1);
  let config;
  try {
    config = raw.trim() ? JSON.parse(raw) : {};
  } catch {
    throw new ConfigError("invalid_json");
  }
  if (!config || typeof config !== "object" || Array.isArray(config)) throw new ConfigError("invalid_json");
  const m = /^([ \t]+)"/m.exec(raw);
  const indent = m ? (m[1].includes("\t") ? "\t" : m[1].length) : 2;
  return { file, raw, config, indent, newline: raw.length === 0 || raw.endsWith("\n"), bom };
}

function stamp() {
  const d = new Date();
  const p = (n, w = 2) => String(n).padStart(w, "0");
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}-${p(d.getMilliseconds(), 3)}`;
}

// Inserts, replaces or removes one property without reformatting its neighbours, then formats
// only the inserted property and the whitespace around it.
function edit(state, jsonPath, value, insertionIndex) {
  let text = state.raw && state.raw.trim() ? state.raw : "{}\n";
  const formattingOptions = {
    insertSpaces: state.indent !== "\t",
    tabSize: typeof state.indent === "number" ? state.indent : 2,
    eol: /\r\n/.test(text) ? "\r\n" : "\n",
  };
  const opts = insertionIndex === undefined ? {} : { getInsertionIndex: () => insertionIndex };
  text = applyEdits(text, modify(text, jsonPath, value, opts));
  if (value !== undefined) {
    const node = findNodeAtLocation(parseTree(text), jsonPath);
    const prop = node && node.parent;
    if (prop && prop.type === "property" && prop.parent) {
      const siblings = prop.parent.children;
      const i = siblings.indexOf(prop);
      const start = i > 0 ? siblings[i - 1].offset + siblings[i - 1].length : prop.parent.offset + 1;
      const end = i < siblings.length - 1 ? siblings[i + 1].offset : prop.parent.offset + prop.parent.length - 1;
      text = applyEdits(text, format(text, { offset: start, length: end - start }, formattingOptions));
    }
  }
  state.raw = text;
}

function save(dir, state, original) {
  JSON.parse(state.raw); // never write something that is not valid JSON
  let mode = 0o644;
  if (original !== null) {
    mode = fs.statSync(state.file).mode & 0o777;
    let backup = path.join(dir, `claude_desktop_config.backup-${stamp()}.json`);
    for (let k = 2; fs.existsSync(backup); k++) backup = path.join(dir, `claude_desktop_config.backup-${stamp()}-${k}.json`);
    fs.copyFileSync(state.file, backup);
    pruneBackups(dir);
  } else {
    fs.mkdirSync(dir, { recursive: true });
  }
  const body = state.raw.endsWith("\n") || !state.newline ? state.raw : state.raw + "\n";
  const tmp = `${state.file}.tmp-${process.pid}`;
  fs.writeFileSync(tmp, (state.bom ? "\ufeff" : "") + body, { encoding: "utf8", mode });
  fs.chmodSync(tmp, mode); // keep a private (600) config private
  fs.renameSync(tmp, state.file);
}

// Keeps the newest backups this tool made; older ones are removed.
function pruneBackups(dir) {
  const ours = fs.readdirSync(dir).filter((n) => /^claude_desktop_config\.backup-\d{8}-\d{6}(-\d{3})?(-\d+)?\.json$/.test(n)).sort();
  for (const n of ours.slice(0, Math.max(0, ours.length - MAX_BACKUPS))) fs.rmSync(path.join(dir, n), { force: true });
}

function servers(config) {
  const s = config.mcpServers;
  return s && typeof s === "object" && !Array.isArray(s) ? s : {};
}

export function validUrl(url) {
  if (typeof url !== "string" || !/^https:\/\//.test(url) || /\s/.test(url)) return false;
  try {
    const u = new URL(url);
    return u.protocol === "https:" && u.hostname.includes(".");
  } catch {
    return false;
  }
}

export function nameFromUrl(url) {
  try {
    const labels = new URL(url).hostname.split(".").filter(Boolean);
    // mcp.example.com and api.example.com say nothing about the service; use the next label.
    while (labels.length > 2 && ["www", "mcp", "api"].includes(labels[0])) labels.shift();
    if (labels.length === 2 && labels[0] === "www") labels.shift();
    return labels[0] || "";
  } catch {
    return "";
  }
}

function uniqueName(base, taken) {
  const root = base || "mcp";
  let name = root;
  for (let k = 2; taken.has(name); k++) name = `${root}-${k}`;
  return name;
}

export function readProfile(dir, exe) {
  const { config } = load(dir);
  const entries = Object.entries(servers(config)).map(([name, e]) =>
    isBridgeEntry(e, exe) ? { name, type: "url", source: e.args[1] } : { name, type: "local" });
  return { entries, extensions: readExtensions(dir) };
}

export function readExtensions(dir) {
  const registry = path.join(dir, "extensions-installations.json");
  try {
    const data = JSON.parse(fs.readFileSync(registry, "utf8"));
    if (data && data.extensions && typeof data.extensions === "object") {
      return Object.entries(data.extensions).map(([id, x]) =>
        (x && x.manifest && (x.manifest.display_name || x.manifest.name)) || id);
    }
  } catch {
    // no registry or unreadable: fall back to the folder names
  }
  try {
    return fs.readdirSync(path.join(dir, "Claude Extensions"), { withFileTypes: true })
      .filter((d) => d.isDirectory()).map((d) => d.name);
  } catch {
    return [];
  }
}

function bridge(exe, url) {
  return { command: exe, args: ["bridge", url] };
}

export function addEntry(dir, { name, url }, exe) {
  const state = load(dir);
  url = String(url || "").trim();
  if (!validUrl(url)) throw new ConfigError("invalid_url");
  const current = servers(state.config);
  const taken = new Set(Object.keys(current));
  let finalName = String(name || "").trim();
  if (!finalName) finalName = uniqueName(nameFromUrl(url), taken);
  else if (taken.has(finalName)) throw new ConfigError("duplicate_name");
  const original = state.raw;
  const hasObject = state.config.mcpServers && typeof state.config.mcpServers === "object" && !Array.isArray(state.config.mcpServers);
  if (hasObject) edit(state, ["mcpServers", finalName], bridge(exe, url));
  else edit(state, ["mcpServers"], { [finalName]: bridge(exe, url) });
  save(dir, state, original);
  return { name: finalName };
}

export function editEntry(dir, oldName, { name, url }, exe) {
  const state = load(dir);
  const current = servers(state.config);
  if (!Object.prototype.hasOwnProperty.call(current, oldName)) throw new ConfigError("not_found");
  if (!isBridgeEntry(current[oldName], exe)) throw new ConfigError("not_editable");
  url = String(url || "").trim();
  if (!validUrl(url)) throw new ConfigError("invalid_url");
  const finalName = String(name || "").trim() || oldName;
  if (finalName !== oldName && Object.prototype.hasOwnProperty.call(current, finalName)) {
    throw new ConfigError("duplicate_name");
  }
  const original = state.raw;
  const value = { ...current[oldName], command: exe, args: ["bridge", url] };
  if (finalName === oldName) {
    edit(state, ["mcpServers", oldName], value);
  } else {
    const index = Object.keys(current).indexOf(oldName);
    edit(state, ["mcpServers", oldName], undefined);
    edit(state, ["mcpServers", finalName], value, index);
  }
  save(dir, state, original);
  return { name: finalName };
}

export function deleteEntry(dir, name) {
  const state = load(dir);
  const current = servers(state.config);
  if (!Object.prototype.hasOwnProperty.call(current, name)) throw new ConfigError("not_found");
  const original = state.raw;
  edit(state, ["mcpServers", name], undefined);
  save(dir, state, original);
  return { name };
}
