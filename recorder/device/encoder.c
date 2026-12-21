#include "encoder.h"

#include <psp2/kernel/clib.h>
#include <psp2/kernel/sysmem.h>
#include <psp2/sysmodule.h>

#define CODEC_ALIGNMENT 0x40000u
#define MEGABYTE 0x100000u
#define VIDEO_MEMORY (15 * MEGABYTE / 2) // the app leaves 8 MB free
#define FEWEST_PICTURES 6
#define NOMINAL_RATE 30 // the encoder refuses a higher declared rate, but takes pictures faster
#define OUT_OF_MEMORY ((int)0x80F80001)
#define ROUND_UP(value, step) (((value) + (step) - 1) & ~((step) - 1))

static const struct {
    const char *name;
    SceKernelMemBlockType type;
    uint32_t step;
} memory_kinds[] = {
    { "cdram", SCE_KERNEL_MEMBLOCK_TYPE_USER_CDRAM_RW, 0x40000 },
    { "phycont", SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_NC_RW, MEGABYTE },
    { "main", SCE_KERNEL_MEMBLOCK_TYPE_USER_RW_UNCACHE, MEGABYTE },
};

//* takes memory the codec engine can use, which must be in one physical piece
static int take_contiguous(struct contiguous *memory, uint32_t bytes)
{
    int last_error = OUT_OF_MEMORY;

    for (int kind = 0; kind < 3; kind++) {
        SceKernelAllocMemBlockOpt options = { 0 };
        uint32_t size = ROUND_UP(bytes, memory_kinds[kind].step);
        SceUID block, opened;
        void *base = NULL;

        options.size = sizeof options;
        options.attr = SCE_KERNEL_ALLOC_MEMBLOCK_ATTR_HAS_ALIGNMENT;
        options.alignment = memory_kinds[kind].step;
        block = sceKernelAllocMemBlock("recorder_codec", memory_kinds[kind].type, size, &options);
        if (block < 0) {
            last_error = block;
            continue;
        }
        sceKernelGetMemBlockBase(block, &base);
        opened = sceCodecEngineOpenUnmapMemBlock(base, size);
        if (opened < 0) {
            last_error = opened;
            sceKernelFreeMemBlock(block);
            continue;
        }
        *memory = (struct contiguous){ block, opened, base, size, memory_kinds[kind].name };
        return 0;
    }
    return last_error;
}

static void release_contiguous(struct contiguous *memory)
{
    if (memory->opened > 0)
        sceCodecEngineCloseUnmapMemBlock(memory->opened);
    if (memory->block > 0)
        sceKernelFreeMemBlock(memory->block);
    sceClibMemset(memory, 0, sizeof *memory);
}

static AvcencSettings settings_for(int width, int height, int rate, int bits_per_second)
{
    AvcencSettings settings = {
        .profile = 66,
        .level = 31,
        .options = { 1, 2 }, // 2 repeats the parameter sets before each key picture
        .pitch = width,
        .coded_width = width,
        .coded_height = height,
        .width = width,
        .height = height,
        .streams = 1,
        .rate_control = { 10000000, 12000000 },
        .coding = { 0x10 },
        .slices = 1,
        .color = { 1, 0, 2, 0, 1, 6, 6, 6 }, // BT.601, limited range
    };
    uint32_t per_nominal_second = (uint32_t)bits_per_second / rate * NOMINAL_RATE;

    settings.rate = (AvcencRate){
        .bit_rate = per_nominal_second,
        .highest_bit_rate = per_nominal_second / 5 * 6,
        .buffer_bytes = width * height * 3 / 8,
        .key_interval = rate * 2,
        .ticks = 1000,
        .time_scale = 2 * NOMINAL_RATE * 1000,
    };
    return settings;
}

int encoder_open(struct encoder *encoder, int width, int height, int rate, int bits_per_second)
{
    AvcencSettings settings = settings_for(width, height, rate, bits_per_second);
    AvcencLibrary library = { .size = 0x14, .width = width, .height = height, .encoders = 1, .streams = 1 };
    AvcencLibraryMemory library_memory = { 0 };
    AvcencRate change = { .key_interval = settings.rate.key_interval };
    AvcencMemory needs = { 0 };
    uint32_t library_bytes = 0;
    uint32_t picture_bytes = ROUND_UP(width * height * 3 / 2, 0x1000);
    int result;

    sceClibMemset(encoder, 0, sizeof *encoder);
    encoder->width = width;
    encoder->height = height;
    encoder->step = "load";
    // the system refuses the first one to safe apps, and the second brings the same encoder along
    encoder->module = SCE_SYSMODULE_AVCDEC;
    result = sceSysmoduleLoadModule(encoder->module);
    if (result < 0) {
        encoder->module = SCE_SYSMODULE_MP4_RECORDER;
        result = sceSysmoduleLoadModule(encoder->module);
    }
    if (result < 0)
        return result;
    encoder->has_module = 1;

    encoder->step = "query";
    result = sceVideoencQueryMemSize(AVCENC_TYPE, NULL, &library, &library_bytes);
    if (result < 0)
        return result;
    result = sceAvcencQueryEncoderMemSizeInternal(AVCENC_TYPE, &settings, &needs);
    if (result < 0)
        return result;
    encoder->unit_bytes = needs.unit;

    encoder->step = "codec_memory";
    // the codec engine keeps its own heap data in the block, hence the extra megabyte
    result = take_contiguous(&encoder->codec, ROUND_UP(library_bytes, CODEC_ALIGNMENT) +
                                                  ROUND_UP(needs.stream, CODEC_ALIGNMENT) +
                                                  ROUND_UP(needs.frames, CODEC_ALIGNMENT) + MEGABYTE);
    if (result < 0)
        return result;
    encoder->library = sceCodecEngineAllocMemoryFromUnmapMemBlock(encoder->codec.opened, library_bytes, CODEC_ALIGNMENT);
    encoder->stream = sceCodecEngineAllocMemoryFromUnmapMemBlock(encoder->codec.opened, needs.stream, CODEC_ALIGNMENT);
    encoder->frames = sceCodecEngineAllocMemoryFromUnmapMemBlock(encoder->codec.opened, needs.frames, CODEC_ALIGNMENT);
    if (!encoder->library || !encoder->stream || !encoder->frames)
        return OUT_OF_MEMORY;

    encoder->step = "picture_memory";
    // the more pictures can wait, the longer the encoder may be held up before one is lost
    encoder->picture_count = (VIDEO_MEMORY - encoder->codec.bytes) / picture_bytes;
    if (encoder->picture_count > ENCODER_PICTURES)
        encoder->picture_count = ENCODER_PICTURES;
    if (encoder->codec.bytes >= VIDEO_MEMORY || encoder->picture_count < FEWEST_PICTURES)
        encoder->picture_count = FEWEST_PICTURES;
    result = take_contiguous(&encoder->pictures, picture_bytes * encoder->picture_count);
    if (result < 0)
        return result;
    // the pictures only had to pass the check, the app still writes to them
    sceCodecEngineCloseUnmapMemBlock(encoder->pictures.opened);
    encoder->pictures.opened = 0;
    for (int index = 0; index < encoder->picture_count; index++)
        encoder->picture[index] = (uint8_t *)encoder->pictures.base + index * picture_bytes;

    encoder->step = "unit_memory";
    encoder->units_block = sceKernelAllocMemBlock("recorder_unit", SCE_KERNEL_MEMBLOCK_TYPE_USER_RW,
                                                  ROUND_UP(needs.unit + AVCENC_CONTEXT_BYTES, 0x1000), NULL);
    if (encoder->units_block < 0)
        return encoder->units_block;
    sceKernelGetMemBlockBase(encoder->units_block, &encoder->context);
    encoder->unit = (uint8_t *)encoder->context + AVCENC_CONTEXT_BYTES;

    encoder->step = "library";
    library_memory.base = (void *)encoder->library;
    library_memory.bytes = library_bytes;
    result = sceVideoencInitLibraryWithUnmapMem(AVCENC_TYPE, &library_memory, NULL, &library);
    if (result < 0)
        return result;
    encoder->has_library = 1;

    encoder->step = "create";
    encoder->avcenc = (Avcenc){
        .stream = (void *)encoder->stream,
        .stream_bytes = needs.stream,
        .frames = (void *)encoder->frames,
        .frames_bytes = needs.frames,
        .context = encoder->context,
        .context_bytes = AVCENC_CONTEXT_BYTES,
    };
    result = sceAvcencCreateEncoderInternal(AVCENC_TYPE, &encoder->avcenc, &settings);
    if (result < 0)
        return result;
    encoder->has_encoder = 1;

    encoder->step = "rate";
    result = sceAvcencSetEncoderParameter(&encoder->avcenc, &change);
    if (result < 0)
        return result;
    encoder->step = "ready";
    return 0;
}

int encoder_convert(const struct encoder *encoder, int slot, const void *pixels, int pitch, int width, int height)
{
    AvcencPicture from = {
        .size = sizeof from,
        .pixels = AVCENC_PIXELS_RGBA,
        .pitch = pitch,
        .width = width & ~15,
        .height = height & ~15,
        .matrix = AVCENC_BT601,
        .planes = { (void *)pixels },
    };
    AvcencPicture to = {
        .size = sizeof to,
        .pixels = AVCENC_PIXELS_NV12,
        .pitch = encoder->width,
        .width = encoder->width,
        .height = encoder->height,
        .planes = { encoder->picture[slot], encoder->picture[slot] + encoder->width * encoder->height },
    };
    return sceAvcencCsc(&to, &from);
}

static int collect(struct encoder *encoder, int result, const AvcencUnits *units, const AvcencUnit *unit,
                   struct encoded *out)
{
    out->bytes = units->ready ? unit->count : 0;
    out->data = encoder->unit;
    out->is_key = unit->kind == AVCENC_KEY_PICTURE;
    return result;
}

int encoder_encode(struct encoder *encoder, int slot, struct encoded *out)
{
    AvcencUnit unit = { .size = sizeof unit, .bytes = encoder->unit, .count = encoder->unit_bytes };
    AvcencUnit *unit_list = &unit;
    AvcencUnits units = { 0, 1, &unit_list };

    if (slot < 0)
        return collect(encoder, sceAvcencEncodeStop(&encoder->avcenc, &units), &units, &unit, out);
    AvcencPicture picture = {
        .size = sizeof picture,
        .pixels = AVCENC_PIXELS_NV12,
        .pitch = encoder->width,
        .width = encoder->width,
        .height = encoder->height,
        .planes = { encoder->picture[slot] },
        .mode = AVCENC_ENCODE_PICTURE,
    };
    return collect(encoder, sceAvcencEncode(&encoder->avcenc, &picture, &units), &units, &unit, out);
}

void encoder_close(struct encoder *encoder)
{
    if (encoder->has_encoder)
        sceAvcencDeleteEncoder(&encoder->avcenc);
    if (encoder->has_library)
        sceVideoencTermLibrary(AVCENC_TYPE);
    if (encoder->frames)
        sceCodecEngineFreeMemoryFromUnmapMemBlock(encoder->codec.opened, encoder->frames);
    if (encoder->stream)
        sceCodecEngineFreeMemoryFromUnmapMemBlock(encoder->codec.opened, encoder->stream);
    if (encoder->library)
        sceCodecEngineFreeMemoryFromUnmapMemBlock(encoder->codec.opened, encoder->library);
    release_contiguous(&encoder->codec);
    release_contiguous(&encoder->pictures);
    if (encoder->units_block > 0)
        sceKernelFreeMemBlock(encoder->units_block);
    if (encoder->has_module)
        sceSysmoduleUnloadModule(encoder->module);
    sceClibMemset(encoder, 0, sizeof *encoder);
}
