// the Screen Recorder bubble: loads the SceShell module, then closes or draws the test pattern
#include "paths.h"
#include "test_pattern.h"
#include "text.h"

#include <psp2/appmgr.h>
#include <psp2/kernel/processmgr.h>
#include <psp2/kernel/threadmgr.h>
#include <stdio.h>
#include <stdlib.h>
#include <taihen.h>

static char buffer[64 * 1024];

static void say(const char *step, int code)
{
    char line[96];
    snprintf(line, sizeof line, "bubble: %s %08X\n", step, code);
    write_text(LOG_PATH, SCE_O_APPEND, line);
}

static int copy_file(const char *from, const char *to)
{
    SceUID in = sceIoOpen(from, SCE_O_RDONLY, 0);
    SceUID out = sceIoOpen(to, SCE_O_WRONLY | SCE_O_CREAT | SCE_O_TRUNC, 0666);
    int count = in < 0 ? in : out < 0 ? out : 0;

    while (in >= 0 && out >= 0 && (count = sceIoRead(in, buffer, sizeof buffer)) > 0)
        if (sceIoWrite(out, buffer, count) != count) {
            count = -1;
            break;
        }
    sceIoClose(in);
    sceIoClose(out);
    return count;
}

//* asks a module from an earlier opening to stop, and unloads it when it answers
static void unload_old_module(SceUID shell)
{
    char text[64];

    if (take_text(SHELL_ID_PATH, text, sizeof text) <= 0)
        return;
    write_text(REQUEST_PATH, SCE_O_TRUNC, "command=leave\n");
    for (int tenth = 0; tenth < 30; tenth++) {
        SceIoStat info;
        sceKernelDelayThread(100 * 1000);
        if (sceIoGetstat(REQUEST_PATH, &info) >= 0)
            continue;
        int result = 0;
        sceKernelDelayThread(500 * 1000);
        say("unload", taiStopUnloadModuleForPid(shell, strtol(text, NULL, 16), 0, NULL, 0, NULL, &result));
        return;
    }
    // nothing took the request, so the Vita restarted since
    sceIoRemove(REQUEST_PATH);
}

static int load_modules(void)
{
    SceUID shell = -1;
    char text[16];
    int result;

    sceIoMkdir(DATA_FOLDER, 0777);
    result = sceAppMgrGetIdByName(&shell, "NPXS19999");
    if (result < 0 || shell <= 0)
        return result < 0 ? result : -1;
    unload_old_module(shell);
    if ((result = copy_file("app0:recorder_app.suprx", APP_MODULE_PATH)) < 0)
        return result;
    if ((result = copy_file("app0:recorder_shell.suprx", SHELL_MODULE_PATH)) < 0)
        return result;
    result = taiLoadStartModuleForPid(shell, SHELL_MODULE_PATH, 0, NULL, 0);
    if (result >= 0) {
        snprintf(text, sizeof text, "%08X", result);
        write_text(SHELL_ID_PATH, SCE_O_TRUNC, text);
    }
    return result;
}

int main(void)
{
    char request[REQUEST_BYTES];

    say("load", load_modules());
    if (take_text(TEST_PATH, request, sizeof request) > 0)
        draw_test_pattern(read_number(request, "seconds", 60));
    sceKernelExitProcess(0);
    return 0;
}
