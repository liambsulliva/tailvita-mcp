// the Recorder Test app: loads the recorder as any app would, then draws a numbered picture at every refresh and plays beeps, with the times of both in a log.
// The check on the computer finds a lost picture by its number.
#include "paths.h"
#include "text.h"

#include <psp2/audioout.h>
#include <psp2/display.h>
#include <psp2/io/fcntl.h>
#include <psp2/kernel/modulemgr.h>
#include <psp2/kernel/processmgr.h>
#include <psp2/kernel/sysmem.h>
#include <psp2/kernel/threadmgr.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define WIDTH 960
#define HEIGHT 544
#define BUFFERS 3
#define TEST_BITS 20 // the picture number, drawn as black and white cells along the top
#define TEST_CELL_WIDTH 48
#define TEST_CELL_HEIGHT 48
#define TEST_FLASH_PICTURES 120 // a white band and a beep start together this often
#define TEST_FLASH_LENGTH 6
#define SCENE_WIDTH 2048
#define BAND_TOP 496
#define LOG_BYTES (1024 * 1024)

struct beeper {
    const char *name;
    int type, frames, rate, tone;
};

static const struct beeper beepers[] = {
    { "music", SCE_AUDIO_OUT_PORT_TYPE_BGM, 2048, 44100, 880 },
    { "voice", SCE_AUDIO_OUT_PORT_TYPE_VOICE, 512, 48000, 1760 },
};
static volatile int flashes, is_done;
static char *log_text;
static volatile int log_length;
static SceUID log_lock;

static void note(const char *kind, int number, uint64_t time_us)
{
    sceKernelLockMutex(log_lock, 1, NULL);
    if (log_length < LOG_BYTES - 64)
        log_length += snprintf(log_text + log_length, 64, "%s %d %llu\n", kind, number, (unsigned long long)time_us);
    sceKernelUnlockMutex(log_lock, 1);
}

static int beep_thread(SceSize size, void *arguments)
{
    const struct beeper *beeper = *(const struct beeper **)arguments;
    static int16_t samples[2][2][2048 * 2];
    int which = beeper - beepers, side = 0, heard = 0, left = 0, at = 0;
    int port = sceAudioOutOpenPort(beeper->type, beeper->frames, beeper->rate, SCE_AUDIO_OUT_MODE_STEREO);

    while (!is_done) {
        int16_t *out = samples[which][side ^= 1];
        int starts = flashes != heard;
        if (starts) {
            heard = flashes;
            left = beeper->rate / 10;
            at = 0;
        }
        for (int frame = 0; frame < beeper->frames; frame++) {
            int value = 0;
            if (left > 0) {
                value = (int)(12000 * cosf(6.2831853f * beeper->tone * at++ / beeper->rate));
                left--;
            }
            out[frame * 2] = out[frame * 2 + 1] = value;
        }
        sceAudioOutOutput(port, out);
        if (starts)
            note(beeper->name, heard, sceKernelGetProcessTimeWide());
    }
    sceAudioOutReleasePort(port);
    return sceKernelExitDeleteThread(0);
}

static int log_thread(SceSize size, void *arguments)
{
    SceUID file = sceIoOpen(TEST_LOG_PATH, SCE_O_WRONLY | SCE_O_CREAT | SCE_O_TRUNC, 0666);
    int written = 0;

    for (int is_last = 0; !is_last;) {
        sceKernelDelayThread(2 * 1000 * 1000);
        is_last = is_done;
        int length = log_length;
        if (length > written)
            sceIoWrite(file, log_text + written, length - written);
        written = length;
    }
    sceIoClose(file);
    return sceKernelExitThread(0);
}

static uint32_t *make_scene(void)
{
    uint32_t *scene = malloc(SCENE_WIDTH * HEIGHT * 4);
    for (int y = 0; y < HEIGHT; y++)
        for (int x = 0; x < SCENE_WIDTH; x++) {
            int in_tile = ((x / 64) ^ (y / 64)) & 1;
            int wave = (int)(40 * sinf(x * 6.2831853f / 256) * cosf(y * 0.05f));
            int grain = rand() % 24;
            scene[y * SCENE_WIDTH + x] = 0xFF000000u | (uint32_t)(in_tile ? 150 + wave + grain : 60 + grain) << 16 |
                                         (uint32_t)(90 + wave + grain) << 8 | (uint32_t)((x * 200 / SCENE_WIDTH) + grain);
        }
    return scene;
}

static void fill(uint32_t *pixels, int left, int top, int width, int height, uint32_t color)
{
    for (int y = top; y < top + height; y++)
        for (int x = left; x < left + width; x++)
            pixels[y * WIDTH + x] = color;
}

static void draw(uint32_t *pixels, const uint32_t *scene, int number)
{
    int shift = number * 4 % (SCENE_WIDTH - WIDTH);

    for (int y = TEST_CELL_HEIGHT; y < BAND_TOP; y++)
        memcpy(pixels + y * WIDTH, scene + y * SCENE_WIDTH + shift, WIDTH * 4);
    for (int bit = 0; bit < TEST_BITS; bit++)
        fill(pixels, bit * TEST_CELL_WIDTH, 0, TEST_CELL_WIDTH, TEST_CELL_HEIGHT,
             number >> bit & 1 ? 0xFFFFFFFF : 0xFF000000);
    fill(pixels, 0, BAND_TOP, WIDTH, HEIGHT - BAND_TOP,
         number % TEST_FLASH_PICTURES < TEST_FLASH_LENGTH ? 0xFFFFFFFF : 0xFF000000);
}

//* keeps one CPU busy at the highest priority now and then, as a sound thread does while it decodes
static int busy_thread(SceSize size, void *arguments)
{
    const int *busy_ms = arguments;

    while (!is_done) {
        sceKernelDelayThread((700 + rand() % 600) * 1000);
        uint64_t until = sceKernelGetProcessTimeWide() + *busy_ms * 1000;
        while (sceKernelGetProcessTimeWide() < until)
            ;
    }
    return sceKernelExitThread(0);
}

static void draw_test_pattern(int seconds, int refreshes, int busy_ms)
{
    uint32_t *buffers;
    const struct beeper *arguments[2] = { &beepers[0], &beepers[1] };
    SceUID block = sceKernelAllocMemBlock("test_screen", SCE_KERNEL_MEMBLOCK_TYPE_USER_CDRAM_RW,
                                          (WIDTH * HEIGHT * 4 * BUFFERS + 0x3FFFF) & ~0x3FFFF, NULL);
    uint32_t *scene = make_scene();
    uint64_t end = sceKernelGetProcessTimeWide() + (uint64_t)seconds * 1000000;

    sceKernelGetMemBlockBase(block, (void **)&buffers);
    log_text = malloc(LOG_BYTES);
    log_lock = sceKernelCreateMutex("test_log", 0, 0, NULL);
    SceUID logger = sceKernelCreateThread("test_log", log_thread, 160, 0x4000, 0, 0, NULL);
    sceKernelStartThread(logger, 0, NULL);
    for (int which = 0; which < 2; which++) {
        SceUID thread = sceKernelCreateThread("test_beep", beep_thread, 64, 0x4000, 0, 0, NULL);
        sceKernelStartThread(thread, sizeof arguments[which], &arguments[which]);
    }

    for (int cpu = 1; busy_ms && cpu <= 2; cpu++) {
        SceUID thread = sceKernelCreateThread("test_busy", busy_thread, 64, 0x4000, 0, SCE_KERNEL_CPU_MASK_USER_0 << cpu, NULL);
        sceKernelStartThread(thread, sizeof busy_ms, &busy_ms);
    }

    draw(buffers, scene, 0);
    sceDisplayWaitVblankStart();
    uint16_t last_refresh = sceDisplayGetVcount();
    uint64_t refresh_start = sceKernelGetProcessTimeWide();
    for (int number = 0; sceKernelGetProcessTimeWide() < end; number++) {
        uint32_t *pixels = buffers + number % BUFFERS * WIDTH * HEIGHT;
        SceDisplayFrameBuf shown = { sizeof shown, pixels, WIDTH, SCE_DISPLAY_PIXELFORMAT_A8B8G8R8, WIDTH, HEIGHT };
        uint32_t *next = buffers + (number + 1) % BUFFERS * WIDTH * HEIGHT;
        // a game hands over its next picture at any moment, and just after or just before a refresh is the hardest to record
        uint16_t handed_over;
        if (number % TEST_FLASH_PICTURES == 0 || rand() % 2) {
            sceKernelDelayThread(rand() % 4 * 500);
            handed_over = sceDisplayGetVcount();
            sceDisplaySetFrameBuf(&shown, SCE_DISPLAY_SETBUF_NEXTFRAME);
            draw(next, scene, number + 1);
        } else {
            draw(next, scene, number + 1);
            uint64_t handover = refresh_start + 16500 + rand() % 300;
            while (sceKernelGetProcessTimeWide() < handover)
                ;
            handed_over = sceDisplayGetVcount();
            sceDisplaySetFrameBuf(&shown, SCE_DISPLAY_SETBUF_NEXTFRAME);
        }
        // a refresh that started during the call counts, so the next picture follows at once, as in vitaGL
        while (sceDisplayGetVcount() == handed_over)
            sceDisplayWaitVblankStart();
        uint64_t now = sceKernelGetProcessTimeWide();
        for (int waited = 1; waited < refreshes; waited++)
            sceDisplayWaitVblankStart();
        uint16_t refresh = sceDisplayGetVcount();
        refresh_start = sceKernelGetProcessTimeWide();
        if ((uint16_t)(refresh - last_refresh) != refreshes)
            note("late", number, now);
        last_refresh = refresh;
        if (number % TEST_FLASH_PICTURES == 0) {
            note("flash", number, now);
            flashes++;
        }
    }
    is_done = 1;
    sceKernelWaitThreadEnd(logger, NULL, NULL);
}

int main(void)
{
    char settings[64] = "";

    sceKernelLoadStartModule("app0:recorder_app.suprx", 0, NULL, 0, NULL, NULL);
    take_text(TEST_PATH, settings, sizeof settings);
    draw_test_pattern(read_number(settings, "seconds", 60), read_number(settings, "fps", 60) == 30 ? 2 : 1,
                      read_number(settings, "busy", 0));
    sceKernelExitProcess(0);
    return 0;
}
