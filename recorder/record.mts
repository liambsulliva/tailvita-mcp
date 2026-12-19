import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, statSync, writeFileSync, writeSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { parseArgs } from "node:util";

import { convert } from "./convert.mts";
import { inspect, parseSettings, type Report, type Settings } from "./recording.mts";
import { checkPattern } from "./pattern.mts";

interface Ftp {
  close(): Promise<void>;
  retrbinary(command: string, take: (chunk: Buffer) => void): Promise<void>;
}

export interface Device {
  ftp(): Promise<Ftp>;
  ftpGetBytes(connection: Ftp, path: string, limit?: number): Promise<Buffer>;
  listDir(connection: Ftp, path: string): Promise<[string, string, number][]>;
  ftpPut(local: string, path: string): Promise<number>;
  launch(title: string): Promise<[string, string]>;
  dropRoute(): Promise<void>;
}

const DATA = "ux0:/data/screen-recorder";
const BUBBLE = "TVIT00015";
const PULL_LIMIT = 1_200_000_000; // about 10 minutes over Wi-Fi
const ACTIVE = ["recording", "waiting", "loaded"];

const USAGE = `Usage: node record.mts COMMAND

  start [--title TITLE_ID] [--name NAME] [--size WIDTHxHEIGHT] [--rate 60|30] [--bits N] [--wait S] [--delay MS]
                        record the running app; --wait waits for an app that isn't open yet
  status                what the recorder is doing, with its loss counters
  stop                  end the recording and wait until the file is closed
  list                  recordings on the memory card
  pull NAME DIR [--slow-ok]   copy a recording to DIR/NAME, keeping parts that are already there
  check DIR             read a pulled recording and report every loss
  convert DIR [FILE.mp4]      write the MP4 and a JSON report
  test [--seconds N]    open the bubble with its numbered test pattern
  test-check DIR [LOG]  look for missing pictures and late sound in a recording of the test pattern`;

const withFtp = async <Result,>(device: Device, use: (connection: Ftp) => Promise<Result>) => {
  const connection = await device.ftp();
  try {
    return await use(connection);
  } finally {
    await connection.close();
  }
};

const putText = async (device: Device, name: string, text: string) => {
  const folder = mkdtempSync(join(tmpdir(), "recorder-"));
  try {
    writeFileSync(join(folder, name), text);
    await device.ftpPut(join(folder, name), `${DATA}/${name}`);
  } finally {
    rmSync(folder, { recursive: true });
  }
};

const readStatus = (device: Device): Promise<Settings> =>
  withFtp(device, async (connection) => parseSettings((await device.ftpGetBytes(connection, `${DATA}/status`)).toString()));

const isRequestTaken = (device: Device) =>
  withFtp(device, async (connection) => !(await device.listDir(connection, DATA)).some(([, name]) => name === "request"));

const sendRequest = async (device: Device, settings: Record<string, string | number | undefined>) => {
  const lines = Object.entries(settings).filter(([, value]) => value !== undefined);
  await putText(device, "request", lines.map(([name, value]) => `${name}=${value}\n`).join(""));
  for (let attempt = 0; attempt < 5; attempt++) {
    await delay(1000);
    if (await isRequestTaken(device)) return;
  }
  throw new Error("Nothing took the request. Open the Screen Recorder bubble once after each restart of the Vita, then try again.");
};

const waitFor = async (device: Device, seconds: number, isDone: (status: Settings) => boolean) => {
  const deadline = performance.now() + seconds * 1000;
  for (;;) {
    const status = await readStatus(device);
    if (status.state === "failed") throw new Error(`The recorder failed: ${JSON.stringify(status)}`);
    if (isDone(status)) return status;
    if (performance.now() > deadline) throw new Error(`The recorder didn't get there in ${seconds} s: ${JSON.stringify(status)}`);
    await delay(1000);
  }
};

export interface StartOptions {
  title?: string;
  name?: string;
  size?: string;
  rate?: string;
  bits?: string;
  wait?: string;
  delay?: string;
}

export const buildRequest = ({ title, name, size = "640x368", rate = "60", bits, wait, delay: pause }: StartOptions, now = new Date()) => {
  const [, width, height] = (/^(\d+)x(\d+)$/.exec(size) ?? []).map(Number);
  if (!width || width % 16 || height % 16 || width < 64 || width > 960 || height < 64 || height > 576)
    throw new Error("--size takes multiples of 16, from 64x64 to 960x576, such as 640x368.");
  if (!["30", "60"].includes(rate)) throw new Error("--rate takes 30 or 60.");
  for (const [option, value] of Object.entries({ bits, wait, delay: pause }))
    if (value !== undefined && !/^\d{1,9}$/.test(value)) throw new Error(`--${option} takes a whole number.`);
  const recording = name ?? `${title ?? "app"}-${now.toISOString().slice(0, 19).replace(/[-:]/g, "").replace("T", "-")}`;
  if (!/^[\w.-]{1,60}$/.test(recording)) throw new Error("--name takes up to 60 letters, digits, dots, dashes and underscores.");
  return { command: "start", name: recording, title, width, height, rate, bits, wait, delay: pause };
};

export const start = async (device: Device, options: StartOptions) => {
  const request = buildRequest(options);
  await sendRequest(device, request);
  return waitFor(device, 20 + Number(options.wait ?? 0), ({ state, name }) => state === "recording" && name === request.name);
};

export const stop = async (device: Device) => {
  await sendRequest(device, { command: "stop" });
  return waitFor(device, 60, ({ state }) => !ACTIVE.includes(state));
};

const listRecordings = (device: Device) =>
  withFtp(device, async (connection) => {
    const found: { name: string; parts: number; bytes: number }[] = [];
    for (const [kind, name] of await device.listDir(connection, `${DATA}/recordings`)) {
      if (kind !== "d") continue;
      const parts = await device.listDir(connection, `${DATA}/recordings/${name}`);
      found.push({ name, parts: parts.length, bytes: parts.reduce((sum, [, , size]) => sum + size, 0) });
    }
    return found;
  });

export const pull = async (device: Device, name: string, folder: string, isSlowOk: boolean, report: (line: string) => void) => {
  const remote = `${DATA}/recordings/${name}`;
  const local = resolve(folder, name);
  const parts = (await withFtp(device, (connection) => device.listDir(connection, remote))).filter(([, file]) => file.endsWith(".tvr"));
  if (!parts.length) throw new Error(`${remote} has no parts. "list" shows the recordings.`);
  const isHere = (file: string, size: number) => existsSync(join(local, file)) && statSync(join(local, file)).size === size;
  const missing = parts.filter(([, file, size]) => !isHere(file, size));
  const bytes = missing.reduce((sum, [, , size]) => sum + size, 0);
  if (bytes > PULL_LIMIT && !isSlowOk)
    throw new Error(
      `${(bytes / 1e9).toFixed(1)} GB takes more than 10 minutes over Wi-Fi. Copy data/screen-recorder/recordings/${name} ` +
        "over USB and convert that folder, or add --slow-ok.",
    );
  mkdirSync(local, { recursive: true });
  for (const [, file, size] of missing) {
    const began = performance.now();
    const output = openSync(join(local, file), "w");
    try {
      await withFtp(device, (connection) =>
        connection.retrbinary(`RETR /${remote}/${file}`, (chunk) => {
          for (let at = 0; at < chunk.length; ) at += writeSync(output, chunk, at);
        }),
      );
    } finally {
      closeSync(output);
    }
    if (!isHere(file, size)) throw new Error(`${file} arrived with the wrong size. Run the pull again.`);
    report(`${file}: ${size} bytes in ${((performance.now() - began) / 1000).toFixed(1)} s`);
  }
  return local;
};

const summarize = (report: Report) => [
  `${report.pictures} pictures (${report.repeats} of a still screen), ${report.audioBlocks} sound blocks, ` +
    `${report.parts} parts, ended: ${report.ending}`,
  ...(report.problems.length ? report.problems.map((problem) => `LOSS: ${problem}`) : ["No picture or sound was lost."]),
];

const main = async (argv: string[]) => {
  const { values, positionals } = parseArgs({
    args: argv,
    allowPositionals: true,
    options: {
      title: { type: "string" }, name: { type: "string" }, size: { type: "string" }, rate: { type: "string" },
      bits: { type: "string" }, wait: { type: "string" }, delay: { type: "string" }, seconds: { type: "string" },
      "slow-ok": { type: "boolean" },
    },
  });
  const [command, ...operands] = positionals;
  const print = (line: string) => process.stdout.write(line + "\n");
  const finish = (report: Report) => {
    summarize(report).forEach(print);
    process.exitCode = report.problems.length ? 1 : 0;
  };

  if (command === "check" && operands.length === 1) return finish(await inspect(operands[0]));
  if (command === "convert" && operands.length >= 1 && operands.length <= 2) {
    const output = operands[1] ?? `${resolve(operands[0])}.mp4`;
    const report = await convert(operands[0], output);
    print(`${output}, where 0 s is process time ${report.zeroIsProcessTimeUs} us`);
    return finish(report);
  }
  if (command === "test-check" && operands.length >= 1 && operands.length <= 2) {
    const result = await checkPattern(operands[0], operands[1] && readFileSync(operands[1], "utf8"));
    result.lines.forEach(print);
    process.exitCode = result.isClean ? 0 : 1;
    return;
  }

  const { Vita } = await import(join(homedir(), ".dotagents/bin/vita.mts"));
  const device = new Vita() as Device;
  try {
    if (command === "start" && !operands.length) print(JSON.stringify(await start(device, values), null, 2));
    else if (command === "stop" && !operands.length) print(JSON.stringify(await stop(device), null, 2));
    else if (command === "status" && !operands.length) print(JSON.stringify(await readStatus(device), null, 2));
    else if (command === "list" && !operands.length)
      (await listRecordings(device)).forEach(({ name, parts, bytes }) => print(`${name}  ${parts} parts  ${bytes} bytes`));
    else if (command === "pull" && operands.length === 2 && operands[0] === basename(operands[0]))
      print(await pull(device, operands[0], operands[1], Boolean(values["slow-ok"]), print));
    else if (command === "test" && !operands.length) {
      await putText(device, "test", `seconds=${Number(values.seconds ?? 60)}\n`);
      print((await device.launch(BUBBLE)).join(" "));
    } else throw new Error(USAGE);
  } finally {
    await device.dropRoute();
  }
};

if (import.meta.main)
  await main(process.argv.slice(2)).catch((error: Error) => {
    process.stderr.write(error.message + "\n");
    process.exitCode = 2;
  });
