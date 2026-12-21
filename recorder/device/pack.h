// the recording's byte format, the ring it is written through and the audio coder.
// No SDK calls, so the host tests build this too.
#ifndef RECORDER_PACK_H
#define RECORDER_PACK_H

#include <stdint.h>

#define PACK_MAGIC 0x31525654u // "TVR1"
#define PACK_HEADER_BYTES 40u

enum pack_type {
    PACK_SESSION = 1, // text settings, first in every part
    PACK_VIDEO = 2,   // one Annex B access unit
    PACK_AUDIO = 3,   // one coded buffer of one port
    PACK_STATS = 4,   // text counters
    PACK_END = 5      // text counters and the reason
};

#define PACK_FLAG_KEY 1u    // video that decodes on its own
#define PACK_FLAG_REPEAT 2u // the app was still showing the same buffer, and sound has its whole buffer size / 64 here

struct pack_header {
    uint32_t magic;
    uint8_t type;
    uint8_t port;
    uint16_t flags;
    uint32_t bytes;    // payload size
    uint32_t sequence; // counts every record, so a lost one shows
    uint64_t time_us;  // process time of the app
    uint32_t a;        // video refresh counter, or audio frames in the block
    uint32_t b;        // video picture number, or audio sample rate
    uint32_t c;        // audio channels, port type, then left and right volume, a byte each
    uint32_t d;        // microseconds the audio submit blocked, or the encoder took
};

struct pack_ring {
    uint8_t *bytes;
    uint32_t size; // a power of two
    volatile uint32_t head;
    volatile uint32_t tail;
    uint32_t sequence;
    uint32_t peak;
    uint32_t refused;
};

struct ima_state {
    int32_t predictor;
    int32_t index;
};

void pack_ring_init(struct pack_ring *ring, void *bytes, uint32_t size);
uint32_t pack_ring_used(const struct pack_ring *ring);
//* appends one record, or returns 0 when the ring is full
int pack_ring_put(struct pack_ring *ring, struct pack_header *header, const void *payload, uint32_t bytes);
//* finds the longest run of waiting bytes before "limit" that doesn't wrap
uint32_t pack_ring_peek(const struct pack_ring *ring, uint32_t limit, const uint8_t **bytes);
void pack_ring_drop(struct pack_ring *ring, uint32_t bytes);

uint32_t ima_block_bytes(uint32_t frames, uint32_t channels);
//* codes 16-bit samples as 4-bit IMA ADPCM, in blocks that each decode alone
void ima_encode(struct ima_state *states, const int16_t *samples, uint32_t frames, uint32_t channels, uint8_t *out);

#endif
