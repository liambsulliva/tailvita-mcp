// an app loads this module to make itself recordable: it copies the app's pictures and sound,
// codes both and writes the recording when the agent asks for one
#include "encoder.h"
#include "pack.h"
#include "paths.h"
#include "text.h"

#include <psp2/appmgr.h>
#include <psp2/audioout.h>
#include <psp2/display.h>
#include <psp2/kernel/modulemgr.h>
#include <psp2/kernel/processmgr.h>
#include <psp2/kernel/sysmem.h>
#include <psp2/kernel/threadmgr.h>
#include <psp2/rtc.h>
#include <taihen.h>

#define RING_BYTES (4u * 1024 * 1024)
#define WRITE_STEP (64u * 1024)
#define WRITE_LIMIT (256u * 1024)
#define PART_BYTES (128u * 1024 * 1024)
#define CARD_RESERVE (512ull * 1024 * 1024)
#define SYNC_US (10u * 1000 * 1000)
#define REPEAT_US (500u * 1000)
#define WRITE_TRIES 100
#define PAUSE_REFRESHES 30 // a longer gap means the system stopped the whole app
#define AUDIO_PORTS 10
#define AUDIO_FRAMES 2048
#define VOLUME_UNKNOWN 255
#define HOOKS 8
#define SCREEN_PRIORITY 64
#define ENCODER_PRIORITY 65
#define WRITER_PRIORITY 96
#define CONTROL_PRIORITY 97 // above the app's usual 160, so the app can't interrupt it while it holds the ring
#define NID_AUDIO_OUTPUT 0x02DB3F5F
#define NID_AUDIO_VOLUME 0x64167F11
#define NID_SET_FRAME_BUFFER 0x7A410B64
#define FLIPS 16 // a power of two

struct picture {
    uint64_t time_us;
    uint32_t refresh;
    uint32_t number;
    uint16_t flags;
    uint8_t slot;
};

// a picture the app handed over, which the screen shows from the refresh after "refresh"
struct flip {
    SceDisplayFrameBuf shown;
    uint16_t refresh;
};

struct audio_port {
    struct ima_state states[2];
    uint8_t volume[2];
    uint8_t coded[2 * (4 + AUDIO_FRAMES / 2)];
};

// each counter has one thread that writes it
static volatile struct {
    uint32_t pictures, repeats, encoded, skipped, flips, replaced;
    uint32_t missed_refreshes, pauses, lost_flips, no_slot, convert_failed, encode_failed, torn;
    uint32_t audio_blocks, audio_unknown, write_errors;
    uint32_t convert_us, convert_peak_us, encode_us, encode_peak_us, write_peak_us;
    uint32_t waiting_peak, last_error;
} counters;

static struct encoder encoder;
static struct pack_ring ring;
static struct audio_port audio_ports[AUDIO_PORTS];
static struct picture queue[ENCODER_PICTURES];
static volatile uint32_t queue_head, queue_tail;
static struct flip flips[FLIPS];
static volatile uint32_t flip_head, flip_tail;
static volatile int slot_busy[ENCODER_PICTURES];
static volatile int recording;   // the screen thread runs while set
static volatile int taking_flips; // the picture hook queues while set
static volatile int taking_sound; // the sound hooks add records while set
static volatile int finishing;   // the writer leaves once the ring is empty
static volatile int card_failed;
static volatile int split_waits;
static uint32_t split_at, part_start, part_number;
static SceUID ring_lock, queue_signal, ring_block;
static uint64_t written_bytes, started_us;
static char request[REQUEST_BYTES], folder[128], session[512], text[1024];
static int picture_rate, cpu_mask; // 0 lets the recorder run on every CPU the app may use
static SceUID writer, coder, screen;
static uint64_t writer_cpu_us, coder_cpu_us, screen_cpu_us;


static void put_record(struct pack_header *header, const void *payload, uint32_t bytes)
{
    sceKernelLockMutex(ring_lock, 1, NULL);
    pack_ring_put(&ring, header, payload, bytes);
    sceKernelUnlockMutex(ring_lock, 1);
}

static void put_text(int type, const char *payload)
{
    struct pack_header header = { .type = type, .time_us = sceKernelGetProcessTimeWide() };
    put_record(&header, payload, sceClibStrnlen(payload, 1024));
}

static int describe(char *out, int size, const char *state)
{
    return sceClibSnprintf(out, size,
                           "state=%s\nflips=%u\nreplaced=%u\nlost_flips=%u\npictures=%u\nrepeats=%u\n"
                           "encoded=%u\nskipped=%u\nmissed_refreshes=%u\n"
                           "pauses=%u\nno_slot=%u\nconvert_failed=%u\nencode_failed=%u\ntorn=%u\nrefused_records=%u\n"
                           "write_errors=%u\naudio_blocks=%u\naudio_unknown=%u\nconvert_us=%u\nconvert_peak_us=%u\n"
                           "encode_us=%u\nencode_peak_us=%u\nwrite_peak_us=%u\nwaiting_peak=%u\nring_peak=%u\n"
                           "parts=%u\nwritten=%llu\nlast_error=%08X\nrecorded_us=%llu\n"
                           "encoder_cpu_us=%llu\nscreen_cpu_us=%llu\nwriter_cpu_us=%llu\n",
                           state, counters.flips, counters.replaced, counters.lost_flips, counters.pictures, counters.repeats,
                           counters.encoded, counters.skipped,
                           counters.missed_refreshes, counters.pauses, counters.no_slot, counters.convert_failed,
                           counters.encode_failed, counters.torn, ring.refused, counters.write_errors,
                           counters.audio_blocks, counters.audio_unknown, counters.convert_us,
                           counters.convert_peak_us, counters.encode_us, counters.encode_peak_us,
                           counters.write_peak_us, counters.waiting_peak, ring.peak, part_number, written_bytes,
                           counters.last_error, sceKernelGetProcessTimeWide() - started_us, coder_cpu_us, screen_cpu_us,
                           writer_cpu_us);
}

static void write_status(const char *state)
{
    static char status[1280];
    int length = describe(status, sizeof status, state);
    sceClibSnprintf(status + length, sizeof status - length, "%s", session);
    write_text(STATUS_PATH, SCE_O_TRUNC, status);
}

static uint32_t running_average(uint32_t average, uint32_t value)
{
    return average ? average + ((int32_t)(value - average)) / 16 : value;
}

// the sound hooks

static int port_index(int port)
{
    int type = port >> 8;
    if (type == 0)
        return (port & 0xFF) < 8 ? port & 0xFF : -1;
    return type == 1 || type == 2 ? 7 + type : -1;
}

static void record_sound(int port, const int16_t *samples, uint64_t time_us, uint32_t blocked_us)
{
    int index = port_index(port);
    int frames = sceAudioOutGetConfig(port, SCE_AUDIO_OUT_CONFIG_TYPE_LEN);
    int rate = sceAudioOutGetConfig(port, SCE_AUDIO_OUT_CONFIG_TYPE_FREQ);
    int mode = sceAudioOutGetConfig(port, SCE_AUDIO_OUT_CONFIG_TYPE_MODE);

    if (index < 0 || frames <= 0 || rate <= 0 || mode < 0) {
        counters.audio_unknown++;
        return;
    }
    struct audio_port *state = &audio_ports[index];
    uint32_t channels = mode == SCE_AUDIO_OUT_MODE_STEREO ? 2 : 1;

    for (int done = 0; done < frames; done += AUDIO_FRAMES) {
        uint32_t count = frames - done < AUDIO_FRAMES ? frames - done : AUDIO_FRAMES;
        struct pack_header header = {
            .type = PACK_AUDIO,
            .port = index,
            .flags = frames / 64,
            .time_us = time_us + (uint64_t)done * 1000000 / rate,
            .a = count,
            .b = rate,
            .c = channels | (port >> 8) << 8 | state->volume[0] << 16 | (uint32_t)state->volume[1] << 24,
            .d = blocked_us,
        };
        ima_encode(state->states, samples + done * channels, count, channels, state->coded);
        sceKernelLockMutex(ring_lock, 1, NULL);
        if (taking_sound) {
            pack_ring_put(&ring, &header, state->coded, ima_block_bytes(count, channels));
            counters.audio_blocks++;
        }
        sceKernelUnlockMutex(ring_lock, 1);
    }
}

static int on_output(tai_hook_ref_t original, int port, const void *samples)
{
    uint64_t before = sceKernelGetProcessTimeWide();
    int result = TAI_CONTINUE(int, original, port, samples);

    if (taking_sound && samples && result >= 0) {
        uint64_t after = sceKernelGetProcessTimeWide();
        // the app may only change the buffer after this returns, so it still holds what plays
        record_sound(port, samples, after, after - before);
    }
    return result;
}

static int on_volume(tai_hook_ref_t original, int port, int channels, int *volume)
{
    int result = TAI_CONTINUE(int, original, port, channels, volume);
    int index = port_index(port);

    if (result >= 0 && volume && index >= 0)
        for (int channel = 0; channel < 2; channel++)
            if (channels & (1 << channel))
                audio_ports[index].volume[channel] = volume[channel] >> 8;
    return result;
}

// the picture hook

static int on_flip(tai_hook_ref_t original, const SceDisplayFrameBuf *shown, int sync)
{
    uint16_t refresh = sceDisplayGetVcount();

    if (!taking_flips || !shown || !shown->base)
        return TAI_CONTINUE(int, original, shown, sync);
    counters.flips++;
    if (flip_head - flip_tail >= FLIPS) {
        counters.lost_flips++;
        return TAI_CONTINUE(int, original, shown, sync);
    }
    // an immediate change shows in this refresh already
    int early = sync != SCE_DISPLAY_SETBUF_NEXTFRAME;
    struct flip *flip = &flips[flip_head % FLIPS];
    *flip = (struct flip){ *shown, refresh - early };
    __sync_synchronize();
    // queued before the call, so a refresh that starts during the call finds the picture
    flip_head++;
    __sync_synchronize();
    flip->refresh = sceDisplayGetVcount() - early;
    return TAI_CONTINUE(int, original, shown, sync);
}

static tai_hook_ref_t output_refs[HOOKS], volume_refs[HOOKS], flip_refs[HOOKS];
#define HOOKS_OF(n)                                                                                                    \
    static int output_##n(int port, const void *samples) { return on_output(output_refs[n], port, samples); }          \
    static int volume_##n(int port, int channels, int *volume)                                                         \
    {                                                                                                                  \
        return on_volume(volume_refs[n], port, channels, volume);                                                      \
    }                                                                                                                  \
    static int flip_##n(const SceDisplayFrameBuf *shown, int sync) { return on_flip(flip_refs[n], shown, sync); }
HOOKS_OF(0)
HOOKS_OF(1)
HOOKS_OF(2)
HOOKS_OF(3)
HOOKS_OF(4)
HOOKS_OF(5)
HOOKS_OF(6)
HOOKS_OF(7)
static const void *const output_hooks[HOOKS] = { output_0, output_1, output_2, output_3,
                                                 output_4, output_5, output_6, output_7 };
static const void *const volume_hooks[HOOKS] = { volume_0, volume_1, volume_2, volume_3,
                                                 volume_4, volume_5, volume_6, volume_7 };
static const void *const flip_hooks[HOOKS] = { flip_0, flip_1, flip_2, flip_3, flip_4, flip_5, flip_6, flip_7 };

//* hooks the three calls in every module of the app that imports them, and says how many did
static void install_hooks(void)
{
    static SceUID modules[128];
    SceSize count = 128;
    int outputs = 0, volumes = 0, screens = 0;
    char line[64];

    if (sceKernelGetModuleList(0xFF, modules, &count) < 0)
        return;
    for (SceSize at = 0; at < count; at++) {
        SceKernelModuleInfo info;
        sceClibMemset(&info, 0, sizeof info);
        info.size = sizeof info;
        if (sceKernelGetModuleInfo(modules[at], &info) < 0 ||
            sceClibStrncmp(info.module_name, "recorder_app", 13) == 0)
            continue;
        if (outputs < HOOKS && taiHookFunctionImport(&output_refs[outputs], info.module_name, TAI_ANY_LIBRARY,
                                                     NID_AUDIO_OUTPUT, output_hooks[outputs]) >= 0)
            outputs++;
        if (volumes < HOOKS && taiHookFunctionImport(&volume_refs[volumes], info.module_name, TAI_ANY_LIBRARY,
                                                     NID_AUDIO_VOLUME, volume_hooks[volumes]) >= 0)
            volumes++;
        if (screens < HOOKS && taiHookFunctionImport(&flip_refs[screens], info.module_name, TAI_ANY_LIBRARY,
                                                     NID_SET_FRAME_BUFFER, flip_hooks[screens]) >= 0)
            screens++;
    }
    sceClibSnprintf(line, sizeof line, "app: loaded, %d modules draw and %d play sound\n", screens, outputs);
    write_text(LOG_PATH, SCE_O_APPEND, line);
}

// the picture threads

static int free_slot(void)
{
    for (int slot = 0; slot < encoder.picture_count; slot++)
        if (!slot_busy[slot])
            return slot;
    return -1;
}

static int has_shown(const struct flip *flip, uint16_t refresh)
{
    return (int16_t)(refresh - flip->refresh) > 0;
}

static void capture(const SceDisplayFrameBuf *shown, struct picture *picture)
{
    int slot = free_slot();
    uint64_t before = sceKernelGetProcessTimeWide();

    if (slot < 0) {
        counters.no_slot++;
        return;
    }
    int result = encoder_convert(&encoder, slot, shown->base, shown->pitch, shown->width, shown->height);
    uint32_t took = sceKernelGetProcessTimeWide() - before;
    if (result < 0) {
        counters.convert_failed++;
        counters.last_error = result;
        return;
    }
    counters.convert_us = running_average(counters.convert_us, took);
    if (took > counters.convert_peak_us)
        counters.convert_peak_us = took;
    // once the next picture is on screen, the app may draw over this one
    if (flip_tail != flip_head && has_shown(&flips[flip_tail % FLIPS], sceDisplayGetVcount()))
        counters.torn++;

    slot_busy[slot] = 1;
    picture->slot = slot;
    picture->number = counters.pictures++;
    if (picture->flags & PACK_FLAG_REPEAT)
        counters.repeats++;
    queue[queue_head % ENCODER_PICTURES] = *picture;
    __sync_synchronize();
    queue_head++;
    if (queue_head - queue_tail > counters.waiting_peak)
        counters.waiting_peak = queue_head - queue_tail;
    sceKernelSignalSema(queue_signal, 1);
}

//* takes the picture that is on screen now out of the flips, or returns 0 when no new one is
static int take_flip(uint16_t refresh, SceDisplayFrameBuf *shown)
{
    uint16_t shown_since = 0;
    int is_new = 0;

    while (flip_tail != flip_head && has_shown(&flips[flip_tail % FLIPS], refresh)) {
        const struct flip *flip = &flips[flip_tail % FLIPS];
        // two in one refresh means that the screen never showed the first
        if (is_new && flip->refresh == shown_since)
            counters.replaced++;
        else if (is_new)
            counters.lost_flips++;
        *shown = flip->shown;
        shown_since = flip->refresh;
        is_new = 1;
        __sync_synchronize();
        flip_tail++;
    }
    return is_new;
}

static int screen_thread(SceSize size, void *arguments)
{
    SceDisplayFrameBuf shown = { .size = sizeof shown };
    uint64_t last_time = 0;
    uint32_t refresh = 0, last_refresh = 0;
    int waiting = 0;
    uint32_t step = 60 / picture_rate;

    sceDisplayWaitVblankStart();
    uint16_t last_count = sceDisplayGetVcount();
    // pictures from before this refresh would pile up unseen and count as lost
    taking_flips = 1;
    while (recording) {
        sceDisplayWaitVblankStart();
        uint64_t now = sceKernelGetProcessTimeWide();
        uint16_t count = sceDisplayGetVcount();
        uint16_t passed = count - last_count;

        last_count = count;
        refresh += passed;
        if (passed > PAUSE_REFRESHES)
            counters.pauses++;
        else if (passed > 1)
            counters.missed_refreshes += passed - 1;

        int is_new = take_flip(count, &shown);
        if (is_new && waiting)
            counters.skipped++;
        waiting |= is_new;
        if (waiting ? last_time && refresh - last_refresh < step : now - last_time < REPEAT_US)
            continue;
        // an app that shows one buffer all the time may not have flipped since the start
        if (!waiting && (sceDisplayGetFrameBuf(&shown, SCE_DISPLAY_SETBUF_IMMEDIATE) < 0 || !shown.base))
            continue;
        struct picture picture = { now, refresh, 0, waiting ? 0 : PACK_FLAG_REPEAT, 0 };
        last_time = now;
        last_refresh = refresh;
        waiting = 0;
        capture(&shown, &picture);
    }
    return sceKernelExitThread(0);
}

static void put_video(const struct picture *picture, const struct encoded *out, uint32_t took)
{
    struct pack_header header = {
        .type = PACK_VIDEO,
        .flags = picture->flags | (out->is_key ? PACK_FLAG_KEY : 0),
        .time_us = picture->time_us,
        .a = picture->refresh,
        .b = picture->number,
        .d = took,
    };

    sceKernelLockMutex(ring_lock, 1, NULL);
    if (out->is_key && !split_waits && ring.head - part_start > PART_BYTES) {
        struct pack_header start = { .type = PACK_SESSION, .time_us = picture->time_us };
        split_at = part_start = ring.head;
        split_waits = 1;
        pack_ring_put(&ring, &start, session, sceClibStrnlen(session, sizeof session));
    }
    if (pack_ring_put(&ring, &header, out->data, out->bytes))
        counters.encoded++;
    sceKernelUnlockMutex(ring_lock, 1);
}

static int encoder_thread(SceSize size, void *arguments)
{
    struct picture inside = { 0 };
    int has_inside = 0;

    for (;;) {
        struct encoded out = { 0 };
        sceKernelWaitSema(queue_signal, 1, NULL);
        // the last signal comes with an empty queue
        int is_last = queue_head == queue_tail;
        struct picture picture = queue[queue_tail % ENCODER_PICTURES];
        uint64_t before = sceKernelGetProcessTimeWide();
        int result = encoder_encode(&encoder, is_last ? -1 : picture.slot, &out);
        uint32_t took = sceKernelGetProcessTimeWide() - before;

        if (result < 0) {
            counters.encode_failed++;
            counters.last_error = result;
        } else if (out.bytes) {
            put_video(has_inside ? &inside : &picture, &out, took);
        }
        if (is_last)
            break;
        if (result >= 0) {
            inside = picture;
            has_inside = 1;
        }
        counters.encode_us = running_average(counters.encode_us, took);
        if (took > counters.encode_peak_us)
            counters.encode_peak_us = took;
        queue_tail++;
        __sync_synchronize();
        slot_busy[picture.slot] = 0;
    }
    return sceKernelExitThread(0);
}

// the file thread

static SceUID open_part(uint32_t number, int flags)
{
    char path[160];
    sceClibSnprintf(path, sizeof path, "%s/part-%04u.tvr", folder, number);
    return sceIoOpen(path, SCE_O_WRONLY | SCE_O_CREAT | flags, 0666);
}

//* writes all of it, opening the file again when the Vita slept and closed it
static int write_bytes(SceUID *file, uint64_t *offset, const uint8_t *bytes, uint32_t count)
{
    for (int attempt = 0; attempt < WRITE_TRIES; attempt++) {
        int result = *file < 0 ? *file : sceIoWrite(*file, bytes, count);
        if (result > 0) {
            *offset += result;
            written_bytes += result;
            bytes += result;
            count -= result;
            if (!count)
                return 1;
            continue;
        }
        counters.write_errors++;
        counters.last_error = result;
        if (*file >= 0)
            sceIoClose(*file);
        sceKernelDelayThread(100 * 1000);
        *file = open_part(part_number, 0);
        if (*file >= 0)
            sceIoLseek(*file, *offset, SCE_SEEK_SET);
    }
    return 0;
}

static int writer_thread(SceSize size, void *arguments)
{
    SceUID file = *(SceUID *)arguments;
    uint64_t offset = 0, synced = sceKernelGetProcessTimeWide();

    for (;;) {
        const uint8_t *bytes;
        int is_finishing = finishing;

        sceKernelLockMutex(ring_lock, 1, NULL);
        int has_split = split_waits;
        uint32_t limit = has_split ? split_at : ring.head;
        sceKernelUnlockMutex(ring_lock, 1);

        uint32_t count = pack_ring_peek(&ring, limit, &bytes);
        if (!count && has_split) {
            sceIoSyncByFd(file, 0);
            sceIoClose(file);
            part_number++;
            offset = 0;
            file = open_part(part_number, SCE_O_TRUNC);
            split_waits = 0;
            continue;
        }
        if (!count && is_finishing)
            break;
        if (limit - ring.tail < WRITE_STEP && !has_split && !is_finishing) {
            sceKernelDelayThread(50 * 1000);
            continue;
        }
        if (count > WRITE_LIMIT)
            count = WRITE_LIMIT;
        else if (count > WRITE_STEP)
            count &= ~(WRITE_STEP - 1);

        uint64_t before = sceKernelGetProcessTimeWide();
        if (!write_bytes(&file, &offset, bytes, count)) {
            card_failed = 1;
            break;
        }
        pack_ring_drop(&ring, count);
        uint64_t now = sceKernelGetProcessTimeWide();
        if (now - synced > SYNC_US) {
            sceIoSyncByFd(file, 0);
            synced = now = sceKernelGetProcessTimeWide();
        }
        if (now - before > counters.write_peak_us)
            counters.write_peak_us = now - before;
    }
    if (file >= 0) {
        sceIoSyncByFd(file, 0);
        sceIoClose(file);
    }
    return sceKernelExitThread(0);
}

// the control thread

static SceUID start_thread(const char *name, SceKernelThreadEntry entry, int priority, void *argument, int bytes)
{
    SceUID thread = sceKernelCreateThread(name, entry, priority, 0x10000, 0, cpu_mask, NULL);
    if (thread >= 0)
        sceKernelStartThread(thread, bytes, argument);
    return thread;
}

static void join(SceUID thread)
{
    if (thread < 0)
        return;
    sceKernelWaitThreadEnd(thread, NULL, NULL);
    sceKernelDeleteThread(thread);
}

static void report_failure(const char *step, int code)
{
    SceKernelFreeMemorySizeInfo free_memory = { .size = sizeof free_memory };
    char line[320];

    sceKernelGetFreeMemorySize(&free_memory);
    sceClibSnprintf(line, sizeof line,
                    "state=failed\nstep=%s\ncode=%08X\nfree_main=%d\nfree_cdram=%d\nfree_phycont=%d\n"
                    "codec_bytes=%u\npicture_bytes=%u\n",
                    step, code, free_memory.size_user, free_memory.size_cdram, free_memory.size_phycont,
                    encoder.codec.bytes, encoder.pictures.bytes);
    write_text(STATUS_PATH, SCE_O_TRUNC, line);
    write_text(LOG_PATH, SCE_O_APPEND, line);
}

static int has_room(void)
{
    uint64_t total = 0, free_bytes = 0;
    return sceAppMgrGetDevInfo("ux0:", &total, &free_bytes) < 0 || free_bytes > CARD_RESERVE;
}

static int describe_session(const char *name, int width, int height, int rate, int bits)
{
    SceDisplayFrameBuf shown = { .size = sizeof shown };
    SceDateTime clock = { 0 };
    char title[16] = "";

    sceDisplayGetFrameBuf(&shown, SCE_DISPLAY_SETBUF_IMMEDIATE);
    sceAppMgrAppParamGetString(0, 12, title, sizeof title);
    sceRtcGetCurrentClockUtc(&clock);
    return sceClibSnprintf(session, sizeof session,
                           "version=1\nname=%s\ntitle=%s\nwidth=%d\nheight=%d\nscreen_width=%u\nscreen_height=%u\n"
                           "rate=%d\nbits=%d\nstarted=%04u-%02u-%02uT%02u:%02u:%02uZ\nstarted_us=%llu\n"
                           "codec_memory=%s:%u\npicture_memory=%s:%u\ncpu=%s\n",
                           name, title, width, height, shown.width, shown.height, rate, bits, clock.year, clock.month,
                           clock.day, clock.hour, clock.minute, clock.second, started_us, encoder.codec.kind,
                           encoder.codec.bytes, encoder.pictures.kind, encoder.pictures.bytes, cpu_mask ? "0" : "any");
}

static void reset(void *ring_bytes)
{
    sceClibMemset((void *)&counters, 0, sizeof counters);
    sceClibMemset((void *)slot_busy, 0, sizeof slot_busy);
    pack_ring_init(&ring, ring_bytes, RING_BYTES);
    queue_head = queue_tail = 0;
    flip_tail = flip_head;
    card_failed = finishing = split_waits = 0;
    part_start = 0;
    part_number = 1;
    written_bytes = coder_cpu_us = screen_cpu_us = writer_cpu_us = 0;
}

//* how long a thread has really run, without its waits
static uint64_t cpu_time(SceUID thread)
{
    SceKernelThreadInfo info = { .size = sizeof info };
    return sceKernelGetThreadInfo(thread, &info) < 0 ? 0 : info.runClocks;
}

//* runs until a stop request, a full card or a card that stopped taking writes
static const char *wait_for_stop(void)
{
    for (int second = 1;; second++) {
        sceKernelDelayThread(1000 * 1000);
        if (second % 10 == 0)
            sceKernelPowerTick(SCE_KERNEL_POWER_TICK_DEFAULT);
        coder_cpu_us = cpu_time(coder);
        screen_cpu_us = cpu_time(screen);
        writer_cpu_us = cpu_time(writer);
        describe(text, sizeof text, "recording");
        put_text(PACK_STATS, text);
        if (second % 5 == 1)
            write_status("recording");
        if (card_failed)
            return "card_failed";
        if (second % 10 == 0 && !has_room())
            return "card_full";
        if (take_text(REQUEST_PATH, request, sizeof request) > 0) {
            char command[16];
            read_setting(request, "command", command, sizeof command);
            if (sceClibStrncmp(command, "stop", 5) == 0)
                return "stopped";
        }
    }
}

static void record(void)
{
    char name[64];
    int width = read_number(request, "width", 480);
    int height = read_number(request, "height", 272);
    int rate = read_number(request, "rate", 60) == 30 ? 30 : 60;
    int bits = read_number(request, "bits", 2500000);
    void *ring_bytes = NULL;
    SceUID file;

    if (!read_setting(request, "name", name, sizeof name))
        sceClibSnprintf(name, sizeof name, "recording-%llu", sceKernelGetProcessTimeWide());
    sceClibSnprintf(folder, sizeof folder, RECORDINGS_FOLDER "/%s", name);
    sceIoMkdir(RECORDINGS_FOLDER, 0777);
    sceIoMkdir(folder, 0777);
    session[0] = 0;

    int result = encoder_open(&encoder, width, height, rate, bits);
    if (result < 0) {
        report_failure(encoder.step, result);
        encoder_close(&encoder);
        return;
    }
    ring_block = sceKernelAllocMemBlock("recorder_ring", SCE_KERNEL_MEMBLOCK_TYPE_USER_RW, RING_BYTES, NULL);
    if (ring_block < 0) {
        report_failure("ring_memory", ring_block);
        encoder_close(&encoder);
        return;
    }
    sceKernelGetMemBlockBase(ring_block, &ring_bytes);
    reset(ring_bytes);
    file = open_part(1, SCE_O_EXCL);
    if (file < 0) {
        report_failure("file", file);
        sceKernelFreeMemBlock(ring_block);
        encoder_close(&encoder);
        return;
    }

    started_us = sceKernelGetProcessTimeWide();
    cpu_mask = read_number(request, "cpu", -1) == 0 ? SCE_KERNEL_CPU_MASK_USER_0 : 0;
    sceKernelChangeThreadCpuAffinityMask(sceKernelGetThreadId(), cpu_mask ? cpu_mask : SCE_KERNEL_CPU_MASK_USER_ALL);
    picture_rate = rate;
    describe_session(name, width, height, rate, bits);
    put_text(PACK_SESSION, session);
    queue_signal = sceKernelCreateSema("recorder_queue", 0, 0, ENCODER_PICTURES + 1, NULL);
    recording = taking_sound = 1;
    writer = start_thread("recorder_writer", writer_thread, WRITER_PRIORITY, &file, sizeof file);
    coder = start_thread("recorder_encoder", encoder_thread, ENCODER_PRIORITY, NULL, 0);
    screen = start_thread("recorder_screen", screen_thread, SCREEN_PRIORITY, NULL, 0);

    const char *reason = wait_for_stop();
    recording = taking_flips = 0;
    join(screen);
    sceKernelSignalSema(queue_signal, 1);
    join(coder);
    sceKernelLockMutex(ring_lock, 1, NULL);
    taking_sound = 0;
    sceKernelUnlockMutex(ring_lock, 1);
    describe(text, sizeof text, reason);
    put_text(PACK_END, text);
    finishing = 1;
    join(writer);
    write_status(reason);
    sceKernelDeleteSema(queue_signal);
    sceKernelFreeMemBlock(ring_block);
    encoder_close(&encoder);
}

static int control_thread(SceSize size, void *arguments)
{
    sceIoMkdir(DATA_FOLDER, 0777);
    sceClibMemset(audio_ports, 0, sizeof audio_ports);
    for (int port = 0; port < AUDIO_PORTS; port++)
        audio_ports[port].volume[0] = audio_ports[port].volume[1] = VOLUME_UNKNOWN;
    ring_lock = sceKernelCreateMutex("recorder_ring", SCE_KERNEL_ATTR_THREAD_PRIO, 0, NULL);
    install_hooks();
    write_text(STATUS_PATH, SCE_O_TRUNC, "state=ready\n");
    for (;;) {
        char command[16];
        if (take_text(REQUEST_PATH, request, sizeof request) > 0 &&
            read_setting(request, "command", command, sizeof command) && sceClibStrncmp(command, "start", 6) == 0)
            record();
        sceKernelDelayThread(1000 * 1000);
    }
    return 0;
}

int module_start(SceSize size, const void *arguments)
{
    SceUID thread = start_thread("recorder_control", control_thread, CONTROL_PRIORITY, NULL, 0);
    return thread < 0 ? SCE_KERNEL_START_FAILED : SCE_KERNEL_START_SUCCESS;
}
void _start() __attribute__((weak, alias("module_start")));

int module_stop(SceSize size, const void *arguments)
{
    return SCE_KERNEL_STOP_SUCCESS;
}
