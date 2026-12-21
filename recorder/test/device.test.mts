import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { buildRequest, pull, start, stop, type Device } from "../record.mts";

const DATA = "ux0:/data/screen-recorder";

//* a Vita whose recorder answers each request the way the device code does
const fakeVita = (react: (request: string, files: Map<string, Buffer>) => void, files = new Map<string, Buffer>()) => {
  const connection = {
    close: async () => undefined,
    retrbinary: async (command: string, take: (chunk: Buffer) => void) => take(files.get(command.slice("RETR /".length))!),
  };
  const device: Device = {
    ftp: async () => connection,
    ftpGetBytes: async (_, path) => files.get(path)!,
    listDir: async (_, path) =>
      [...files].filter(([file]) => file.startsWith(path + "/")).map(([file, bytes]) => ["-", file.slice(path.length + 1), bytes.length]),
    ftpPut: async (local, path) => {
      files.set(path, readFileSync(local));
      react(readFileSync(local, "utf8"), files);
      return 0;
    },
    launch: async () => ["", ""],
    dropRoute: async () => undefined,
  };
  return { device, files };
};

test("the request carries the size, and bad options are refused", () => {
  const request = buildRequest({}, new Date("2026-12-19T18:30:05Z"));
  assert.deepEqual([request.name, request.width, request.height, request.rate], ["recording-20261219-183005", 480, 272, "60"]);
  assert.throws(() => buildRequest({ size: "640x360" }), /multiples of 16/);
  assert.throws(() => buildRequest({ rate: "45" }), /30 or 60/);
  assert.throws(() => buildRequest({ cpu: "1" }), /any or 0/);
  assert.deepEqual([request.cpu, buildRequest({ cpu: "any" }).cpu], ["0", undefined]);
  assert.throws(() => buildRequest({ bits: "2M" }), /whole number/);
  assert.throws(() => buildRequest({ name: "../app" }), /--name/);
});

test("start waits for this recording, and stop for the closed file", async () => {
  const { device } = fakeVita((request, files) => {
    const name = /name=(.*)/.exec(request)?.[1];
    files.delete(`${DATA}/request`);
    files.set(`${DATA}/status`, Buffer.from(name ? `state=recording\nname=${name}\n` : "state=stopped\n"));
  });
  assert.equal((await start(device, { name: "one" })).name, "one");
  assert.equal((await stop(device)).state, "stopped");
});

test("a request no app takes is cancelled, so a later app doesn't start recording", async () => {
  const { device, files } = fakeVita(() => undefined);
  await assert.rejects(start(device, { wait: "1" }), /No app took the request/);
  assert.equal(String(files.get(`${DATA}/request`)), "command=cancel\n");
});

test("a failed start says why", async () => {
  const failing = (status: string) =>
    fakeVita((_, files) => {
      files.delete(`${DATA}/request`);
      files.set(`${DATA}/status`, Buffer.from(`state=failed\n${status}\n`));
    }).device;
  await assert.rejects(start(failing("step=codec_memory"), {}), /codec_memory/);
  await assert.rejects(start(failing("step=file\ncode=80010011"), {}), /already has a recording/);
});

test("pull keeps whole parts, and refuses a long copy unless told", async () => {
  const folder = mkdtempSync(join(tmpdir(), "recorder-pull-"));
  try {
    const remote = `${DATA}/recordings/one/part-000`;
    const { device } = fakeVita(() => undefined, new Map([[`${remote}1.tvr`, Buffer.from("first")], [`${remote}2.tvr`, Buffer.from("second")]]));
    const lines: string[] = [];
    await pull(device, "one", folder, false, (line) => lines.push(line));
    await pull(device, "one", folder, false, (line) => lines.push(line));
    assert.equal(lines.length, 2);
    assert.equal(readFileSync(join(folder, "one/part-0002.tvr"), "utf8"), "second");
    device.listDir = async () => [["-", "part-0001.tvr", 2e9]];
    await assert.rejects(pull(device, "one", folder, false, () => undefined), /over USB/);
  } finally {
    rmSync(folder, { recursive: true });
  }
});
