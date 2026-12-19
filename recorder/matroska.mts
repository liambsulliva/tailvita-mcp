// writes the few parts of Matroska that ffmpeg needs to take timed H.264 and PCM from a pipe
const TICK_NS = 10_000; // one timestamp step
const CLUSTER_TICKS = 25_000; // a block's time is a signed 16-bit offset from its cluster

export interface VideoTrack {
  width: number;
  height: number;
  parameterSets: Buffer[]; // SPS, then PPS
}

export interface SoundTrack {
  rate: number;
  channels: number;
}

const unsigned = (value: number) => {
  const digits = Math.max(1, Math.ceil(value.toString(16).length / 2));
  return Buffer.from(value.toString(16).padStart(digits * 2, "0"), "hex");
};

const double = (value: number) => {
  const bytes = Buffer.alloc(8);
  bytes.writeDoubleBE(value);
  return bytes;
};

const length = (bytes: number) => {
  const size = Buffer.alloc(8);
  size.writeBigUInt64BE(BigInt(bytes) | (1n << 56n));
  return size;
};

const element = (id: number, ...content: Buffer[]) => {
  const body = Buffer.concat(content);
  return Buffer.concat([unsigned(id), length(body.length), body]);
};

const openElement = (id: number) => Buffer.concat([unsigned(id), Buffer.from("01ffffffffffffff", "hex")]);

//* splits an Annex B access unit into its NAL units
export const splitUnits = (data: Buffer) => {
  const starts: number[] = [];
  for (let at = data.indexOf("\0\0\x01", 0, "latin1"); at >= 0; at = data.indexOf("\0\0\x01", at + 3, "latin1"))
    starts.push(at + 3);
  return starts.map((start, index) => {
    let end = index + 1 < starts.length ? starts[index + 1] - 3 : data.length;
    while (end > start && data[end - 1] === 0) end--; // zeros before a start code, or padding
    return data.subarray(start, end);
  });
};

const avcConfiguration = ([sps, pps]: Buffer[]) => {
  const size = (unit: Buffer) => Buffer.from([unit.length >> 8, unit.length & 255]);
  return Buffer.concat([
    Buffer.from([1, sps[1], sps[2], sps[3], 0xff, 0xe1]), size(sps), sps, Buffer.from([1]), size(pps), pps,
  ]);
};

export const matroskaHeader = (video: VideoTrack, sounds: SoundTrack[]) =>
  Buffer.concat([
    element(0x1a45dfa3, element(0x4282, Buffer.from("matroska")), element(0x4287, unsigned(4)), element(0x4285, unsigned(2))),
    openElement(0x18538067),
    element(0x1549a966, element(0x2ad7b1, unsigned(TICK_NS))),
    element(
      0x1654ae6b,
      element(
        0xae,
        element(0xd7, unsigned(1)), element(0x73c5, unsigned(1)), element(0x83, unsigned(1)), element(0x9c, unsigned(0)),
        element(0x86, Buffer.from("V_MPEG4/ISO/AVC")),
        element(0x63a2, avcConfiguration(video.parameterSets)),
        element(0xe0, element(0xb0, unsigned(video.width)), element(0xba, unsigned(video.height))),
      ),
      ...sounds.map(({ rate, channels }, index) =>
        element(
          0xae,
          element(0xd7, unsigned(index + 2)), element(0x73c5, unsigned(index + 2)), element(0x83, unsigned(2)),
          element(0x9c, unsigned(0)), element(0x86, Buffer.from("A_PCM/INT/LIT")),
          element(0xe1, element(0xb5, double(rate)), element(0x9f, unsigned(channels)), element(0x6264, unsigned(16))),
        ),
      ),
    ),
  ]);

//* returns a function that wraps one block, and starts a new cluster when the time calls for it
export const createBlockWriter = () => {
  let cluster = -1;
  return (track: number, timeUs: number, data: Buffer, isKey: boolean) => {
    const ticks = Math.max(0, Math.round((timeUs * 1000) / TICK_NS));
    const isFar = cluster < 0 || ticks - cluster > CLUSTER_TICKS || cluster - ticks > CLUSTER_TICKS;
    if (isFar) cluster = ticks;
    const head = Buffer.alloc(4);
    head[0] = 0x80 | track;
    head.writeInt16BE(ticks - cluster, 1);
    head[3] = isKey ? 0x80 : 0;
    const block = [unsigned(0xa3), length(head.length + data.length), head, data];
    return Buffer.concat(isFar ? [openElement(0x1f43b675), element(0xe7, unsigned(cluster)), ...block] : block);
  };
};

//* turns an access unit into the length-prefixed form, without the parameter sets the header has
export const packPicture = (units: Buffer[]) =>
  Buffer.concat(
    units
      .filter((unit) => ![7, 8, 9].includes(unit[0] & 31))
      .flatMap((unit) => {
        const size = Buffer.alloc(4);
        size.writeUInt32BE(unit.length);
        return [size, unit];
      }),
  );
