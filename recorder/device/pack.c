#include "pack.h"

#include <string.h>

_Static_assert(sizeof(struct pack_header) == PACK_HEADER_BYTES, "header size");

static const int16_t ima_steps[89] = {
    7,     8,     9,     10,    11,    12,    13,    14,    16,    17,    19,    21,    23,    25,    28,
    31,    34,    37,    41,    45,    50,    55,    60,    66,    73,    80,    88,    97,    107,   118,
    130,   143,   157,   173,   190,   209,   230,   253,   279,   307,   337,   371,   408,   449,   494,
    544,   598,   658,   724,   796,   876,   963,   1060,  1166,  1282,  1411,  1552,  1707,  1878,  2066,
    2272,  2499,  2749,  3024,  3327,  3660,  4026,  4428,  4871,  5358,  5894,  6484,  7132,  7845,  8630,
    9493,  10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
};
static const int8_t ima_index_moves[8] = { -1, -1, -1, -1, 2, 4, 6, 8 };

void pack_ring_init(struct pack_ring *ring, void *bytes, uint32_t size)
{
    memset(ring, 0, sizeof *ring);
    ring->bytes = bytes;
    ring->size = size;
}

uint32_t pack_ring_used(const struct pack_ring *ring)
{
    return ring->head - ring->tail;
}

static uint32_t copy_in(struct pack_ring *ring, uint32_t at, const void *bytes, uint32_t count)
{
    uint32_t offset = at & (ring->size - 1);
    uint32_t until_wrap = ring->size - offset;
    uint32_t first = count < until_wrap ? count : until_wrap;

    memcpy(ring->bytes + offset, bytes, first);
    memcpy(ring->bytes, (const uint8_t *)bytes + first, count - first);
    return at + count;
}

int pack_ring_put(struct pack_ring *ring, struct pack_header *header, const void *payload, uint32_t bytes)
{
    uint32_t used = pack_ring_used(ring);
    uint32_t total = PACK_HEADER_BYTES + bytes;
    uint32_t at = ring->head;

    header->magic = PACK_MAGIC;
    header->bytes = bytes;
    // a refused record still uses its number, so the file shows the hole
    header->sequence = ring->sequence++;
    if (total > ring->size - used) {
        ring->refused++;
        return 0;
    }
    at = copy_in(ring, at, header, PACK_HEADER_BYTES);
    at = copy_in(ring, at, payload, bytes);
    __sync_synchronize();
    ring->head = at;
    if (used + total > ring->peak)
        ring->peak = used + total;
    return 1;
}

uint32_t pack_ring_peek(const struct pack_ring *ring, uint32_t limit, const uint8_t **bytes)
{
    uint32_t waiting = limit - ring->tail;
    uint32_t offset = ring->tail & (ring->size - 1);
    uint32_t until_wrap = ring->size - offset;

    *bytes = ring->bytes + offset;
    return waiting < until_wrap ? waiting : until_wrap;
}

void pack_ring_drop(struct pack_ring *ring, uint32_t bytes)
{
    __sync_synchronize();
    ring->tail += bytes;
}

uint32_t ima_block_bytes(uint32_t frames, uint32_t channels)
{
    return channels * (4u + (frames + 1u) / 2u);
}

static uint8_t encode_sample(struct ima_state *state, int32_t sample)
{
    int32_t step = ima_steps[state->index];
    int32_t distance = sample - state->predictor;
    int32_t moved = step >> 3;
    uint8_t code = 0;

    if (distance < 0) {
        code = 8;
        distance = -distance;
    }
    for (int bit = 4; bit; bit >>= 1) {
        if (distance >= step) {
            code |= (uint8_t)bit;
            distance -= step;
            moved += step;
        }
        step >>= 1;
    }
    state->predictor += code & 8 ? -moved : moved;
    if (state->predictor > 32767)
        state->predictor = 32767;
    if (state->predictor < -32768)
        state->predictor = -32768;
    state->index += ima_index_moves[code & 7];
    if (state->index < 0)
        state->index = 0;
    if (state->index > 88)
        state->index = 88;
    return code;
}

// each channel has 4 state bytes and then its codes, with the earlier sample in the low half
void ima_encode(struct ima_state *states, const int16_t *samples, uint32_t frames, uint32_t channels, uint8_t *out)
{
    for (uint32_t channel = 0; channel < channels; channel++) {
        struct ima_state state = states[channel];
        const int16_t *in = samples + channel;

        out[0] = (uint8_t)state.predictor;
        out[1] = (uint8_t)(state.predictor >> 8);
        out[2] = (uint8_t)state.index;
        out[3] = 0;
        out += 4;
        for (uint32_t frame = 0; frame < frames; frame += 2) {
            uint8_t code = encode_sample(&state, in[0]);
            in += channels;
            if (frame + 1 < frames) {
                code |= (uint8_t)(encode_sample(&state, in[0]) << 4);
                in += channels;
            }
            *out++ = code;
        }
        states[channel] = state;
    }
}
