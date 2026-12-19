import assert from "node:assert/strict";
import { Writable } from "node:stream";
import test from "node:test";
import { setImmediate as tick } from "node:timers/promises";
import { parseOptions, stream } from "./stream.mts";

const collect = (chunks: Buffer[], highWaterMark?: number) =>
  new Writable({
    highWaterMark,
    write(chunk, _, done) {
      setImmediate(() => {
        chunks.push(chunk);
        done();
      });
    },
  });

// a fake Vita whose nth JPEG is n + 2 bytes long, and which records how many requests overlap
const fakeVita = (route = "mac", failAt = Infinity, failures = Infinity) => {
  const seen = { requests: 0, active: 0, peak: 0, qualities: new Set<number>(), closed: 0 };
  return {
    seen,
    route: async (autolaunch: boolean): Promise<[string, string]> => {
      assert.equal(autolaunch, false);
      return [route, "device"];
    },
    captureDirect: async (host: string, quality: number): Promise<[number, number, Buffer] | null> => {
      assert.equal(host, "device");
      const index = seen.requests++;
      seen.qualities.add(quality);
      seen.peak = Math.max(seen.peak, ++seen.active);
      await tick();
      await tick();
      seen.active--;
      return index >= failAt && index < failAt + failures ? null : [960, 544, Buffer.alloc(index + 2)];
    },
    dropRoute: async () => {
      seen.closed++;
    },
  };
};

for (const isOverlapped of [false, true]) {
  const mode = isOverlapped ? "overlapped" : "sequential";

  test(`${mode} requests give slow readers complete frames with matching byte offsets`, async () => {
    const vita = fakeVita();
    const chunks: Buffer[] = [];
    const lines: string[] = [];
    await stream(vita, collect(chunks, 1), (line) => lines.push(line), { frames: 4, interval: 0, isOverlapped });
    assert.deepEqual(chunks.map((chunk) => chunk.length), [2, 3, 4, 5]);
    const reports = lines.map((line) => JSON.parse(line));
    assert.deepEqual(Object.keys(reports[0]), ["frame", "requested", "received", "width", "height", "offset", "bytes"]);
    assert.deepEqual(reports.map(({ frame }) => frame), [0, 1, 2, 3]);
    assert.deepEqual(reports.map(({ offset }) => offset), [0, 2, 5, 9]);
    assert.deepEqual(reports.map(({ bytes }) => bytes), [2, 3, 4, 5]);
    assert.equal(vita.seen.requests, 4);
    assert.equal(vita.seen.peak, isOverlapped ? 2 : 1);
    assert.equal(vita.seen.closed, 1);
  });

  test(`${mode} requests deliver the good frames, then fail and close the route`, async () => {
    const vita = fakeVita("mac", 2);
    const lines: string[] = [];
    await assert.rejects(
      stream(vita, collect([]), (line) => lines.push(line), { frames: 9, interval: 0, isOverlapped, retryFor: 0 }),
      /capture port/,
    );
    assert.equal(lines.length, 2);
    assert.equal(vita.seen.closed, 1);
  });
}

test("the tailnet gets one request at a time, also with overlap on", async () => {
  const vita = fakeVita("tailnet");
  await stream(vita, collect([]), () => undefined, { frames: 3, interval: 0, isOverlapped: true });
  assert.equal(vita.seen.peak, 1);
});

test("a request refused after the first frame is tried again", async () => {
  const vita = fakeVita("tailnet", 1, 1);
  const lines: string[] = [];
  await stream(vita, collect([]), (line) => lines.push(line), { frames: 2, interval: 0 });
  assert.deepEqual(lines.map((line) => JSON.parse(line).frame), [0, 1]);
  assert.equal(vita.seen.requests, 3);
});

test("a picture cut off by a stalled daemon is left out and the stream goes on", async () => {
  const vita = fakeVita("mac");
  const { captureDirect } = vita;
  let calls = 0;
  vita.captureDirect = async (host, quality) => {
    if (++calls === 2) throw new Error("the picture arrived incomplete");
    return calls === 3 ? null : captureDirect(host, quality);
  };
  const chunks: Buffer[] = [];
  const lines: string[] = [];
  await stream(vita, collect(chunks, 1), (line) => lines.push(line), { frames: 2, interval: 0 });
  assert.deepEqual(lines.map((line) => JSON.parse(line).offset), [0, 2]);
  assert.deepEqual(chunks.map((chunk) => chunk.length), [2, 3]);
  assert.equal(calls, 4);
});

test("a picture that keeps failing ends the stream with its own error", async () => {
  const vita = fakeVita("mac");
  const { captureDirect } = vita;
  let calls = 0;
  vita.captureDirect = async (host, quality) => {
    if (++calls > 1) throw new Error("the picture arrived incomplete");
    return captureDirect(host, quality);
  };
  await assert.rejects(stream(vita, collect([]), () => undefined, { frames: 2, interval: 0, retryFor: 0 }), /incomplete/);
  assert.equal(vita.seen.closed, 1);
});

test("a missing capture port closes the route without pressing buttons", async () => {
  const vita = fakeVita("tailnet", 0);
  await assert.rejects(stream(vita, new Writable(), assert.fail, { frames: 1 }), /capture port/);
  assert.equal(vita.seen.requests, 1);
  assert.equal(vita.seen.closed, 1);
});

test("the quality follows the route unless one is given", async () => {
  const used = async (route: string, quality?: number) => {
    const vita = fakeVita(route);
    await stream(vita, collect([]), () => undefined, { frames: 1, quality });
    return [...vita.seen.qualities];
  };
  assert.deepEqual(await used("mac"), [85]);
  assert.deepEqual(await used("lan"), [85]);
  assert.deepEqual(await used("tailnet"), [70]);
  assert.deepEqual(await used("tailnet", 40), [40]);
});

test("requests start at least one interval apart", async () => {
  const vita = fakeVita();
  const lines: string[] = [];
  await stream(vita, collect([]), (line) => lines.push(line), { frames: 3, interval: 40 });
  const [first, , last] = lines.map((line) => JSON.parse(line).requested);
  assert.ok(last - first >= 75, `three requests took ${last - first} ms`);
});

test("the command line keeps the bare frame count and rejects bad values", () => {
  assert.equal(parseOptions([]).frames, Infinity);
  assert.deepEqual({ ...parseOptions(["3"]) }, { frames: 3, quality: undefined, isOverlapped: undefined });
  assert.deepEqual({ ...parseOptions(["3", "--quality", "50", "--overlap"]) }, { frames: 3, quality: 50, isOverlapped: true });
  [["0"], ["1.5"], ["x"], ["1", "2"], ["--quality", "0"], ["--quality", "101"], ["--fps"]].forEach((args) =>
    assert.throws(() => parseOptions(args)),
  );
});
