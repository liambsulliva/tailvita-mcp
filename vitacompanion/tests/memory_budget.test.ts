// The SceShell budget follows vitacompanion-slim: a 1 MiB heap.
// Run with: node --test tests/memory_budget.test.ts
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const ROOT = new URL("../", import.meta.url);

function read(path: string): string {
  return readFileSync(new URL(path, ROOT), "utf8");
}

function cacheDefault(cmake: string, name: string): number {
  const match = new RegExp(`set\\(${name} (\\d+) CACHE STRING`).exec(cmake);
  assert.ok(match, name);
  return Number(match[1]);
}

test("defaults match the slim budget and fit the transfer slots", () => {
  const cmake = read("CMakeLists.txt");
  const pool = cacheDefault(cmake, "VITACOMPANION_POOL_SIZE");
  const buf = cacheDefault(cmake, "VITACOMPANION_FTP_BUFFER_SIZE");
  const slots = /#define FTPVITA_TRANSFER_POOL_SLOTS (\d+)U/.exec(read("vendor/libftpvita/transfer_pool.h"));
  assert.ok(slots, "FTPVITA_TRANSFER_POOL_SLOTS");
  assert.equal(pool, 1024 * 1024);
  assert.equal(buf, 64 * 1024);
  assert.ok(Number(slots[1]) * buf < pool);
  assert.ok(cmake.includes("math(EXPR VITACOMPANION_FTP_POOL_BYTES"));
});

test("sources use the knobs", () => {
  assert.ok(read("src/main.c").includes("heap_init(POOL_SIZE)"));
  assert.ok(read("src/net.c").includes("ftpvita_set_file_buf_size(FTP_BUFFER_SIZE)"));
  const mainH = read("src/main.h");
  assert.ok(mainH.includes("#define POOL_SIZE (1 * 1024 * 1024)"));
  assert.ok(mainH.includes("#define FTP_BUFFER_SIZE (64 * 1024)"));
});
