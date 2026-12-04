import { execFile, spawn } from "node:child_process";
import { mkdtempSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync, existsSync } from "node:fs";
import { createConnection, type Socket } from "node:net";
import { homedir, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { inflateRawSync } from "node:zlib";

const SERVER_NAME = "vitacompanion";
const SERVER_VERSION = "0.1.0";
const PROTOCOL_VERSION = "2025-06-18";
// VITA_HOST pins one address. Without it every call picks the route: the Vita on this
// machine's local network first, the tailnet only when it isn't there.
const FORCED_HOST = process.env.VITA_HOST ?? "";
const LAN_HOST = process.env.VITA_LAN_HOST ?? "10.0.0.151";
const TAILNET_HOST = process.env.VITA_TAILNET_HOST ?? "100.96.148.83";
const FTP_PORT = Number(process.env.VITA_FTP_PORT ?? "1337");
const COMMAND_PORT = Number(process.env.VITA_COMMAND_PORT ?? "1338");
const DEFAULT_SRC_VITA = process.env.VITA_SRC_VITA ?? "";
// vita_loop.py (srcVita) and vita_find.py (a copy of dotagents' bin/vita-find) belong to
// other repos and stay in Python, so this server runs them with this interpreter.
const PYTHON = process.env.VITA_LOOP_PYTHON ?? "python3";
const FINDER = join(dirname(fileURLToPath(import.meta.url)), "vita_find.py");
const VITASDK = process.env.VITASDK ?? "/usr/local/vitasdk";
const INSTALL_STAGE = "ux0:/data/vitacompanion_mcp/install";
const REPLY_SECONDS = 3;
const PROMOTE_SECONDS = 90;
const LOOP_SECONDS = 1800;
const BUILD_SECONDS = 900;
const OUTPUT_TAIL = 12000;
const LIST_LIMIT = 500;
const FTP_TIMEOUT_MS = 60_000;
const ROUTE_SECONDS = 30;
const SWEEP_AGAIN_SECONDS = 600;
const NO_CARD = ["vita_status", "vita_build", "vita_show_image"];

type Arguments = Record<string, unknown>;
type Content = { type: "text"; text: string } | { type: "image"; data: string; mimeType: string };

function expandUser(path: string): string {
  return path === "~" || path.startsWith("~/") ? join(homedir(), path.slice(1)) : path;
}

interface Found {
  host: string | null;
  network: string | null;
  swept: string[];
}

function finder(args: string[]): Promise<string> {
  return new Promise((done, fail) => {
    const env = { ...process.env, VITA_CMD_PORT: String(COMMAND_PORT) };
    execFile(PYTHON, ["-I", ...args], { env, timeout: 300_000 }, (error, stdout, stderr) => {
      if (error) fail(new Error(`vita_find.py failed: ${stderr.trim() || error.message}`));
      else done(stdout.trim());
    });
  });
}

/** Why the card is off limits over the network (USB mode), or "". */
function usb(): Promise<string> {
  const load =
    "import importlib.util, sys; s = importlib.util.spec_from_file_location('vita_find', sys.argv[1]); " +
    "m = importlib.util.module_from_spec(s); s.loader.exec_module(m); print(m.usb())";
  return finder(["-c", load, FINDER]);
}

/** Where the Vita is, as [name, host], kept for ROUTE_SECONDS. A network searched without
 * finding it is searched again after SWEEP_AGAIN_SECONDS, or by vita_status. */
class Route {
  private readonly known = [LAN_HOST];
  private readonly swept = new Map<string, number>();
  private picked: [string, string] | null = null;
  private until = 0;

  async pick(fresh = false): Promise<[string, string]> {
    if (FORCED_HOST) return ["forced", FORCED_HOST];
    const now = performance.now() / 1000;
    if (this.picked && now < this.until && !fresh) return this.picked;
    const skip = fresh ? [] : [...this.swept].filter(([, at]) => now - at < SWEEP_AGAIN_SECONDS).map(([net]) => net);
    const found = JSON.parse(await finder([FINDER, JSON.stringify({ candidates: this.known, skip_sweep: skip })])) as Found;
    for (const net of found.swept) this.swept.set(net, performance.now() / 1000);
    if (found.host) {
      if (found.network) this.swept.delete(found.network);
      if (!this.known.includes(found.host)) this.known.unshift(found.host);
      this.picked = ["lan", found.host];
    } else {
      this.picked = ["tailnet", TAILNET_HOST];
    }
    this.until = performance.now() / 1000 + ROUTE_SECONDS;
    return this.picked;
  }
}

const ROUTE = new Route();

async function vitaHost(): Promise<string> {
  return (await ROUTE.pick())[1];
}

async function deviceCommand(text: string, replySeconds = REPLY_SECONDS): Promise<string> {
  const host = await vitaHost();
  return new Promise((done, fail) => {
    const chunks: Buffer[] = [];
    const finish = () => {
      socket.destroy();
      done(Buffer.concat(chunks).toString("latin1").trim());
    };
    const socket = createConnection({ host, port: COMMAND_PORT });
    socket.setTimeout(10_000);
    socket.once("timeout", () => {
      socket.destroy();
      fail(new Error(`timed out connecting to ${host}:${COMMAND_PORT}`));
    });
    socket.once("error", fail);
    socket.once("connect", () => {
      socket.removeAllListeners("timeout");
      socket.setTimeout(replySeconds * 1000, finish);
      socket.on("data", (chunk) => chunks.push(chunk));
      socket.once("end", finish);
      socket.write(Buffer.from(text.trim() + "\n", "ascii"));
    });
  });
}

function remote(path: string): string {
  const trimmed = path.trim();
  return trimmed.startsWith("/") ? trimmed : "/" + trimmed;
}

class FtpError extends Error {
  readonly code: number;
  constructor(code: number, line: string) {
    super(line);
    this.name = code >= 500 ? "FtpPermanentError" : "FtpError";
    this.code = code;
  }
}

/** The FTP client steps this server needs, in the order Python's ftplib sends them. */
class Ftp {
  private readonly socket: Socket;
  private lastCode = 0;
  private buffered = "";
  private readonly lines: string[] = [];
  private waiting: ((line: string) => void) | null = null;
  private failure: Error | null = null;

  private readonly host: string;

  private constructor(socket: Socket, host: string) {
    this.socket = socket;
    this.host = host;
    socket.setEncoding("latin1");
    socket.on("data", (text: string) => {
      this.buffered += text;
      let end: number;
      while ((end = this.buffered.indexOf("\n")) >= 0) {
        this.lines.push(this.buffered.slice(0, end).replace(/\r$/, ""));
        this.buffered = this.buffered.slice(end + 1);
      }
      this.wake();
    });
    const fail = (error: Error) => {
      this.failure ??= error;
      this.wake();
    };
    socket.on("error", fail);
    socket.on("close", () => fail(new Error("FTP control connection closed")));
    socket.on("timeout", () => {
      fail(new Error("FTP timed out"));
      socket.destroy();
    });
  }

  static async open(): Promise<Ftp> {
    const host = await vitaHost();
    const socket = await connect(host, FTP_PORT);
    socket.setTimeout(FTP_TIMEOUT_MS);
    const ftp = new Ftp(socket, host);
    await ftp.reply();
    await ftp.send("USER anonymous", [2, 3]);
    if (ftp.lastCode === 331) await ftp.send("PASS anonymous", [2]);
    await ftp.send("TYPE I", [2]);
    return ftp;
  }

  private wake() {
    const resume = this.waiting;
    this.waiting = null;
    resume?.("");
  }

  private async line(): Promise<string> {
    for (;;) {
      const next = this.lines.shift();
      if (next !== undefined) return next;
      if (this.failure) throw this.failure;
      await new Promise((wake) => (this.waiting = wake));
    }
  }

  /** One reply, multi-line replies included; its first line and code. */
  private async reply(): Promise<string> {
    const first = await this.line();
    const code = first.slice(0, 3);
    if (first[3] === "-") {
      for (;;) {
        const more = await this.line();
        if (more.startsWith(code + " ")) break;
      }
    }
    this.lastCode = Number(code);
    if (this.lastCode >= 400) throw new FtpError(this.lastCode, first);
    return first;
  }

  private async expect(classes: number[]): Promise<string> {
    const line = await this.reply();
    if (!classes.includes(Math.floor(this.lastCode / 100))) throw new FtpError(this.lastCode, line);
    return line;
  }

  async send(command: string, classes: number[] = [2]): Promise<string> {
    this.socket.write(command + "\r\n");
    return this.expect(classes);
  }

  /** PASV, connect, then the command; the data port comes from the reply, the host from the control connection. */
  private async transfer(command: string): Promise<Socket> {
    const pasv = await this.send("PASV");
    const numbers = /(\d+),(\d+),(\d+),(\d+),(\d+),(\d+)/.exec(pasv);
    if (!numbers) throw new Error("unreadable PASV reply: " + pasv);
    const data = await connect(this.socket.remoteAddress ?? this.host, Number(numbers[5]) * 256 + Number(numbers[6]));
    data.setTimeout(FTP_TIMEOUT_MS, () => data.destroy(new Error("FTP data connection timed out")));
    try {
      await this.send(command, [1]);
    } catch (error) {
      data.destroy();
      throw error;
    }
    return data;
  }

  async retrieve(command: string, type = "I"): Promise<Buffer> {
    await this.send("TYPE " + type);
    const data = await this.transfer(command);
    const chunks: Buffer[] = [];
    await new Promise<void>((done, fail) => {
      data.on("data", (chunk: Buffer) => chunks.push(chunk));
      data.once("error", fail);
      data.once("close", () => done());
    });
    await this.expect([2]);
    return Buffer.concat(chunks);
  }

  async store(command: string, bytes: Buffer): Promise<void> {
    await this.send("TYPE I");
    const data = await this.transfer(command);
    await new Promise<void>((done, fail) => {
      data.once("error", fail);
      data.once("close", () => done());
      data.end(bytes);
    });
    await this.expect([2]);
  }

  async list(path: string): Promise<string[]> {
    const text = (await this.retrieve("LIST " + path, "A")).toString("latin1");
    return text.split(/\r?\n/).filter((line) => line !== "");
  }

  async rename(from: string, to: string): Promise<void> {
    await this.send("RNFR " + from, [3]);
    await this.send("RNTO " + to);
  }

  close() {
    this.socket.removeAllListeners();
    this.socket.destroy();
  }
}

function connect(host: string, port: number): Promise<Socket> {
  return new Promise((done, fail) => {
    const socket = createConnection({ host, port });
    socket.setTimeout(FTP_TIMEOUT_MS, () => socket.destroy(new Error(`timed out connecting to ${host}:${port}`)));
    socket.once("error", fail);
    socket.once("connect", () => {
      socket.removeListener("error", fail);
      socket.setTimeout(0);
      done(socket);
    });
  });
}

async function withFtp<T>(work: (ftp: Ftp) => Promise<T>): Promise<T> {
  const ftp = await Ftp.open();
  try {
    return await work(ftp);
  } finally {
    ftp.close();
  }
}

async function ignorePermanent(step: Promise<unknown>): Promise<void> {
  try {
    await step;
  } catch (error) {
    if (!(error instanceof FtpError && error.code >= 500)) throw error;
  }
}

async function makeFolders(ftp: Ftp, path: string): Promise<void> {
  let built = "";
  for (const part of remote(path).replace(/^\/+|\/+$/g, "").split("/")) {
    built = built + "/" + part;
    if (part.endsWith(":")) continue;
    await ignorePermanent(ftp.send("MKD " + built, [2]));
  }
}

async function putVerified(ftp: Ftp, data: Buffer, path: string): Promise<void> {
  const partial = path + ".new";
  await ftp.store("STOR " + partial, data);
  if (!(await ftp.retrieve("RETR " + partial)).equals(data)) {
    await ignorePermanent(ftp.send("DELE " + partial));
    throw new Error("read-back differs for " + partial + "; left nothing in place");
  }
  await ignorePermanent(ftp.send("DELE " + path));
  await ftp.rename(partial, path);
}

async function uploadTree(ftp: Ftp, localFolder: string, remoteFolder: string): Promise<number> {
  let count = 0;
  const walk = async (folder: string, target: string) => {
    await makeFolders(ftp, target);
    const entries = readdirSync(folder, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1));
    for (const entry of entries.filter((e) => !e.isDirectory())) {
      await putVerified(ftp, readFileSync(join(folder, entry.name)), target + "/" + entry.name);
      count += 1;
    }
    for (const entry of entries.filter((e) => e.isDirectory())) {
      await walk(join(folder, entry.name), target + "/" + entry.name);
    }
  };
  await walk(localFolder, remoteFolder);
  return count;
}

async function ftpList(path: string): Promise<string> {
  const lines = await withFtp((ftp) => ftp.list(remote(path)));
  const more = lines.length > LIST_LIMIT ? `\n... ${lines.length - LIST_LIMIT} more` : "";
  return lines.slice(0, LIST_LIMIT).join("\n") + more;
}

async function ftpUpload(localPath: string, remotePath: string): Promise<string> {
  const local = expandUser(localPath);
  if (statSync(local).isDirectory()) {
    const count = await withFtp((ftp) => uploadTree(ftp, local, remote(remotePath).replace(/\/+$/, "")));
    return `uploaded ${count} files to ${remotePath}`;
  }
  const data = readFileSync(local);
  await withFtp(async (ftp) => {
    await makeFolders(ftp, remote(remotePath).slice(0, remote(remotePath).lastIndexOf("/")));
    await putVerified(ftp, data, remote(remotePath));
  });
  return `uploaded ${data.length} bytes to ${remotePath}, read back and matched`;
}

async function ftpDownload(remotePath: string, localPath: string): Promise<string> {
  const local = expandUser(localPath);
  const data = await withFtp((ftp) => ftp.retrieve("RETR " + remote(remotePath)));
  mkdirSync(dirname(resolve(local)), { recursive: true });
  writeFileSync(local, data);
  return `saved ${data.length} bytes to ${local}`;
}

async function ftpDelete(remotePath: string): Promise<string> {
  await withFtp((ftp) => ftp.send("DELE " + remote(remotePath)));
  return "deleted " + remotePath;
}

/** Unpack a zip's stored and deflated members into `folder`. A VPK needs nothing else. */
function unzip(archive: Buffer, folder: string): void {
  let end = archive.length - 22;
  while (end >= 0 && archive.readUInt32LE(end) !== 0x06054b50) end -= 1;
  if (end < 0) throw new Error("not a zip archive");
  const count = archive.readUInt16LE(end + 10);
  let at = archive.readUInt32LE(end + 16);
  for (let i = 0; i < count; i += 1) {
    if (archive.readUInt32LE(at) !== 0x02014b50) throw new Error("damaged zip central directory");
    const method = archive.readUInt16LE(at + 10);
    const packed = archive.readUInt32LE(at + 20);
    const nameLength = archive.readUInt16LE(at + 28);
    const extraLength = archive.readUInt16LE(at + 30);
    const commentLength = archive.readUInt16LE(at + 32);
    const local = archive.readUInt32LE(at + 42);
    const name = archive.toString("utf8", at + 46, at + 46 + nameLength);
    at += 46 + nameLength + extraLength + commentLength;
    if (name.startsWith("/") || name.split("/").includes("..")) throw new Error("unsafe path in package: " + name);
    const target = join(folder, name);
    if (name.endsWith("/")) {
      mkdirSync(target, { recursive: true });
      continue;
    }
    const start = local + 30 + archive.readUInt16LE(local + 26) + archive.readUInt16LE(local + 28);
    const raw = archive.subarray(start, start + packed);
    if (method !== 0 && method !== 8) throw new Error(`unsupported zip method ${method} for ${name}`);
    mkdirSync(dirname(target), { recursive: true });
    writeFileSync(target, method === 0 ? raw : inflateRawSync(raw));
  }
}

async function installVpk(vpkPath: string): Promise<string> {
  const work = mkdtempSync(join(tmpdir(), "vcmcp_"));
  let count: number;
  try {
    unzip(readFileSync(expandUser(vpkPath)), work);
    if (!existsSync(join(work, "sce_sys", "param.sfo"))) throw new Error("package has no sce_sys/param.sfo");
    count = await withFtp((ftp) => uploadTree(ftp, work, "/" + INSTALL_STAGE));
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  const reply = await deviceCommand("promote " + INSTALL_STAGE.replace(":/", ":"), PROMOTE_SECONDS);
  return `staged ${count} files; promote: ${reply}`;
}

function srcVitaOf(args: Arguments): string {
  const folder = expandUser(String(args.src_vita || DEFAULT_SRC_VITA));
  if (!folder || !existsSync(join(folder, "tools", "vita_loop.py"))) {
    throw new Error("src_vita must be a srcVita folder holding tools/vita_loop.py");
  }
  return folder;
}

async function run(command: string[], folder: string, seconds: number, environment: Record<string, string> = {}): Promise<string> {
  return runProcess(command, folder, seconds, { VITA_HOST: await vitaHost(), ...environment });
}

function runProcess(command: string[], folder: string, seconds: number, environment: Record<string, string>): Promise<string> {
  return new Promise((done, fail) => {
    const child = spawn(command[0], command.slice(1), {
      cwd: folder,
      env: { ...process.env, ...environment },
      stdio: ["ignore", "pipe", "pipe"],
    });
    const out: Buffer[] = [];
    const err: Buffer[] = [];
    child.stdout.on("data", (chunk: Buffer) => out.push(chunk));
    child.stderr.on("data", (chunk: Buffer) => err.push(chunk));
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      fail(new Error(`${command.join(" ")} timed out after ${seconds} seconds`));
    }, seconds * 1000);
    child.once("error", (error) => {
      clearTimeout(timer);
      fail(error);
    });
    child.once("close", (code) => {
      clearTimeout(timer);
      const output = (Buffer.concat(out).toString() + Buffer.concat(err).toString()).slice(-OUTPUT_TAIL);
      done(`exit ${code ?? -1}\n${output}`);
    });
  });
}

function loopAction(args: Arguments): Promise<string> {
  const folder = srcVitaOf(args);
  const extra = Array.isArray(args.arguments) ? args.arguments.map(String) : [];
  return run([PYTHON, "-I", join("tools", "vita_loop.py"), String(args.action), ...extra], folder, LOOP_SECONDS);
}

function build(args: Arguments): Promise<string> {
  const folder = srcVitaOf(args);
  const variables = (args.variables ?? {}) as Record<string, unknown>;
  const assignments = Object.keys(variables)
    .sort()
    .map((key) => `${key}=${String(variables[key])}`);
  const path = join(VITASDK, "bin") + ":" + (process.env.PATH ?? "");
  return run(["make", "-j8", ...assignments], folder, BUILD_SECONDS, { VITASDK, PATH: path });
}

async function status(): Promise<string> {
  const [name, host] = await ROUTE.pick(true);
  const lines = [`route ${name} host ${host} ftp ${FTP_PORT} command ${COMMAND_PORT}`];
  try {
    lines.push("companion: " + ((await deviceCommand("version")) || "no reply"));
  } catch (error) {
    lines.push("command port unreachable: " + describe(error));
  }
  try {
    (await Ftp.open()).close();
    lines.push("ftp: answering");
  } catch (error) {
    lines.push("ftp unreachable: " + describe(error));
  }
  const why = await usb();
  if (why) lines.push("usb: " + why);
  return lines.join("\n");
}

async function imageOf(args: Arguments): Promise<Content> {
  const work = mkdtempSync(join(tmpdir(), "vcmcp_"));
  try {
    const png = join(work, "shot.png");
    const width = Math.trunc(Number(args.width ?? 960));
    const outcome = await run(["magick", expandUser(String(args.path)), "-resize", `${width}>`, png], work, 60, {});
    if (!outcome.startsWith("exit 0\n")) throw new Error("magick failed: " + outcome);
    return { type: "image", data: readFileSync(png).toString("base64"), mimeType: "image/png" };
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

function textSchema(properties: Record<string, unknown>, required: string[]) {
  return { type: "object", properties, required, additionalProperties: false };
}

const SRC_VITA_PROPERTY = {
  type: "string",
  description: "srcVita folder to act on (a checkout or worktree). Defaults to VITA_SRC_VITA.",
};

interface Tool {
  name: string;
  description: string;
  inputSchema: ReturnType<typeof textSchema>;
  handler: (args: Arguments) => Promise<string | Content>;
}

const TOOLS: Tool[] = [
  {
    name: "vita_status",
    description: "Report the Vita's address and whether Vita Companion's command port and FTP answer.",
    inputSchema: textSchema({}, []),
    handler: status,
  },
  {
    name: "vita_command",
    description:
      "Send one line to the Vita Companion command port and return its reply. Commands: help, version, launch <TITLEID>, quit <TITLEID>|all, press/release <button|stick|touch>, wait <n>ms, screen on|off, nosleep on|off|status, promote <dir>, reboot. Chain with ';'.",
    inputSchema: textSchema(
      { text: { type: "string" }, reply_seconds: { type: "number", description: "how long to collect the reply, default 3" } },
      ["text"],
    ),
    handler: async (a) => (await deviceCommand(String(a.text), Number(a.reply_seconds ?? REPLY_SECONDS))) || "(no reply)",
  },
  {
    name: "vita_ftp_list",
    description: "List a folder on the Vita over FTP, for example ux0:/data/.",
    inputSchema: textSchema({ path: { type: "string" } }, ["path"]),
    handler: (a) => ftpList(String(a.path)),
  },
  {
    name: "vita_ftp_upload",
    description:
      "Upload a local file or folder to the Vita over FTP. Each file goes to <path>.new, is read back and compared, then replaces the target.",
    inputSchema: textSchema({ local_path: { type: "string" }, remote_path: { type: "string" } }, ["local_path", "remote_path"]),
    handler: (a) => ftpUpload(String(a.local_path), String(a.remote_path)),
  },
  {
    name: "vita_ftp_download",
    description: "Download one file from the Vita over FTP to a local path.",
    inputSchema: textSchema({ remote_path: { type: "string" }, local_path: { type: "string" } }, ["remote_path", "local_path"]),
    handler: (a) => ftpDownload(String(a.remote_path), String(a.local_path)),
  },
  {
    name: "vita_ftp_delete",
    description: "Delete one file on the Vita over FTP.",
    inputSchema: textSchema({ remote_path: { type: "string" } }, ["remote_path"]),
    handler: (a) => ftpDelete(String(a.remote_path)),
  },
  {
    name: "vita_install_vpk",
    description:
      "Install a .vpk: unpack it locally, upload it to a staging folder with verified writes, then ask Vita Companion to promote it.",
    inputSchema: textSchema({ vpk_path: { type: "string" } }, ["vpk_path"]),
    handler: (a) => installVpk(String(a.vpk_path)),
  },
  {
    name: "vita_build",
    description:
      "Run make -j8 in a srcVita folder with the VitaSDK on the path. variables become NAME=value make arguments, such as DEBUG=1.",
    inputSchema: textSchema(
      { src_vita: SRC_VITA_PROPERTY, variables: { type: "object", additionalProperties: { type: "string" } } },
      [],
    ),
    handler: build,
  },
  {
    name: "vita_loop",
    description:
      "Run a srcVita/tools/vita_loop.py action against the Vita: first-install, upload-eboot, upload-assets <folder>, launch, quit, log, capture <name> [--output dir], pull <name>, burst --output dir, device-command <text>, app-command <text>, wait <text> [--seconds n].",
    inputSchema: textSchema(
      { src_vita: SRC_VITA_PROPERTY, action: { type: "string" }, arguments: { type: "array", items: { type: "string" } } },
      ["action"],
    ),
    handler: loopAction,
  },
  {
    name: "vita_show_image",
    description: "Return a local image (such as a capture BMP pulled by vita_loop) as a PNG for viewing.",
    inputSchema: textSchema({ path: { type: "string" }, width: { type: "integer" } }, ["path"]),
    handler: imageOf,
  },
];

function describe(error: unknown): string {
  return error instanceof Error ? `${error.name}: ${error.message}` : String(error);
}

function reply(id: unknown, result?: unknown, error?: unknown): void {
  const message = error === undefined ? { jsonrpc: "2.0", id, result } : { jsonrpc: "2.0", id, error };
  process.stdout.write(JSON.stringify(message) + "\n");
}

async function callTool(params: Arguments) {
  const tool = TOOLS.find((candidate) => candidate.name === params.name);
  if (!tool) return { content: [{ type: "text", text: `unknown tool: ${String(params.name)}` }], isError: true };
  let outcome: string | Content;
  try {
    if (tool.name.startsWith("vita_") && !NO_CARD.includes(tool.name)) {
      const why = await usb();
      if (why) throw new Error(why + ". The network stays closed until `vita usb end` has run");
    }
    outcome = await tool.handler((params.arguments ?? {}) as Arguments);
  } catch (error) {
    return { content: [{ type: "text", text: describe(error) }], isError: true };
  }
  if (typeof outcome !== "string") return { content: [outcome] };
  return { content: [{ type: "text", text: outcome }], isError: outcome.startsWith("exit ") && !outcome.startsWith("exit 0") };
}

async function handle(message: Arguments): Promise<void> {
  const id = message.id;
  if (id === undefined || id === null) return;
  const params = (message.params ?? {}) as Arguments;
  switch (message.method) {
    case "initialize":
      reply(id, {
        protocolVersion: params.protocolVersion ?? PROTOCOL_VERSION,
        capabilities: { tools: {} },
        serverInfo: { name: SERVER_NAME, version: SERVER_VERSION },
      });
      break;
    case "tools/list":
      reply(id, { tools: TOOLS.map(({ name, description, inputSchema }) => ({ name, description, inputSchema })) });
      break;
    case "tools/call":
      reply(id, await callTool(params));
      break;
    case "ping":
      reply(id, {});
      break;
    default:
      reply(id, undefined, { code: -32601, message: `method not found: ${String(message.method)}` });
  }
}

// One message at a time, in order, as the client sent them.
let queue = Promise.resolve();
createInterface({ input: process.stdin }).on("line", (line) => {
  const text = line.trim();
  if (!text) return;
  let message: Arguments;
  try {
    message = JSON.parse(text) as Arguments;
  } catch {
    return;
  }
  queue = queue.then(() => handle(message));
});
