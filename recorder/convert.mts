import { spawn } from "node:child_process";
import { once } from "node:events";
import { writeFileSync } from "node:fs";

import { createBlockWriter, matroskaHeader, packPicture, splitUnits, type SoundTrack } from "./matroska.mts";
import { createInspector, decodeSound, FLAG_KEY, parseSettings, readRecords, RecordType, type TapeRecord } from "./recording.mts";

const REFRESH_US = 1_001_000 / 60; // one refresh of the Vita's screen
const SOUND_DELAY_US = 22_000; // how long after a submit returns the buffer starts to play
const VOLUME_UNKNOWN = 255;
const SMALL_GAP_US = 3000; // less than this is clock drift, which ffmpeg evens out
const QUIET_US = 1_000_000; // how far a silent port may fall behind the picture

//* smooths measured times that should advance evenly, and follows a real jump at once
export const createTimeline = (jumpUs: number, pull = 0.02) => {
  let last: number | null = null;
  return (measuredUs: number, sinceLastUs: number, mayJump = false) => {
    const expected = last === null ? measuredUs : last + sinceLastUs;
    const error = measuredUs - expected;
    const hasJumped = error > jumpUs || (mayJump && error > 4000);
    last = hasJumped ? measuredUs : expected + error * pull;
    return last;
  };
};

const portName = (port: number) => (port === 8 ? "Music port" : port === 9 ? "Voice port" : `Main port ${port}`);

const gainsOf = (record: TapeRecord) =>
  [(record.c >> 16) & 255, record.c >>> 24].map((volume) => (volume === VOLUME_UNKNOWN ? 1 : Math.min(1, volume / 128)));

interface SoundPort extends SoundTrack {
  port: number;
  track: number;
  timeline: ReturnType<typeof createTimeline>;
  lastBlockUs: number;
  filledUs: number; // where the sound written so far ends
}

const portKey = ({ port, b, c }: TapeRecord) => `${port}/${b}/${c & 255}`;

//* reads the whole recording for the first key picture and every port, which the header needs first
const scan = async (folder: string) => {
  const ports = new Map<string, SoundPort>();
  let first: TapeRecord | undefined;
  for await (const record of readRecords(folder)) {
    if (!first && record.type === RecordType.video && record.flags & FLAG_KEY)
      first = { ...record, payload: Buffer.from(record.payload) };
    if (record.type === RecordType.audio && !ports.has(portKey(record)))
      ports.set(portKey(record), {
        port: record.port, rate: record.b, channels: record.c & 255, track: ports.size + 2,
        timeline: createTimeline(20_000), lastBlockUs: 0, filledUs: 0,
      });
  }
  if (!first) throw new Error(`${folder} has no key picture to start from.`);
  return { first, ports };
};

const ffmpegArguments = (ports: SoundPort[], aspect: string, output: string) => {
  const even = ports.map(({ track }, index) =>
    `[0:${track - 1}]aresample=48000:async=1000:first_pts=0,aformat=channel_layouts=stereo` +
    (ports.length > 1 ? `,asplit[mix${index}][port${index}]` : `[mixed]`));
  const mix = ports.map((_, index) => `[mix${index}]`).join("") + `amix=inputs=${ports.length}:normalize=0[mixed]`;
  const filters = ports.length > 1 ? [...even, mix] : even;
  const titles = ["All sound", ...(ports.length > 1 ? ports.map(({ port }) => portName(port)) : [])];
  return [
    "-hide_banner", "-loglevel", "error", "-y", "-f", "matroska", "-i", "pipe:0",
    ...(ports.length ? ["-filter_complex", filters.join(";")] : []),
    "-map", "0:v", "-c:v", "copy", "-aspect", aspect, "-video_track_timescale", "90000",
    ...(ports.length ? ["-map", "[mixed]"] : []),
    ...(ports.length > 1 ? ports.flatMap((_, index) => ["-map", `[port${index}]`]) : []),
    ...(ports.length ? ["-c:a", "aac", "-b:a", "160k", "-disposition:a", "0", "-disposition:a:0", "default"] : []),
    ...(ports.length ? titles.flatMap((title, index) => [`-metadata:s:a:${index}`, `handler_name=${title}`]) : []),
    "-movflags", "+faststart", output,
  ];
};

//* writes the MP4 and a JSON report beside it, and returns the report
export const convert = async (folder: string, output: string) => {
  const { first, ports } = await scan(folder);
  const inspector = createInspector();
  const pictureTime = createTimeline(REFRESH_US * 0.75);
  const writeBlock = createBlockWriter();
  const startUs = first.timeUs;
  let lastRefresh = first.a;
  let complaint = "";
  let hasClosed = false;

  const units = splitUnits(first.payload);
  const parameterSets = [7, 8].map((kind) => units.find((unit) => (unit[0] & 31) === kind)!);
  if (parameterSets.some((unit) => !unit)) throw new Error("The first key picture has no parameter sets.");
  const session = parseSettings((await readRecords(folder).next()).value!.payload.toString());
  const tracks = [...ports.values()];
  // a recording that starts before the app draws doesn't know the size, and nearly every app uses the full screen
  const aspect = Number(session.screen_width) ? `${session.screen_width}:${session.screen_height}` : "960:544";
  const ffmpeg = spawn("ffmpeg", ffmpegArguments(tracks, aspect, output), { stdio: ["pipe", "inherit", "pipe"] });
  const closed = once(ffmpeg, "close").finally(() => (hasClosed = true));
  closed.catch(() => undefined); // a missing ffmpeg surfaces at the end
  ffmpeg.stdin.on("error", () => undefined); // ffmpeg says why on its own output
  ffmpeg.stderr.on("data", (text: Buffer) => (complaint += text));

  const send = async (data: Buffer) => {
    if (!hasClosed && !ffmpeg.stdin.write(data)) await Promise.race([once(ffmpeg.stdin, "drain").catch(() => closed), closed]);
  };
  const sendSound = async (port: SoundPort, timeUs: number, samples: Buffer) => {
    await send(writeBlock(port.track, timeUs, samples, true));
    port.filledUs = timeUs + (samples.length / 2 / port.channels / port.rate) * 1e6;
  };
  const fillSilence = async (port: SoundPort, untilUs: number) => {
    while (untilUs - port.filledUs > SMALL_GAP_US) {
      const frames = Math.round((Math.min(untilUs - port.filledUs, 500_000) * port.rate) / 1e6);
      await sendSound(port, port.filledUs, Buffer.alloc(frames * port.channels * 2));
    }
  };

  await send(matroskaHeader({ width: Number(session.width), height: Number(session.height), parameterSets }, tracks));
  for await (const record of readRecords(folder, inspector.report.damage)) {
    if (hasClosed) break;
    inspector.take(record);
    if (record.type === RecordType.video && record.sequence >= first.sequence) {
      const time = pictureTime(record.timeUs, (record.a - lastRefresh) * REFRESH_US) - startUs;
      lastRefresh = record.a;
      const isKey = Boolean(record.flags & FLAG_KEY);
      await send(writeBlock(1, time, packPicture(splitUnits(record.payload)), isKey));
      for (const port of tracks) if (time - port.filledUs > 2 * QUIET_US) await fillSilence(port, time - QUIET_US);
    } else if (record.type === RecordType.audio) {
      const port = ports.get(portKey(record))!;
      const bufferUs = (record.flags * 64 * 1e6) / record.b;
      const submitted = port.timeline(record.timeUs, port.lastBlockUs, record.d < 500);
      port.lastBlockUs = (record.a * 1e6) / record.b;
      const time = submitted + Math.min(bufferUs, SOUND_DELAY_US) - startUs;
      if (time < 0) continue;
      await fillSilence(port, time);
      await sendSound(port, time, decodeSound(record.payload, record.a, port.channels, gainsOf(record)));
    }
  }
  ffmpeg.stdin.end();
  const [code] = (await closed) as [number];
  if (code !== 0) throw new Error(`ffmpeg failed: ${complaint.trim()}`);

  const sound = tracks.map(({ port }) => portName(port));
  const result = { ...inspector.finish(), output, zeroIsProcessTimeUs: startUs, sound };
  writeFileSync(output.replace(/\.mp4$/i, "") + ".json", JSON.stringify(result, null, 2) + "\n");
  return result;
};
