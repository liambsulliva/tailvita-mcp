// feeds records through the device's own packing code: reads 40-byte headers with their payloads
// from stdin and writes a part file to stdout. Sound arrives as plain samples and leaves coded.
#include "../device/pack.h"

#include <stdio.h>
#include <stdlib.h>

int main(int count, char **arguments)
{
    static uint8_t memory[1 << 20], payload[1 << 19], coded[1 << 18];
    struct pack_ring ring;
    struct ima_state states[256][2] = { 0 };
    struct pack_header header;
    int drain = count < 2; // any argument keeps the ring full, to show refused records

    pack_ring_init(&ring, memory, sizeof memory);
    ring.head = ring.tail = 0u - 100000; // a long recording passes 4 GB, where these start over
    while (fread(&header, sizeof header, 1, stdin) == 1) {
        const uint8_t *bytes = payload;
        if (header.bytes > sizeof payload || fread(payload, 1, header.bytes, stdin) != header.bytes)
            return 1;
        if (header.type == PACK_AUDIO) {
            uint32_t channels = header.c & 255;
            ima_encode(states[header.port], (const int16_t *)payload, header.a, channels, coded);
            bytes = coded;
            header.bytes = ima_block_bytes(header.a, channels);
        }
        pack_ring_put(&ring, &header, bytes, header.bytes);
        while (drain && pack_ring_used(&ring)) {
            uint32_t run = pack_ring_peek(&ring, ring.head, &bytes);
            fwrite(bytes, 1, run, stdout);
            pack_ring_drop(&ring, run);
        }
    }
    while (pack_ring_used(&ring)) {
        const uint8_t *bytes;
        uint32_t run = pack_ring_peek(&ring, ring.head, &bytes);
        fwrite(bytes, 1, run, stdout);
        pack_ring_drop(&ring, run);
    }
    return 0;
}
