import { closeSync, openSync, statSync, writeSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { parseArgs } from "node:util";

interface Session {
  sendcmd(line: string): Promise<string>;
  retrbinary(command: string, take: (chunk: Buffer) => void): Promise<void>;
  close(): Promise<void>;
}

interface Files {
  ftp(): Promise<Session>;
  remote(path: string): string;
  dropRoute(): Promise<void>;
}

interface Pair {
  remote: string;
  local: string;
}

interface FollowOptions {
  interval?: number; // milliseconds between rounds
  idle?: number; // milliseconds without new bytes before it ends
  signal?: AbortSignal;
}

const USAGE = "Usage: node follow.mts <vita-path>=<local-file>... [--interval seconds] [--idle seconds]";

export const parseFollow = (args: string[]) => {
  const { values, positionals } = parseArgs({
    args,
    allowPositionals: true,
    options: { interval: { type: "string" }, idle: { type: "string" } },
  });
  const pairs = positionals.map((text): Pair => {
    const at = text.indexOf("=");
    return { remote: text.slice(0, Math.max(at, 0)), local: text.slice(at + 1) };
  });
  const toMs = (text: string | undefined, fallback: number) => (text === undefined ? fallback : Number(text) * 1000);
  const interval = toMs(values.interval, 1000);
  const idle = toMs(values.idle, Infinity);
  const hasBadPair = !pairs.length || pairs.some(({ remote, local }) => !remote || !local);
  const hasRepeat = new Set(pairs.map(({ local }) => local)).size !== pairs.length;
  if (hasBadPair || hasRepeat || !(interval > 0) || !(idle > 0)) throw new Error(USAGE);
  return { pairs, interval, idle };
};

const localSize = (path: string) => statSync(path, { throwIfNoEntry: false })?.size ?? 0;

const pullNewBytes = async (vita: Files, session: Session, { remote, local }: Pair) => {
  const reply = await session.sendcmd("SIZE " + vita.remote(remote));
  const size = Number(/^213 (\d+)$/.exec(reply)?.[1] ?? NaN);
  if (Number.isNaN(size)) throw new Error(`${remote}: unexpected SIZE reply: ${reply}`);
  const start = localSize(local);
  if (size < start) throw new Error(`${remote} is shorter than ${local}, so it was started again. Use a new local file.`);
  if (size === start) return 0;
  if (start) {
    const restart = await session.sendcmd("REST " + start);
    if (!restart.startsWith("350")) throw new Error(`${remote}: unexpected REST reply: ${restart}`);
  }
  let bytes = 0;
  const file = openSync(local, "a");
  try {
    await session.retrbinary("RETR " + vita.remote(remote), (chunk) => {
      for (let at = 0; at < chunk.length; ) at += writeSync(file, chunk, at);
      bytes += chunk.length;
    });
  } finally {
    closeSync(file);
  }
  return bytes;
};

//! one FTP session for the whole run, because a second one can hang companion 1.08's server
export const follow = async (
  vita: Files,
  pairs: Pair[],
  report: (line: string) => void,
  { interval = 1000, idle = Infinity, signal }: FollowOptions = {},
) => {
  try {
    const session = await vita.ftp();
    try {
      let lastGrowth = performance.now();
      while (!signal?.aborted && performance.now() - lastGrowth < idle) {
        for (const pair of pairs) {
          if (signal?.aborted) break;
          const bytes = await pullNewBytes(vita, session, pair);
          if (!bytes) continue;
          lastGrowth = performance.now();
          report(JSON.stringify({ file: pair.remote, received: Date.now(), bytes, size: localSize(pair.local) }));
        }
        await delay(interval, undefined, { signal }).catch(() => undefined);
      }
    } finally {
      await session.close();
    }
  } finally {
    await vita.dropRoute();
  }
};

if (import.meta.main) {
  const { pairs, ...options } = parseFollow(process.argv.slice(2));
  const { Vita } = await import(join(homedir(), ".dotagents/bin/vita.mts"));
  const stop = new AbortController();
  // lets the pull in progress finish, so the session ends with QUIT
  (["SIGINT", "SIGTERM"] as const).forEach((name) => process.once(name, () => stop.abort()));
  await follow(new Vita(), pairs, (line) => process.stderr.write(line + "\n"), { ...options, signal: stop.signal });
}
