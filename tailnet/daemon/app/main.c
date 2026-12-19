/* Tailnet MCP (eboot.bin, the visible bubble): a small screen for the
 * background service. The main thread draws and reads the buttons, and one
 * more thread starts the service, asks for its state and sends it what the
 * buttons chose. ui.c decides what is shown.
 */
#include <psp2/ctrl.h>
#include <psp2/display.h>
#include <psp2/kernel/processmgr.h>
#include <psp2/kernel/sysmem.h>
#include <psp2/kernel/threadmgr.h>
#include <psp2/net/net.h>
#include <psp2/net/netctl.h>
#include <psp2/power.h>
#include <psp2/sysmodule.h>
#include <psp2/types.h>
#include <string.h>

#include "api.h"
#include "font.h"
#include "screen.h"
#include "start.h"
#include "ui.h"

#define POLL_MS 1000
#define STEP_MS 100
/* How long the service may take to answer after a start. */
#define START_LIMIT_MS 30000
/* How many unanswered questions in a row mean that it is gone. */
#define MISSES 3
#define APP_BODY "{\"app\":\"TVIT00013\"}"

unsigned int _newlib_heap_size_user = 1536 * 1024;

static Ui g_ui;
static SceUID g_lock;
static char g_body[2048];

static void lock(void) { sceKernelWaitSema(g_lock, 1, NULL); }
static void unlock(void) { sceKernelSignalSema(g_lock, 1); }

static int wifi_is_on(void)
{
    int state = 0;
    return sceNetCtlInetGetState(&state) >= 0 && state == SCE_NETCTL_STATE_CONNECTED;
}

static int run_command(Command cmd)
{
    switch (cmd) {
    case CMD_LOGIN:
        return api_call("POST", "/login", NULL, g_body, sizeof g_body);
    case CMD_LOGIN_CANCEL:
        return api_call("DELETE", "/login", NULL, g_body, sizeof g_body);
    case CMD_LOGOUT:
        return api_call("POST", "/logout", NULL, g_body, sizeof g_body);
    case CMD_SHARE_ON:
        return api_call("PUT", "/companion", "{\"shared\":true}", g_body, sizeof g_body);
    case CMD_SHARE_OFF:
        return api_call("PUT", "/companion", "{\"shared\":false}", g_body, sizeof g_body);
    case CMD_SETUP:
        return api_call("POST", "/setup", NULL, g_body, sizeof g_body);
    case CMD_SETUP_END:
        return api_call("DELETE", "/setup", NULL, g_body, sizeof g_body);
    case CMD_SETUP_RESTART:
        return api_call("POST", "/setup/restart", NULL, g_body, sizeof g_body);
    case CMD_STOP: {
        int status = api_call("POST", "/stop", NULL, g_body, sizeof g_body);
        for (int ms = 0; ms < 5000 && service_is_running(); ms += 250)
            sceKernelDelayThread(250 * 1000);
        return status;
    }
    case CMD_REBOOT:
        say("launcher: restarting the Vita");
        scePowerRequestColdReset();
        return 0;
    case CMD_START:
        break;
    }
    return 0;
}

/* The start, up to the service's first answer. */
static void start(void)
{
    State state;
    int status = api_call("GET", "/state", NULL, g_body, sizeof g_body);
    if (status != 200 || !state_parse(g_body, &state)) {
        StartResult r = service_start();
        lock();
        g_ui.is_update_pending = r == START_NEEDS_RESTART;
        g_ui.is_supported = r != START_UNSUPPORTED;
        if (r == START_FAILED)
            ui_service(&g_ui, SERVICE_FAILED);
        else if (r != START_OK)
            ui_service(&g_ui, SERVICE_STOPPED);
        unlock();
    }
}

static int worker(SceSize args, void *argp)
{
    int elapsed = POLL_MS, misses = 0, waited = 0;
    (void)args;
    (void)argp;
    for (;;) {
        Command cmd;
        State state;
        Service service;
        int has_cmd, status;

        lock();
        ui_wifi(&g_ui, wifi_is_on());
        has_cmd = ui_next(&g_ui, &cmd);
        unlock();
        if (has_cmd) {
            if (cmd == CMD_START) {
                start();
                waited = 0;
            } else {
                status = run_command(cmd);
                say("launcher: command %d -> %d", (int)cmd, status);
                lock();
                ui_done(&g_ui, cmd, status);
                unlock();
            }
            elapsed = POLL_MS;
            continue;
        }
        if (elapsed < POLL_MS) {
            sceKernelDelayThread(STEP_MS * 1000);
            elapsed += STEP_MS;
            continue;
        }

        lock();
        service = g_ui.service;
        unlock();
        if (service == SERVICE_STARTING || service == SERVICE_RUNNING) {
            status = api_call("GET", "/state", NULL, g_body, sizeof g_body);
            if (status == 200 && state_parse(g_body, &state)) {
                if (!state.is_user)
                    api_call("POST", "/app", APP_BODY, g_body, sizeof g_body);
                lock();
                /* With a command waiting, the answer is from before it. */
                if (!g_ui.cmd_count)
                    ui_state(&g_ui, &state, elapsed);
                unlock();
                misses = waited = 0;
            } else if (service == SERVICE_STARTING) {
                waited += elapsed;
                if (waited >= START_LIMIT_MS) {
                    say("launcher: the service didn't answer within %d s", START_LIMIT_MS / 1000);
                    lock();
                    ui_service(&g_ui, SERVICE_FAILED);
                    unlock();
                }
            } else if (++misses >= MISSES) {
                /* Ended by the system, the watchdog brings it back. */
                misses = waited = 0;
                say("launcher: the service stopped answering");
                lock();
                ui_service(&g_ui, service_is_kept() ? SERVICE_STARTING : SERVICE_STOPPED);
                unlock();
            }
        }
        elapsed = 0;
    }
    return 0;
}

/* A framebuffer for the display. Which memory a package of this kind may use
 * for one differs, so each is tried. */
static uint32_t *open_display(void)
{
    static const struct {
        SceKernelMemBlockType type;
        SceSize size;
    } kinds[] = {
        { SCE_KERNEL_MEMBLOCK_TYPE_USER_CDRAM_RW, 0x240000 },
        { SCE_KERNEL_MEMBLOCK_TYPE_USER_MAIN_PHYCONT_NC_RW, 0x300000 },
    };
    for (unsigned i = 0; i < sizeof kinds / sizeof kinds[0]; i++) {
        void *base = NULL;
        SceUID block = sceKernelAllocMemBlock("screen", kinds[i].type, kinds[i].size, NULL);
        int rc = block;
        if (block >= 0 && (rc = sceKernelGetMemBlockBase(block, &base)) >= 0) {
            SceDisplayFrameBuf fb;
            memset(base, 0, SCREEN_W * SCREEN_H * 4);
            memset(&fb, 0, sizeof fb);
            fb.size = sizeof fb;
            fb.base = base;
            fb.pitch = SCREEN_W;
            fb.pixelformat = SCE_DISPLAY_PIXELFORMAT_A8B8G8R8;
            fb.width = SCREEN_W;
            fb.height = SCREEN_H;
            rc = sceDisplaySetFrameBuf(&fb, SCE_DISPLAY_SETBUF_NEXTFRAME);
            if (rc >= 0)
                return base;
        }
        say("launcher: framebuffer %u -> %08X", i, (unsigned)rc);
        if (block >= 0)
            sceKernelFreeMemBlock(block);
    }
    return NULL;
}

static void log_memory(void)
{
    SceKernelFreeMemorySizeInfo info;
    memset(&info, 0, sizeof info);
    info.size = sizeof info;
    if (sceKernelGetFreeMemorySize(&info) >= 0)
        say("launcher: free memory: user %d KB, cdram %d KB, phycont %d KB", info.size_user / 1024,
            info.size_cdram / 1024, info.size_phycont / 1024);
}

static void open_network(void)
{
    static char pool[64 * 1024];
    SceNetInitParam init = { pool, sizeof pool, 0 };
    int rc;
    sceSysmoduleLoadModule(SCE_SYSMODULE_NET);
    rc = sceNetInit(&init);
    if (rc < 0)
        say("launcher: sceNetInit -> %08X", (unsigned)rc);
    rc = sceNetCtlInit();
    if (rc < 0)
        say("launcher: sceNetCtlInit -> %08X", (unsigned)rc);
}

int main(void)
{
    static const struct {
        unsigned mask;
        Button btn;
    } keys[] = {
        { SCE_CTRL_UP, BTN_UP },
        { SCE_CTRL_DOWN, BTN_DOWN },
        { SCE_CTRL_CROSS, BTN_CROSS },
        { SCE_CTRL_CIRCLE, BTN_CIRCLE },
    };
    static Ui now, shown;
    unsigned held = ~0u; /* what is held at the launch doesn't count */
    int is_drawn = 0;
    uint32_t *fb;
    SceUID thread;

    g_lock = sceKernelCreateSema("ui", 0, 1, 1, NULL);
    ui_init(&g_ui);
    open_network();
    fb = open_display();
    if (!font_open())
        say("launcher: the system font can't be opened");
    log_memory();
    thread = sceKernelCreateThread("worker", worker, 0x10000100, 64 * 1024, 0, 0, NULL);
    if (thread < 0 || sceKernelStartThread(thread, 0, NULL) < 0)
        say("launcher: the worker thread can't start (%08X)", (unsigned)thread);

    for (;;) {
        SceCtrlData pad;
        unsigned pressed;
        memset(&pad, 0, sizeof pad);
        sceCtrlPeekBufferPositive(0, &pad, 1);
        pressed = pad.buttons & ~held;
        held = pad.buttons;
        lock();
        for (unsigned i = 0; i < sizeof keys / sizeof keys[0]; i++)
            if (pressed & keys[i].mask)
                ui_press(&g_ui, keys[i].btn);
        now = g_ui;
        unlock();
        if (fb && (!is_drawn || memcmp(&now, &shown, sizeof now) != 0)) {
            screen_draw(fb, SCREEN_W, &now);
            shown = now;
            is_drawn = 1;
        }
        sceDisplayWaitVblankStart();
    }
}
