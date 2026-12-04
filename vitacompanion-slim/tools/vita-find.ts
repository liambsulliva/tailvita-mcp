/**
 * Find the Vita on the local network of the machine this runs on.
 *
 * A TypeScript port of dotagents' bin/vita-find, for the MCP server. It knows the Vita by
 * VitaCompanion's reply to `version` on the command port, never by address alone: the same
 * 192.168.x.y is another device on another network.
 *
 * Only networks this machine is directly on are tried: private (RFC 1918) IPv4 on Wi-Fi,
 * Ethernet or a bridge (Internet Sharing). VPN interfaces, the tailnet among them, are not.
 * Known addresses come first. If none answers, every address of a network is tried once,
 * for networks of at most 1024 addresses.
 *
 *   node vita-find.js ['{"candidates": ["10.0.0.151"], "skip_sweep": ["192.168.4.0/22"], "hold": true}']
 *
 * Prints one JSON line: host and version (null when not found), network (the one it was
 * found on), networks (tried), swept (searched address by address) and usb. With "hold" it
 * then waits for stdin to close.
 */
import { execFile } from "node:child_process";
import { existsSync, lstatSync, readdirSync, readFileSync } from "node:fs";
import { createConnection } from "node:net";
import { homedir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const CONNECT_MS = 1500;
const REPLY_MS = 4000;
const WORKERS = 128; // macOS allows 256 open files per process over SSH
const MAX_ADDRESSES = 1024;
const USB_VOLUMES = process.env.VITA_USB_VOLUMES ?? "/Volumes";
const USB_SIGNS = ["app", "appmeta", "license", "user", "id.dat"];
const USB_LEASE = expandUser(process.env.VITA_USB_LEASE ?? "~/Developer/.nas-runs/.vita-usb/lease.json");
const USB_LEASE_SECONDS = 7200;

export interface Found {
  host: string | null;
  version: string | null;
  network: string | null;
  networks: string[];
  swept: string[];
  usb: string;
}

function expandUser(path: string): string {
  return path === "~" || path.startsWith("~/") ? join(homedir(), path.slice(1)) : path;
}

/** An IPv4 network as its first address and prefix length. */
interface Network {
  base: number;
  prefix: number;
}

function parseAddress(text: string): number | null {
  const parts = text.split(".");
  if (parts.length !== 4 || !parts.every((part) => /^\d{1,3}$/.test(part) && Number(part) <= 255)) return null;
  return parts.reduce((value, part) => value * 256 + Number(part), 0);
}

function formatAddress(value: number): string {
  return [24, 16, 8, 0].map((shift) => Math.floor(value / 2 ** shift) % 256).join(".");
}

function size(net: Network): number {
  return 2 ** (32 - net.prefix);
}

function networkOf(address: number, prefix: number): Network {
  return { base: address - (address % 2 ** (32 - prefix)), prefix };
}

function parseNetwork(text: string): Network {
  const [address, prefix = "32"] = text.split("/");
  const value = parseAddress(address);
  if (value === null || !/^\d+$/.test(prefix) || Number(prefix) > 32) throw new Error("not an IPv4 network: " + text);
  const net = networkOf(value, Number(prefix));
  if (net.base !== value) throw new Error(text + " has host bits set");
  return net;
}

function formatNetwork(net: Network): string {
  return `${formatAddress(net.base)}/${net.prefix}`;
}

function contains(net: Network, address: number): boolean {
  return address >= net.base && address < net.base + size(net);
}

/** The usable host addresses, as Python's ipaddress hosts() lists them. */
function hosts(net: Network): number[] {
  if (net.prefix >= 31) return Array.from({ length: size(net) }, (_, i) => net.base + i);
  return Array.from({ length: size(net) - 2 }, (_, i) => net.base + 1 + i);
}

const PRIVATE = ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"].map(parseNetwork);

/** [address, prefix] of the Wi-Fi, Ethernet and bridge interfaces in macOS ifconfig output. */
export function parseIfconfig(text: string): [number, number][] {
  const out: [number, number][] = [];
  let name = "";
  for (const line of text.split("\n")) {
    const head = /^(\w+):/.exec(line);
    if (head) {
      name = head[1];
      continue;
    }
    const inet = /^\s+inet (\S+) netmask 0x([0-9a-f]{8})/.exec(line);
    const address = inet ? parseAddress(inet[1]) : null;
    if (inet && address !== null && /^(en|bridge)\d+$/.test(name)) {
      out.push([address, [...parseInt(inet[2], 16).toString(2)].filter((bit) => bit === "1").length]);
    }
  }
  return out;
}

/** Directly attached private networks, without duplicates. */
async function networks(): Promise<Network[]> {
  const forced = process.env.VITA_FIND_NETS; // for tests
  if (forced) return forced.split(/\s+/).filter(Boolean).map(parseNetwork);
  const text = await new Promise<string>((done) =>
    execFile("/sbin/ifconfig", { timeout: 10_000 }, (_error, stdout) => done(stdout ?? "")),
  );
  const found = new Map<string, Network>();
  for (const [address, prefix] of parseIfconfig(text)) {
    if (!PRIVATE.some((net) => contains(net, address))) continue;
    const net = networkOf(address, prefix);
    found.set(formatNetwork(net), net);
  }
  return [...found.values()];
}

/** VitaCompanion's version line if it answers at host, else null. */
function companion(host: string, port: number): Promise<string | null> {
  return new Promise((done) => {
    const socket = createConnection({ host, port });
    const finish = (reply: string | null) => {
      socket.destroy();
      done(reply !== null && reply.toLowerCase().startsWith("vitacompanion") ? reply : null);
    };
    socket.setTimeout(CONNECT_MS, () => finish(null));
    socket.once("error", () => finish(null));
    socket.once("connect", () => {
      socket.setTimeout(REPLY_MS, () => finish(null));
      socket.once("data", (chunk: Buffer) => finish(chunk.subarray(0, 256).toString("latin1").trim()));
      socket.once("end", () => finish(""));
      socket.write("version\n");
    });
  });
}

/** Why the card is off limits over the network, or "". bin/vita-usb in dotagents has the
 * rules: USB mode gives the Mac the card while the Vita still has it mounted. */
export function usb(): string {
  try {
    for (const name of readdirSync(USB_VOLUMES)) {
      const path = join(USB_VOLUMES, name);
      if (!lstatSync(path).isSymbolicLink() && USB_SIGNS.every((sign) => existsSync(join(path, sign)))) {
        return `the Vita's card is mounted on the Mac at ${path}`;
      }
    }
  } catch {
    // no volumes folder, as on Linux
  }
  try {
    const held = JSON.parse(readFileSync(USB_LEASE, "utf8")) as { touched: number; reason: string };
    if (typeof held.touched === "number" && Date.now() / 1000 - held.touched < USB_LEASE_SECONDS) {
      return `a USB transfer is staged: ${held.reason}`;
    }
  } catch {
    // no lease, or one that can't be read
  }
  return "";
}

/** The first host in `addresses` that answers as VitaCompanion, WORKERS at a time. */
async function sweep(addresses: string[], port: number): Promise<[string, string] | null> {
  let next = 0;
  let hit: [string, string] | null = null;
  const worker = async () => {
    while (!hit && next < addresses.length) {
      const host = addresses[next++];
      const version = await companion(host, port);
      if (version && !hit) hit = [host, version];
    }
  };
  await Promise.all(Array.from({ length: Math.min(WORKERS, addresses.length) }, worker));
  return hit;
}

export async function find(candidates: string[] = [], skipSweep: string[] = [], port = 1338): Promise<Found> {
  const nets = await networks();
  const result: Found = {
    host: null,
    version: null,
    network: null,
    networks: nets.map(formatNetwork),
    swept: [],
    usb: usb(),
  };
  for (const host of new Set(candidates)) {
    const address = parseAddress(host);
    const net = address === null ? undefined : nets.find((candidate) => contains(candidate, address));
    const version = net ? await companion(host, port) : null;
    if (net && version) return { ...result, host, network: formatNetwork(net), version };
  }
  for (const net of nets) {
    const name = formatNetwork(net);
    if (skipSweep.includes(name) || size(net) > MAX_ADDRESSES) continue;
    result.swept.push(name);
    const hit = await sweep(hosts(net).map(formatAddress), port);
    if (hit) return { ...result, host: hit[0], network: name, version: hit[1] };
  }
  return result;
}

async function main(): Promise<void> {
  const ask = (process.argv[2] ? JSON.parse(process.argv[2]) : {}) as {
    candidates?: string[];
    skip_sweep?: string[];
    hold?: boolean;
  };
  const port = Number(process.env.VITA_CMD_PORT ?? "1338");
  process.stdout.write(JSON.stringify(await find(ask.candidates, ask.skip_sweep, port)) + "\n");
  if (ask.hold) process.stdin.resume();
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
