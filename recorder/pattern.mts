// checks a recording of the Recorder Test app, whose pictures carry their number
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { convert } from "./convert.mts";

const BITS = 20; // these match device/test_app.c
const FLASH_PICTURES = 120;
const BAND = 48 / 544;
const SOUND_RATE = 48_000;
const LARGEST_OUTPUT = 1 << 30;

const run = (command: string, options: string[]) => execFileSync(command, options, { maxBuffer: LARGEST_OUTPUT });

//* shrinks a strip of every picture to "cells" gray pixels
const readStrip = (file: string, top: string, cells: number) => {
  const filter = `crop=iw:floor(ih*${BAND}/2)*2:0:${top},scale=${cells}:1:flags=area,format=gray,setpts=N`;
  return run("ffmpeg", ["-v", "error", "-i", file, "-map", "0:v", "-vf", filter, "-fps_mode", "passthrough", "-f", "rawvideo", "-"]);
};

const readNumbers = (file: string) => {
  const cells = readStrip(file, "0", BITS);
  return Array.from({ length: cells.length / BITS }, (_, picture) =>
    Array.from({ length: BITS }, (_, bit) => (cells[picture * BITS + bit] > 127 ? 2 ** bit : 0)).reduce((sum, value) => sum + value, 0));
};

const findBeeps = (file: string, track: number) => {
  const bytes = run("ffmpeg", ["-v", "error", "-i", file, "-map", `0:a:${track}`, "-ac", "1", "-ar", String(SOUND_RATE), "-f", "s16le", "-"]);
  const beeps: number[] = [];
  let quietSince = -Infinity;
  // a beep that began before the first picture is cut off at the start
  for (let at = SOUND_RATE / 5; at < bytes.length / 2; at++) {
    if (Math.abs(bytes.readInt16LE(at * 2)) < 4000) continue;
    if (at - quietSince > SOUND_RATE / 2) beeps.push((at / SOUND_RATE) * 1000);
    quietSince = at;
  }
  return beeps;
};

const spread = (values: number[]) =>
  values.length
    ? `${Math.min(...values).toFixed(1)} to ${Math.max(...values).toFixed(1)} ms, mean ${(values.reduce((sum, value) => sum + value, 0) / values.length).toFixed(1)}`
    : "none";

export const checkPattern = async (folder: string, log = "") => {
  const work = mkdtempSync(join(tmpdir(), "recorder-pattern-"));
  try {
    const file = join(work, "pattern.mp4");
    const report = await convert(folder, file);
    const numbers = readNumbers(file);
    const packets: { pts_time: string }[] = JSON.parse(
      run("ffprobe", ["-v", "error", "-of", "json", "-select_streams", "v", "-show_entries", "packet=pts_time", file]).toString(),
    ).packets;
    const times = packets.map(({ pts_time: time }) => Number(time) * 1000);
    const jumps = numbers.flatMap((number, index) => (index && number !== numbers[index - 1] + 1 ? [`${numbers[index - 1]} then ${number}`] : []));

    const logged = log.split("\n").map((line) => line.split(" ")).filter((words) => words.length === 3);
    const eventsOf = (kind: string) =>
      new Map(logged.filter(([name]) => name === kind).map(([, number, time]) => [Number(number), (Number(time) - report.zeroIsProcessTimeUs) / 1000]));
    const flashes = eventsOf("flash");
    const flashErrors = numbers.flatMap((number, index) => {
      const shown = number % FLASH_PICTURES === 0 ? flashes.get(number) : undefined;
      return shown === undefined ? [] : [times[index] - shown];
    });
    const soundLines = report.sound.map((name, index) => {
      const submits = [...eventsOf(name === "Music port" ? "music" : "voice").values()];
      const errors = findBeeps(file, report.sound.length > 1 ? index + 1 : 0).flatMap((beep) => {
        const submit = submits.reduce((best, time) => (Math.abs(time - beep) < Math.abs(best - beep) ? time : best), Infinity);
        return Math.abs(beep - submit) < 500 ? [beep - submit] : [];
      });
      return `${name}: ${errors.length} beeps, after their submit returned by ${spread(errors)}`;
    });

    const missing = numbers.reduce((sum, number, index) => sum + (index ? Math.max(0, number - numbers[index - 1] - 1) : 0), 0);
    const replaced = Number(report.counters.replaced ?? 0); // handed over and replaced within one refresh, so never on screen
    const isInOrder = numbers.every((number, index) => !index || number > numbers[index - 1]);
    const isWhole = isInOrder && missing === replaced;
    const isClean = isWhole && !report.problems.length && numbers.length > 0;
    return {
      isClean,
      lines: [
        `${numbers.length} pictures, numbered ${numbers[0]} to ${numbers.at(-1)}`,
        ...(isWhole ? [] : [`LOSS: ${missing} numbers missing, ${jumps.length} jumps: ${jumps.slice(0, 10).join(", ")}`]),
        ...(isWhole ? [missing ? `Every number is there in order, except ${missing} that never reached the screen.` : "Every number is there, once and in order."] : []),
        ...report.problems.map((problem) => `LOSS: ${problem}`),
        `Pictures the test app itself showed late: ${eventsOf("late").size}`,
        `Flash in the MP4 against the app's log: ${spread(flashErrors)}`,
        ...soundLines,
        `Counters: ${JSON.stringify(report.counters)}`,
      ],
    };
  } finally {
    rmSync(work, { recursive: true });
  }
};
