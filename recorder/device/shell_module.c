// runs in SceShell: reads the agent's requests and loads the recorder into the chosen app
#include "paths.h"
#include "text.h"

#include <psp2/appmgr.h>
#include <psp2/kernel/modulemgr.h>
#include <psp2/kernel/threadmgr.h>
#include <taihen.h>

#define SELF_NAME "recorder_shell"
#define POLL_US (250 * 1000)
#define IDLE_POLLS 4 // the request file is looked for once a second

static char request[REQUEST_BYTES];

static int copies_loaded(void)
{
    static SceUID modules[256];
    SceSize count = 256;
    int copies = 0;

    if (sceKernelGetModuleList(0xFF, modules, &count) < 0)
        return 1;
    for (SceSize at = 0; at < count; at++) {
        SceKernelModuleInfo info;
        sceClibMemset(&info, 0, sizeof info);
        info.size = sizeof info;
        if (sceKernelGetModuleInfo(modules[at], &info) >= 0 &&
            sceClibStrncmp(info.module_name, SELF_NAME, sizeof SELF_NAME) == 0)
            copies++;
    }
    return copies;
}

static void report(const char *state, const char *title, int code)
{
    char line[128];
    sceClibSnprintf(line, sizeof line, "state=%s\nstep=shell\ntitle=%s\ncode=%08X\n", state, title, code);
    write_text(STATUS_PATH, SCE_O_TRUNC, line);
    write_text(LOG_PATH, SCE_O_APPEND, line);
}

//* finds the named app, or without a name the first one that isn't part of the system or this repo
static SceUID find_app(char *title, int size)
{
    SceInt32 apps[12];
    SceUID process = -1;

    if (title[0])
        return sceAppMgrGetIdByName(&process, title) >= 0 && process > 0 ? process : -1;
    int count = sceAppMgrGetRunningAppIdListForShell(apps, 12);
    for (int at = 0; at < count && at < 12; at++) {
        char name[32] = "";
        process = sceAppMgrGetProcessIdByAppIdForShell(apps[at]);
        if (process <= 0 || sceAppMgrGetNameById(process, name) < 0 || !name[0] ||
            sceClibStrncmp(name, "NPXS", 4) == 0 || sceClibStrncmp(name, "TVIT0001", 8) == 0)
            continue;
        sceClibSnprintf(title, size, "%s", name);
        return process;
    }
    return -1;
}

static void hand_over(SceUID process, const char *title)
{
    static SceUID loaded_in = -1;

    write_text(APP_REQUEST_PATH, SCE_O_TRUNC, request);
    if (process == loaded_in)
        return;
    SceUID module = taiLoadStartModuleForPid(process, APP_MODULE_PATH, 0, NULL, 0);
    if (module >= 0) {
        loaded_in = process;
        report("loaded", title, module);
        return;
    }
    sceIoRemove(APP_REQUEST_PATH);
    report("failed", title, module);
}

static int request_thread(SceSize size, void *arguments)
{
    char title[32] = "", command[16] = "";
    int polls_left = 0, delay_ms = 0;

    for (int poll = 0;; poll++) {
        sceKernelDelayThread(POLL_US);
        if (poll % IDLE_POLLS == 0 && take_text(REQUEST_PATH, request, sizeof request) > 0) {
            read_setting(request, "command", command, sizeof command);
            if (sceClibStrncmp(command, "leave", 6) == 0) {
                // the bubble unloads this module once its thread is gone
                report("left", "", 0);
                return sceKernelExitThread(0);
            }
            if (sceClibStrncmp(command, "start", 6) != 0) {
                // a stop only needs the module that is already in the app
                polls_left = 0;
                write_text(APP_REQUEST_PATH, SCE_O_TRUNC, request);
                continue;
            }
            read_setting(request, "title", title, sizeof title);
            polls_left = read_number(request, "wait", 0) * 1000000 / POLL_US + 1;
            delay_ms = read_number(request, "delay", 0);
            if (find_app(title, sizeof title) >= 0)
                delay_ms = 0;
            else if (polls_left > 1)
                report("waiting", title, 0);
        }
        if (!polls_left)
            continue;
        SceUID process = find_app(title, sizeof title);
        if (process >= 0) {
            polls_left = 0;
            sceKernelDelayThread(delay_ms * 1000);
            hand_over(process, title);
        } else if (--polls_left == 0) {
            report("failed", title, -1);
        }
    }
    return 0;
}

int module_start(SceSize size, const void *arguments)
{
    if (copies_loaded() > 1)
        return SCE_KERNEL_START_NO_RESIDENT;
    sceIoRemove(REQUEST_PATH);
    sceIoRemove(APP_REQUEST_PATH);
    SceUID thread = sceKernelCreateThread("recorder_requests", request_thread, 160, 0x4000, 0, 0, NULL);
    if (thread < 0)
        return SCE_KERNEL_START_FAILED;
    sceKernelStartThread(thread, 0, NULL);
    report("ready", "", 0);
    return SCE_KERNEL_START_SUCCESS;
}
void _start() __attribute__((weak, alias("module_start")));

int module_stop(SceSize size, const void *arguments)
{
    return SCE_KERNEL_STOP_SUCCESS;
}
