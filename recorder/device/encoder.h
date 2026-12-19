#ifndef RECORDER_ENCODER_H
#define RECORDER_ENCODER_H

#include "avcenc.h"

#define ENCODER_PICTURES 16 // at most, fewer when they are large

struct contiguous {
    SceUID block;
    SceUID opened;
    void *base;
    uint32_t bytes;
    const char *kind;
};

struct encoder {
    Avcenc avcenc;
    struct contiguous codec;
    struct contiguous pictures;
    uint8_t *picture[ENCODER_PICTURES];
    int picture_count;
    uintptr_t library;
    uintptr_t stream;
    uintptr_t frames;
    void *context;
    uint8_t *unit;
    uint32_t unit_bytes;
    SceUID units_block;
    int width;
    int height;
    int module;
    int has_module;
    int has_library;
    int has_encoder;
    const char *step; // the last setup step reached, for the error message
};

struct encoded {
    const uint8_t *data;
    uint32_t bytes; // 0 when no picture came out yet
    int is_key;
};

int encoder_open(struct encoder *encoder, int width, int height, int rate, int bits_per_second);
//* scales and converts RGBA pixels into a picture slot with the hardware converter
int encoder_convert(const struct encoder *encoder, int slot, const void *pixels, int pitch, int width, int height);
//* encodes a slot, or with slot -1 takes out the picture still inside. Pictures come out one call late.
int encoder_encode(struct encoder *encoder, int slot, struct encoded *out);
void encoder_close(struct encoder *encoder);

#endif
