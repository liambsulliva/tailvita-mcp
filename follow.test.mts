import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { follow, parseFollow } from "./follow.mts";

// a fake Vita whose files grow before each SIZE, and which counts FTP sessions
const fakeVita = (files: Record<string, string[]>) => {
  const seen = { sessions: 0, open: 0, peak: 0, dropped: 0, retrieved: 0, rests: [] as number[] };
  const content: Record<string, Buffer> = {};
  let rest = 0;
  return {
    seen,
    remote: (path: string) => "/" + path,
    dropRoute: async () => {
      seen.dropped++;
    },
    ftp: async () => {
      seen.sessions++;
      seen.peak = Math.max(seen.peak, ++seen.open);
      return {
        sendcmd: async (line: string) => {
          const [command, argument] = line.split(" ");
          if (command === "REST") {
            rest = Number(argument);
            seen.rests.push(rest);
            return `350 Resuming at ${rest}`;
          }
          const next = files[argument.slice(1)].shift();
          if (next !== undefined) content[argument] = Buffer.from(next);
          return `213 ${content[argument].length}`;
        },
        retrbinary: async (command: string, take: (chunk: Buffer) => void) => {
          seen.retrieved++;
          const data = content[command.split(" ")[1]].subarray(rest);
          rest = 0;
          if (data.includes("!")) {
            take(data.subarray(0, data.indexOf("!")));
            throw new Error("timed out");
          }
          take(data);
        },
        close: async () => {
          seen.open--;
        },
      };
    },
  };
};

const inFolder = async (run: (path: (name: string) => string) => Promise<void>) => {
  const folder = mkdtempSync(join(tmpdir(), "follow-"));
  try {
    await run((name) => join(folder, name));
  } finally {
    rmSync(folder, { recursive: true });
  }
};

const quick = { interval: 1, idle: 60 };

test("two growing files arrive whole over one FTP session", () =>
  inFolder(async (path) => {
    const vita = fakeVita({ window: ["ab", "abcd", "abcdef"], log: ["1", "1", "123"] });
    const lines: string[] = [];
    const pairs = [{ remote: "window", local: path("w") }, { remote: "log", local: path("l") }];
    await follow(vita, pairs, (line) => lines.push(line), quick);
    assert.equal(readFileSync(path("w"), "utf8"), "abcdef");
    assert.equal(readFileSync(path("l"), "utf8"), "123");
    assert.deepEqual([vita.seen.sessions, vita.seen.peak, vita.seen.open, vita.seen.dropped], [1, 1, 0, 1]);
    assert.equal(vita.seen.retrieved, 5);
    const sizes = lines.map((line) => JSON.parse(line)).filter(({ file }) => file === "window").map(({ size }) => size);
    assert.deepEqual(sizes, [2, 4, 6]);
  }));

test("a cut-off transfer keeps its bytes, opens no second session, and resumes on the next run", () =>
  inFolder(async (path) => {
    const pairs = [{ remote: "window", local: path("w") }];
    const stalled = fakeVita({ window: ["ab", "abcd!"] });
    await assert.rejects(follow(stalled, pairs, () => undefined, quick), /timed out/);
    assert.deepEqual([stalled.seen.sessions, stalled.seen.open, stalled.seen.dropped], [1, 0, 1]);
    assert.equal(readFileSync(path("w"), "utf8"), "abcd");
    const back = fakeVita({ window: ["abcdef"] });
    await follow(back, pairs, () => undefined, quick);
    assert.equal(readFileSync(path("w"), "utf8"), "abcdef");
    assert.deepEqual(back.seen.rests, [4]);
  }));

test("a file that was started again is refused and the local copy stays as it was", () =>
  inFolder(async (path) => {
    writeFileSync(path("w"), "abcdef");
    const vita = fakeVita({ window: ["ab"] });
    await assert.rejects(follow(vita, [{ remote: "window", local: path("w") }], () => undefined, quick), /started again/);
    assert.equal(readFileSync(path("w"), "utf8"), "abcdef");
    assert.equal(vita.seen.open, 0);
  }));

test("a stop signal ends the session", () =>
  inFolder(async (path) => {
    const vita = fakeVita({ window: ["ab"] });
    const stop = new AbortController();
    const report = () => stop.abort();
    await follow(vita, [{ remote: "window", local: path("w") }], report, { interval: 60_000, signal: stop.signal });
    assert.deepEqual([vita.seen.open, vita.seen.dropped], [0, 1]);
  }));

test("the command line takes file pairs and rejects bad values", () => {
  assert.deepEqual(parseFollow(["ux0:/a=b", "--idle", "30"]), {
    pairs: [{ remote: "ux0:/a", local: "b" }],
    interval: 1000,
    idle: 30_000,
  });
  [[], ["a"], ["=b"], ["a="], ["a=c", "b=c"], ["a=b", "--interval", "0"], ["a=b", "--idle", "x"]].forEach((args) =>
    assert.throws(() => parseFollow(args)),
  );
});
