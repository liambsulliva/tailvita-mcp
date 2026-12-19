import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { appendFileSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";

import { convert, createTimeline } from "../convert.mts";
import { splitUnits } from "../matroska.mts";
import { inspect, RecordType } from "../recording.mts";

const REFRESH_US = 1_001_000 / 60;
const START_US = 5_000_000;
const PICTURES = 360;
const RATE = 48_000;
const FRAMES = 512;
const BEEP_US = 2_000_000; // after the first picture
const here = import.meta.dirname;
const folder = mkdtempSync(join(tmpdir(), "recorder-test-"));
const packer = join(folder, "pack-host");
let pictures: Buffer[];

const header = (type: number, timeUs: number, payload: Buffer, fields: Partial<Record<"port" | "flags" | "a" | "b" | "c" | "d", number>> = {}) => {
  const bytes = Buffer.alloc(40);
  bytes[4] = type;
  bytes[5] = fields.port ?? 0;
  bytes.writeUInt16LE(fields.flags ?? 0, 6);
  bytes.writeUInt32LE(payload.length, 8);
  bytes.writeBigUInt64LE(BigInt(Math.round(timeUs)), 16);
  (["a", "b", "c", "d"] as const).forEach((name, index) => bytes.writeUInt32LE((fields[name] ?? 0) >>> 0, 24 + index * 4));
  return Buffer.concat([bytes, payload]);
};

const sessionRecord = (screenWidth = 960, screenHeight = 544) =>
  header(RecordType.session, START_US, Buffer.from(`version=1\nname=t\nwidth=320\nheight=192\nscreen_width=${screenWidth}\nscreen_height=${screenHeight}\n`));

//* one picture per refresh, where one late wake-up must not show in the MP4
const pictureRecord = (index: number) => {
  const late = index === 100 ? 5000 : 0;
  const isKey = splitUnits(pictures[index]).some((unit) => (unit[0] & 31) === 5);
  return header(RecordType.video, START_US + index * REFRESH_US + late, pictures[index], { flags: isKey ? 1 : 0, a: 900 + index, b: index });
};

const soundRecord = (index: number, port: number) => {
  const offsetUs = (index * FRAMES * 1e6) / RATE;
  const samples = Buffer.alloc(FRAMES * 4);
  for (let frame = 0; frame < FRAMES; frame++) {
    const time = offsetUs + (frame * 1e6) / RATE;
    const value = time >= BEEP_US && time < BEEP_US + 100_000 ? Math.round(12_000 * Math.cos(time / 100)) : 0;
    samples.writeInt16LE(value, frame * 4);
    samples.writeInt16LE(value, frame * 4 + 2);
  }
  const volumes = (128 << 16) | (128 << 24);
  return header(RecordType.audio, START_US + offsetUs, samples, { port, flags: FRAMES / 64, a: FRAMES, b: RATE, c: 2 | volumes, d: 9000 });
};

const pack = (name: string, records: Buffer[], ...options: string[]) => {
  const recording = join(folder, name);
  execFileSync("mkdir", ["-p", recording]);
  writeFileSync(join(recording, "part-0001.tvr"), execFileSync(packer, options, { input: Buffer.concat(records), maxBuffer: 1 << 28 }));
  return recording;
};

const wholeRecording = () => {
  const sounds = Math.floor((PICTURES * REFRESH_US) / ((FRAMES * 1e6) / RATE));
  const timed = [
    ...pictures.map((_, index) => ({ time: index * REFRESH_US, record: pictureRecord(index) })),
    ...Array.from({ length: sounds }, (_, index) => ({ time: (index * FRAMES * 1e6) / RATE + 1, record: soundRecord(index, 9) })),
    // a second port that only speaks up late, as a voice port may
    ...Array.from({ length: 40 }, (_, index) => ({ time: ((index + 400) * FRAMES * 1e6) / RATE + 2, record: soundRecord(index + 400, 8) })),
  ];
  timed.sort((left, right) => left.time - right.time);
  return [sessionRecord(), ...timed.map(({ record }) => record), header(RecordType.end, START_US + 7e6, Buffer.from("state=stopped\nno_slot=0\n"))];
};

const probe = (file: string, ...options: string[]) =>
  JSON.parse(execFileSync("ffprobe", ["-v", "error", "-of", "json", ...options, file], { maxBuffer: 1 << 28 }).toString());

before(() => {
  execFileSync("cc", ["-std=gnu11", "-Wall", "-Werror", "-O1", "-fsanitize=undefined", "-o", packer, join(here, "pack-host.c"), join(here, "../device/pack.c")]);
  const stream = execFileSync("ffmpeg", [
    "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x192:rate=60", "-frames:v", String(PICTURES), "-c:v", "libx264",
    "-profile:v", "baseline", "-pix_fmt", "yuv420p", "-g", "120", "-x264-params", "aud=1:sliced-threads=0:slices=1", "-f", "h264", "-",
  ], { maxBuffer: 1 << 28 });
  const starts: number[] = [];
  const mark = Buffer.from([0, 0, 0, 1, 9]);
  for (let at = stream.indexOf(mark); at >= 0; at = stream.indexOf(mark, at + 1)) starts.push(at);
  pictures = starts.map((start, index) => stream.subarray(start, starts[index + 1] ?? stream.length));
  assert.equal(pictures.length, PICTURES);
});

after(() => rmSync(folder, { recursive: true }));

test("a whole recording converts with every picture on time and the sound in place", async () => {
  const recording = pack("whole", wholeRecording());
  const output = join(folder, "whole.mp4");
  const report = await convert(recording, output);
  assert.deepEqual(report.problems, []);
  assert.equal(report.ending, "stopped");
  assert.equal(report.zeroIsProcessTimeUs, START_US);

  const { packets } = probe(output, "-select_streams", "v", "-show_entries", "packet=pts_time");
  assert.equal(packets.length, PICTURES);
  packets.forEach(({ pts_time: time }: { pts_time: string }, index: number) =>
    assert.ok(Math.abs(Number(time) * 1e6 - index * REFRESH_US) < 250, `picture ${index} at ${time}`));
  execFileSync("ffmpeg", ["-v", "error", "-xerror", "-i", output, "-f", "null", "-"]);

  const { streams } = probe(output, "-show_entries", "stream=codec_type,display_aspect_ratio:stream_tags=handler_name");
  assert.equal(streams[0].display_aspect_ratio, "30:17");
  assert.deepEqual(streams.slice(1).map((stream: { tags: { handler_name: string } }) => stream.tags.handler_name), ["All sound", "Voice port", "Music port"]);

  const samples = execFileSync("ffmpeg", ["-v", "error", "-i", output, "-map", "0:a:1", "-ac", "1", "-ar", "48000", "-f", "s16le", "-"], { maxBuffer: 1 << 28 });
  const heard = Array.from({ length: samples.length / 2 }, (_, index) => samples.readInt16LE(index * 2)).findIndex((value) => Math.abs(value) > 5000);
  const wanted = BEEP_US + (FRAMES * 1e6) / RATE;
  assert.ok(Math.abs((heard * 1e6) / 48_000 - wanted) < 2500, `beep at ${heard / 48} ms, expected at ${wanted / 1000} ms`);
});

test("a recording that began before the app drew anything converts", async () => {
  const output = join(folder, "early.mp4");
  await convert(pack("early", [sessionRecord(0, 0), ...wholeRecording().slice(1)]), output);
  assert.equal(probe(output, "-show_entries", "stream=display_aspect_ratio").streams[0].display_aspect_ratio, "30:17");
});

test("a lost record and a lost picture are reported", async () => {
  const records = wholeRecording();
  const isPicture = (record: Buffer) => record[4] === RecordType.video;
  const gone = records.indexOf(records.filter(isPicture)[50]);
  const report = await inspect(pack("lost-picture", records.filter((_, index) => index !== gone)));
  assert.equal(report.lostPictures, 1);
  assert.match(report.problems.join(), /1 pictures missing/);
});

test("records that don't fit in the ring leave a hole in the numbering", async () => {
  const big = Array.from({ length: 12 }, (_, index) => header(RecordType.stats, START_US, Buffer.alloc(index === 11 ? 10 : 100_000, "x")));
  const report = await inspect(pack("full-ring", big, "keep"));
  assert.ok(report.lostRecords > 0);
});

test("a recording that was cut off still reads up to the cut", async () => {
  const recording = pack("cut", wholeRecording().slice(0, 200));
  appendFileSync(join(recording, "part-0001.tvr"), Buffer.from("TVR1\x02\0\0\0\xff", "latin1"));
  const report = await inspect(recording);
  assert.equal(report.ending, "cut off");
  assert.equal(report.damage[0].reason, "cut off");
  assert.ok(report.pictures > 50);
});

test("loss counters from the device become problems", async () => {
  const end = header(RecordType.end, START_US, Buffer.from("state=card_full\nno_slot=3\ntorn=0\n"));
  const report = await inspect(pack("counters", [...wholeRecording().slice(0, -1), end]));
  assert.equal(report.problems.length, 2);
  assert.match(report.problems[0], /^3 pictures skipped/);
  assert.match(report.problems[1], /card_full/);
});

test("the timeline smooths jitter and follows a pause", () => {
  const timeline = createTimeline(20_000);
  assert.equal(timeline(1000, 0), 1000);
  assert.ok(Math.abs(timeline(14_000, 10_000) - 11_060) < 1);
  assert.equal(timeline(90_000, 10_000), 90_000);
  assert.equal(timeline(106_000, 10_000, true), 106_000);
});
