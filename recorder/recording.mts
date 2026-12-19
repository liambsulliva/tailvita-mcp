import { createReadStream, existsSync, readdirSync } from "node:fs";
import { join } from "node:path";

export const RecordType = { session: 1, video: 2, audio: 3, stats: 4, end: 5 } as const;
export const FLAG_KEY = 1;
export const FLAG_REPEAT = 2;
const MAGIC = 0x31525654; // "TVR1"
const HEADER_BYTES = 40;
const LARGEST_PAYLOAD = 8 * 1024 * 1024;

export interface TapeRecord {
  type: number;
  port: number;
  flags: number;
  sequence: number;
  timeUs: number;
  a: number;
  b: number;
  c: number;
  d: number;
  payload: Buffer;
}

export type Settings = Record<string, string>;

export interface Damage {
  part: string;
  offset: number;
  reason: string;
}

export interface Report {
  session: Settings;
  counters: Settings;
  ending: string; // why the recording ended, or "cut off" without an end record
  parts: number;
  pictures: number;
  repeats: number;
  audioBlocks: number;
  lostRecords: number;
  lostPictures: number;
  damage: Damage[];
  problems: string[];
}

// what each loss counter of the device means, none of which may be above zero
const LOSSES: Record<string, string> = {
  missed_refreshes: "screen refreshes the recorder slept through",
  pauses: "stops of the whole app, such as a visit to the home screen",
  no_slot: "pictures skipped because the encoder was behind",
  skipped: "pictures the app replaced before they were taken",
  convert_failed: "pictures the converter refused",
  encode_failed: "pictures the encoder refused",
  torn: "pictures the app replaced while they were copied",
  lost_flips: "pictures the app showed while the recorder was late",
  refused_records: "records that didn't fit in memory",
  audio_unknown: "sound buffers of an unknown kind",
};

export const parseSettings = (text: string): Settings =>
  Object.fromEntries(
    text
      .split("\n")
      .filter((line) => line.includes("="))
      .map((line) => [line.slice(0, line.indexOf("=")), line.slice(line.indexOf("=") + 1)]),
  );

export const listParts = (folder: string) => {
  const parts = existsSync(folder) ? readdirSync(folder).filter((name) => /^part-\d+\.tvr$/.test(name)) : [];
  if (!parts.length) throw new Error(`${folder} has no part-0001.tvr, so it isn't a recording.`);
  return parts.sort().map((name) => join(folder, name));
};

//* yields every whole record of every part, and notes where a part is cut off or damaged
export async function* readRecords(folder: string, damage: Damage[] = []): AsyncGenerator<TapeRecord> {
  for (const part of listParts(folder)) {
    let waiting = Buffer.alloc(0);
    let offset = 0;
    let isBroken = false;
    for await (const chunk of createReadStream(part, { highWaterMark: 1024 * 1024 })) {
      waiting = waiting.length ? Buffer.concat([waiting, chunk as Buffer]) : (chunk as Buffer);
      let at = 0;
      while (waiting.length - at >= HEADER_BYTES) {
        const bytes = waiting.readUInt32LE(at + 8);
        if (waiting.readUInt32LE(at) !== MAGIC || bytes > LARGEST_PAYLOAD) {
          damage.push({ part, offset: offset + at, reason: "not a record" });
          isBroken = true;
          break;
        }
        if (waiting.length - at < HEADER_BYTES + bytes) break;
        yield {
          type: waiting[at + 4],
          port: waiting[at + 5],
          flags: waiting.readUInt16LE(at + 6),
          sequence: waiting.readUInt32LE(at + 12),
          timeUs: Number(waiting.readBigUInt64LE(at + 16)),
          a: waiting.readUInt32LE(at + 24),
          b: waiting.readUInt32LE(at + 28),
          c: waiting.readUInt32LE(at + 32),
          d: waiting.readUInt32LE(at + 36),
          payload: waiting.subarray(at + HEADER_BYTES, at + HEADER_BYTES + bytes),
        };
        at += HEADER_BYTES + bytes;
      }
      if (isBroken) break;
      waiting = waiting.subarray(at);
      offset += at;
    }
    if (!isBroken && waiting.length) damage.push({ part, offset, reason: "cut off" });
  }
}

//* follows the records and reports every loss they show
export const createInspector = () => {
  const report: Report = {
    session: {}, counters: {}, ending: "cut off", parts: 0, pictures: 0, repeats: 0, audioBlocks: 0,
    lostRecords: 0, lostPictures: 0, damage: [], problems: [],
  };
  let nextSequence = 0;
  let nextPicture = 0;

  const take = (record: TapeRecord) => {
    report.lostRecords += Math.max(0, record.sequence - nextSequence);
    nextSequence = record.sequence + 1;
    if (record.type === RecordType.session) {
      report.parts++;
      report.session = parseSettings(record.payload.toString());
    } else if (record.type === RecordType.video) {
      report.lostPictures += Math.max(0, record.b - nextPicture);
      nextPicture = record.b + 1;
      report.pictures++;
      if (record.flags & FLAG_REPEAT) report.repeats++;
    } else if (record.type === RecordType.audio) {
      report.audioBlocks++;
    } else if (record.type === RecordType.stats || record.type === RecordType.end) {
      report.counters = parseSettings(record.payload.toString());
      if (record.type === RecordType.end) report.ending = report.counters.state;
    }
  };

  const finish = (): Report => {
    const { counters, damage, lostRecords, lostPictures, pictures, ending } = report;
    report.problems = [
      ...Object.entries(LOSSES)
        .filter(([name]) => Number(counters[name] ?? 0) > 0)
        .map(([name, meaning]) => `${counters[name]} ${meaning} (${name})`),
      ...(lostRecords ? [`${lostRecords} records missing from the file`] : []),
      ...(lostPictures ? [`${lostPictures} pictures missing from the file`] : []),
      ...damage.map(({ part, offset, reason }) => `${part} is damaged at byte ${offset}: ${reason}`),
      ...(pictures ? [] : ["no pictures"]),
      ...(["stopped", "cut off"].includes(ending) ? [] : [`the recorder ended by itself: ${ending}`]),
    ];
    return report;
  };

  return { report, take, finish };
};

export const inspect = async (folder: string) => {
  const inspector = createInspector();
  for await (const record of readRecords(folder, inspector.report.damage)) inspector.take(record);
  return inspector.finish();
};

const STEPS = [
  7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118,
  130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060,
  1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484,
  7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX_MOVES = [-1, -1, -1, -1, 2, 4, 6, 8];

//* decodes one block of IMA ADPCM into interleaved 16-bit samples
export const decodeSound = (payload: Buffer, frames: number, channels: number, gains: number[]) => {
  const samples = Buffer.alloc(frames * channels * 2);
  const channelBytes = 4 + Math.ceil(frames / 2);
  for (let channel = 0; channel < channels; channel++) {
    const start = channel * channelBytes;
    let predictor = payload.readInt16LE(start);
    let index = payload[start + 2];
    for (let frame = 0; frame < frames; frame++) {
      const code = (payload[start + 4 + (frame >> 1)] >> (frame % 2 ? 4 : 0)) & 15;
      const step = STEPS[index];
      const move = (step >> 3) + (code & 4 ? step : 0) + (code & 2 ? step >> 1 : 0) + (code & 1 ? step >> 2 : 0);
      predictor = Math.max(-32768, Math.min(32767, predictor + (code & 8 ? -move : move)));
      index = Math.max(0, Math.min(88, index + INDEX_MOVES[code & 7]));
      samples.writeInt16LE(Math.round(predictor * gains[channel]), (frame * channels + channel) * 2);
    }
  }
  return samples;
};
