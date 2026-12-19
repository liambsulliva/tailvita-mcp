// declarations for the hardware H.264 encoder, which VitaSDK has stubs but no header for.
// VegPlayer and the psp2 reimplementation give the same layouts, see THIRD_PARTY.md.
#ifndef RECORDER_AVCENC_H
#define RECORDER_AVCENC_H

#include <psp2/types.h>
#include <stdint.h>

#define AVCENC_TYPE 0x1002u
#define AVCENC_PIXELS_RGBA 0x00u
#define AVCENC_PIXELS_NV12 0x20u
#define AVCENC_ENCODE_PICTURE 1u
#define AVCENC_KEY_PICTURE 4
#define AVCENC_BT601 1
#define AVCENC_CONTEXT_BYTES 0x400u

typedef struct {
    uint32_t size, width, height, encoders, streams, reserved[3];
} AvcencLibrary; // "size" is 0x14
typedef struct {
    uint32_t reserved[3];
    void *base;
    uint32_t bytes;
    uint32_t reserved2[3];
} AvcencLibraryMemory;
typedef struct {
    uint32_t stream, frames, unit;
} AvcencMemory;
typedef struct {
    uint32_t handle;
    void *stream;
    uint32_t stream_bytes;
    void *frames;
    uint32_t frames_bytes;
    void *context;
    uint32_t context_bytes;
    uint32_t reserved[6];
} Avcenc;
typedef struct {
    uint32_t bit_rate, highest_bit_rate, buffer_bytes, key_interval, ticks, time_scale;
} AvcencRate;
typedef struct {
    uint8_t profile, level, options[2];
    uint32_t pitch, coded_width, coded_height, width, height, streams;
    uint32_t rate_control[2];
    uint8_t coding[4], slices, reserved[3];
    uint16_t slice_settings[2];
    AvcencRate rate;
    uint8_t color[8];
} AvcencSettings;
typedef struct {
    uint32_t size, pixels, pitch, width, height;
    uint8_t alpha, matrix, reserved[14];
    void *planes[2];
    uint32_t mode;
} AvcencPicture;
typedef struct {
    uint32_t size, times[6];
    void *bytes;
    uint32_t count;
    uint8_t units, kind, reserved[2];
} AvcencUnit;
typedef struct {
    uint32_t ready, capacity;
    AvcencUnit **units;
} AvcencUnits;

_Static_assert(sizeof(Avcenc) == 0x34, "Avcenc");
_Static_assert(sizeof(AvcencSettings) == 0x50, "AvcencSettings");
_Static_assert(sizeof(AvcencPicture) == 0x30, "AvcencPicture");
_Static_assert(sizeof(AvcencUnit) == 0x28, "AvcencUnit");

int sceVideoencQueryMemSize(uint32_t type, const void *decoder, const AvcencLibrary *library, uint32_t *bytes);
int sceVideoencInitLibraryWithUnmapMem(uint32_t type, const AvcencLibraryMemory *memory, const void *decoder,
                                       const AvcencLibrary *library);
int sceVideoencTermLibrary(uint32_t type);
int sceAvcencQueryEncoderMemSizeInternal(uint32_t type, const AvcencSettings *settings, AvcencMemory *memory);
int sceAvcencCreateEncoderInternal(uint32_t type, Avcenc *encoder, const AvcencSettings *settings);
int sceAvcencDeleteEncoder(Avcenc *encoder);
int sceAvcencSetEncoderParameter(Avcenc *encoder, const AvcencRate *rate);
int sceAvcencEncode(Avcenc *encoder, const AvcencPicture *picture, AvcencUnits *out);
int sceAvcencEncodeStop(Avcenc *encoder, AvcencUnits *out);
int sceAvcencCsc(AvcencPicture *to, const AvcencPicture *from);

SceUID sceCodecEngineOpenUnmapMemBlock(void *base, SceSize bytes);
int sceCodecEngineCloseUnmapMemBlock(SceUID block);
uintptr_t sceCodecEngineAllocMemoryFromUnmapMemBlock(SceUID block, SceSize bytes, SceSize alignment);
int sceCodecEngineFreeMemoryFromUnmapMemBlock(SceUID block, uintptr_t address);

#endif
