import { once } from "node:events";
import { homedir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { parseArgs } from "node:util";
import type { Writable } from "node:stream";

interface Capture {
  route(autolaunch: boolean): Promise<[string, string]>;
  captureDirect(host: string, quality: number): Promise<[number, number, Buffer] | null>;
  dropRoute(): Promise<void>;
}

interface StreamOptions {
  frames?: number;
  interval?: number; // minimum milliseconds between requests
  quality?: number;
  isOverlapped?: boolean;
  retryFor?: number; // milliseconds to retry a failed request after the first frame
}

const USAGE = "Usage: node stream.mts [frame-count] [--quality 1-100] [--overlap]";

export const parseOptions = (args: string[]): StreamOptions => {
  const { values, positionals } = parseArgs({
    args,
    allowPositionals: true,
    options: { quality: { type: "string" }, overlap: { type: "boolean" } },
  });
  const frames = positionals[0] === undefined ? Infinity : Number(positionals[0]);
  const quality = values.quality === undefined ? undefined : Number(values.quality);
  const hasBadFrames = frames !== Infinity && (!Number.isSafeInteger(frames) || frames < 1);
  const hasBadQuality = quality !== undefined && (!Number.isInteger(quality) || quality < 1 || quality > 100);
  if (positionals.length > 1 || hasBadFrames || hasBadQuality) throw new Error(USAGE);
  return { frames, quality, isOverlapped: values.overlap };
};

export const stream = async (
  vita: Capture,
  output: Writable,
  report: (line: string) => void,
  { frames = Infinity, interval = 100, quality, isOverlapped = false, retryFor = 180_000 }: StreamOptions = {},
) => {
  try {
    const [route, host] = await vita.route(false);
    const jpegQuality = quality ?? (route === "tailnet" ? 70 : 85);

    let hasPicture = false;

    const capture = async () => {
      const failingSince = performance.now();
      const deadline = failingSince + retryFor;
      for (;;) {
        const requested = Date.now();
        let failure = new Error("The Vita capture port is unavailable.");
        try {
          const picture = await vita.captureDirect(host, jpegQuality);
          if (picture) {
            hasPicture = true;
            return { requested, received: Date.now(), picture };
          }
        } catch (error) {
          failure = error as Error;
        }
        // a stalled daemon cuts its picture off, ends itself after 45 s and is started again
        if (!hasPicture || performance.now() >= deadline) throw failure;
        const isQuick = performance.now() - failingSince < 10_000;
        await delay(isQuick ? 250 : 2000);
      }
    };

    // the tailnet forwarder refuses a second connection to the capture port
    const depth = isOverlapped && route !== "tailnet" ? 2 : 1;
    const waiting: ReturnType<typeof capture>[] = [];
    let started = 0;
    let nextStart = 0;
    let offset = 0;
    for (let frame = 0; frame < frames; frame++) {
      while (waiting.length < depth && started < frames) {
        const remaining = nextStart - performance.now();
        if (remaining > 0) await delay(remaining);
        nextStart = performance.now() + interval;
        const request = capture();
        request.catch(() => undefined); // a queued failure surfaces when its turn comes
        waiting.push(request);
        started++;
      }
      const { requested, received, picture } = await waiting.shift()!;
      const [width, height, jpeg] = picture;
      if (!output.write(jpeg)) await once(output, "drain");
      report(JSON.stringify({ frame, requested, received, width, height, offset, bytes: jpeg.length }));
      offset += jpeg.length;
    }
  } finally {
    await vita.dropRoute();
  }
};

if (import.meta.main) {
  const options = parseOptions(process.argv.slice(2));
  const { Vita } = await import(join(homedir(), ".dotagents/bin/vita.mts"));
  process.stdout.on("error", (error: NodeJS.ErrnoException) => {
    if (error.code !== "EPIPE") throw error;
    process.exit(0);
  });
  await stream(new Vita(), process.stdout, (line) => process.stderr.write(line + "\n"), options);
}
