/* Starts the background service (eboot2.bin in this package: the tailnet
 * listener built with the `daemon` feature). The service keeps running with no
 * app open.
 *
 * Before that it loads tailnet_shell.suprx into SceShell (shell_module.c),
 * which lets the service start while an enlarged-memory game is running, does
 * the start itself and repeats it when the system ends the service. Where the
 * config asks for screenshots it also loads tailnet_capture.skprx
 * (capture_kernel.c), the kernel helper the service reads the screen through.
 * Both are loaded at run time with taiHEN; nothing is written under ur0:tai,
 * and both are gone after a reboot.
 *
 * The steps and the files are the ones in API.md, "Start the service without
 * opening Tailvita MCP". Each goes to ux0:data/tailnet-listener/launcher.log.
 */
#include "start.h"

#include <psp2/appmgr.h>
#include <psp2/bgapputil.h>
#include <psp2/io/fcntl.h>
#include <psp2/io/stat.h>
#include <psp2/kernel/clib.h>
#include <psp2/kernel/threadmgr.h>
#include <psp2/sysmodule.h>
#include <stdarg.h>
#include <taihen.h>

#define DIR_PATH "ux0:data/tailnet-listener"
#define LOG_PATH DIR_PATH "/launcher.log"
/* Not app0:. The service is part of this package, and once it ends the app gets
 * 80010013 for everything under app0: until it is opened again. */
#define MOD_SRC  "ux0:app/TVIT00013/tailnet_shell.suprx"
#define MOD_DST  DIR_PATH "/tailnet_shell.suprx"
/* Leave SceShell alone when this file exists. */
#define NO_HOOK  DIR_PATH "/no-shell-module"
#define CAP_SRC  "ux0:app/TVIT00013/tailnet_capture.skprx"
#define CAP_DST  DIR_PATH "/tailnet_capture.skprx"
/* Written once the kernel helper is loaded; holds SceShell's pid. The 2
 * matches the helper's interface generation (tailnet_capture.yml). The
 * service offers screenshots only while it exists. The SceShell module
 * removes it on its first start of a boot. */
#define CAP_READY DIR_PATH "/capture2-ready"
/* Leave the kernel alone when this file exists. */
#define NO_CAPTURE DIR_PATH "/no-capture"
/* Written before the kernel helper is loaded, and removed by the SceShell
 * module on its first start of a boot: one try per boot, whatever came of it. */
#define CAP_TRIED DIR_PATH "/capture2-tried"
#define CONFIG_PATH DIR_PATH "/config.toml"
/* While this file exists the SceShell module restarts a service that died. */
#define KEEP_PATH DIR_PATH "/keepalive"
/* The service exits when it sees this file. */
#define STOP_PATH DIR_PATH "/stop"
/* Asks the SceShell watchdog to start the service. */
#define START_NOW DIR_PATH "/start-now"
/* Written by the SceShell module when it is loaded: its version, nothing by
 * version 1, or `unsupported` on a firmware it has no hook for. */
#define SHELL_READY DIR_PATH "/shell-ready"
/* One byte per start; the service removes the file once it has run for a
 * minute. Its size is the number of starts in a row that were not followed by
 * a running service, which on 2026-11-24 meant the Vita had rebooted. */
#define ATTEMPTS DIR_PATH "/open-attempts"
#define SERVICE_ID "TVIT00014"

void say(const char *fmt, ...)
{
    char line[200];
    va_list ap;
    va_start(ap, fmt);
    sceClibVsnprintf(line, sizeof line, fmt, ap);
    va_end(ap);
    SceUID fd = sceIoOpen(LOG_PATH, SCE_O_WRONLY | SCE_O_CREAT | SCE_O_APPEND, 0666);
    if (fd < 0)
        return;
    sceIoWrite(fd, line, sceClibStrnlen(line, sizeof line));
    sceIoWrite(fd, "\n", 1);
    sceIoClose(fd);
}

static int copy_file(const char *src, const char *dst)
{
    static char buf[8 * 1024];
    SceUID in = sceIoOpen(src, SCE_O_RDONLY, 0);
    if (in < 0)
        return in;
    SceUID out = sceIoOpen(dst, SCE_O_WRONLY | SCE_O_CREAT | SCE_O_TRUNC, 0666);
    if (out < 0) {
        sceIoClose(in);
        return out;
    }
    int total = 0, n;
    while ((n = sceIoRead(in, buf, sizeof buf)) > 0) {
        if (sceIoWrite(out, buf, n) != n) {
            n = -1;
            break;
        }
        total += n;
    }
    sceIoClose(in);
    sceIoClose(out);
    return n < 0 ? n : total;
}

static void touch(const char *path)
{
    SceUID fd = sceIoOpen(path, SCE_O_WRONLY | SCE_O_CREAT | SCE_O_TRUNC, 0666);
    if (fd >= 0)
        sceIoClose(fd);
}

static int exists(const char *path)
{
    SceIoStat st;
    return sceIoGetstat(path, &st) >= 0;
}

/* SceShell's pid, or < 0. Checked by asking for its title back. */
static SceUID find_shell(void)
{
    SceUID shell = -1;
    char name[32] = { 0 };
    int rc = sceAppMgrGetIdByName(&shell, "NPXS19999");
    if (rc < 0 || shell <= 0 || sceAppMgrGetNameById(shell, name) < 0 ||
        sceClibStrncmp(name, "NPXS19999", 10) != 0) {
        say("launcher: SceShell pid not found (rc=%08X pid=%08X name=%s)", (unsigned)rc,
            (unsigned)shell, name);
        return -1;
    }
    return shell;
}

typedef enum { SHELL_NONE, SHELL_OLD, SHELL_OK, SHELL_UNSUPPORTED } Shell;

static Shell read_shell_ready(void)
{
    char buf[16] = { 0 };
    SceUID fd = sceIoOpen(SHELL_READY, SCE_O_RDONLY, 0);
    if (fd < 0)
        return SHELL_NONE;
    int n = sceIoRead(fd, buf, sizeof buf - 1);
    sceIoClose(fd);
    if (n <= 0)
        return SHELL_OLD;
    return buf[0] == 'u' ? SHELL_UNSUPPORTED : SHELL_OK;
}

/* Loads the module and says what is in SceShell afterwards. A copy that finds
 * itself already there refuses to start, and still writes SHELL_READY. */
static Shell load_shell_module(SceUID shell, int careful)
{
    SceIoStat st;
    /* Without the shell module nothing clears a marker left by an earlier boot, and
     * the service would call a helper that is not there. Dropping it only turns
     * screenshots off. */
    if (sceIoGetstat(NO_HOOK, &st) >= 0 || careful) {
        if (careful)
            say("launcher: SceShell left alone this time");
        else
            say("launcher: %s exists; SceShell left alone", NO_HOOK);
        sceIoRemove(CAP_READY);
        return SHELL_NONE;
    }
    int n = copy_file(MOD_SRC, MOD_DST);
    if (n <= 0) {
        say("launcher: copying the shell module failed (%08X)", (unsigned)n);
        sceIoRemove(CAP_READY);
        return SHELL_NONE;
    }
    say("launcher: loading the shell module into SceShell pid %08X", (unsigned)shell);
    SceUID mod = taiLoadStartModuleForPid(shell, MOD_DST, 0, NULL, 0);
    say("launcher: shell module -> %08X", (unsigned)mod);
    return read_shell_ready();
}

#ifndef WITHOUT_CAPTURE
/* Loads the kernel helper, once per boot.
 *
 * A kernel module must not be loaded twice. On 2026-11-21 a second load was
 * refused with 8002D013 and the service then failed to start; a third was
 * followed by the Vita shutting down. Nothing in user mode says whether the
 * helper is already there, so CAP_TRIED is written before the load, and only
 * the SceShell module's first start of a boot removes it. That works whichever
 * app loaded the SceShell module. Comparing boot times instead drifts by
 * however long the Vita has slept. */
static void load_capture_module(SceUID shell, int careful)
{
    SceIoStat st;
    if (sceIoGetstat(NO_CAPTURE, &st) >= 0)
        return;
    if (careful) {
        say("launcher: kernel helper not loaded this time");
        return;
    }
    if (sceIoGetstat(CAP_TRIED, &st) >= 0 || sceIoGetstat(CAP_READY, &st) >= 0) {
        say("launcher: kernel helper left as it is (%s)",
            sceIoGetstat(CAP_READY, &st) >= 0 ? "loaded" : "not loaded");
        return;
    }
    touch(CAP_TRIED);
    if (sceIoGetstat(CAP_TRIED, &st) < 0) {
        say("launcher: %s can't be written; kernel helper not loaded", CAP_TRIED);
        return;
    }
    sceIoRemove(CAP_READY);
    int n = copy_file(CAP_SRC, CAP_DST);
    if (n <= 0) {
        say("launcher: copying the kernel helper failed (%08X)", (unsigned)n);
        return;
    }
    say("launcher: loading the kernel helper");
    SceUID mod = taiLoadStartKernelModule(CAP_DST, 0, NULL, 0);
    say("launcher: kernel helper -> %08X", (unsigned)mod);
    if (mod < 0)
        return;

    /* Record it at once. This process cannot call the helper itself, because
     * its imports were bound when it started, before the helper existed; the
     * service starts afterwards and checks the helper's version before
     * offering screenshots. */
    char buf[32];
    int len = sceClibSnprintf(buf, sizeof buf, "%u\n", (unsigned)shell);
    SceUID fd = sceIoOpen(CAP_READY, SCE_O_WRONLY | SCE_O_CREAT | SCE_O_TRUNC, 0666);
    if (fd >= 0) {
        sceIoWrite(fd, buf, len);
        sceIoClose(fd);
    }
}

#endif

/* How many starts in a row were not followed by a running service; adds this one. */
static int count_open(void)
{
    SceIoStat st;
    int before = 0;
    sceClibMemset(&st, 0, sizeof st);
    if (sceIoGetstat(ATTEMPTS, &st) >= 0)
        before = (int)st.st_size;
    SceUID fd = sceIoOpen(ATTEMPTS, SCE_O_WRONLY | SCE_O_CREAT | SCE_O_APPEND, 0666);
    if (fd >= 0) {
        sceIoWrite(fd, "x", 1);
        sceIoClose(fd);
    }
    return before;
}

/* Starts the service from here and stays until it has been seen running for
 * 3 s (or 10 s have passed), so the service is not coming up while this app
 * closes. Used only when no SceShell watchdog can start it. */
static int start_service_directly(void)
{
    int rc = sceSysmoduleLoadModule(SCE_SYSMODULE_BG_APP_UTIL);
    say("launcher: load BG_APP_UTIL -> %08X", (unsigned)rc);
    say("launcher: starting the service");
    /* VitaSDK's header says the mode must be 1, but 0 is what works on
     * firmware 3.65; 1 is tried only if 0 is refused. */
    rc = sceBgAppUtilStartBgApp(0);
    say("launcher: StartBgApp(0) -> %08X", (unsigned)rc);
    if (rc < 0) {
        rc = sceBgAppUtilStartBgApp(1);
        say("launcher: StartBgApp(1) -> %08X", (unsigned)rc);
    }
    int seen_at = -1;
    for (int ms = 250; ms <= 10000; ms += 250) {
        sceKernelDelayThread(250 * 1000);
        SceUID pid = -1;
        int running = sceAppMgrGetIdByName(&pid, SERVICE_ID) >= 0 && pid > 0;
        if (running && seen_at < 0)
            seen_at = ms;
        if (!running && seen_at >= 0) {
            say("launcher: service appeared after %d ms and was gone at %d ms", seen_at, ms);
            return 0;
        }
        if (seen_at >= 0 && ms - seen_at >= 3000)
            break;
    }
    if (seen_at >= 0)
        say("launcher: service running since %d ms", seen_at);
    else
        say("launcher: service did not appear within 10 s");
    return seen_at >= 0;
}

int service_is_running(void)
{
    SceUID pid = -1;
    return sceAppMgrGetIdByName(&pid, SERVICE_ID) >= 0 && pid > 0;
}

int service_is_kept(void)
{
    return exists(KEEP_PATH);
}

StartResult service_start(void)
{
    sceIoMkdir("ux0:data", 0777);
    sceIoMkdir(DIR_PATH, 0777);
    say("launcher: start (uptime %us)", (unsigned)(sceKernelGetSystemTimeWide() / 1000000ULL));

    /* A new install has no screenshots, so it never needs the kernel helper. */
    if (!exists(CONFIG_PATH))
        touch(NO_CAPTURE);

    /* Each start that was not followed by a running service makes the next
     * one load less: first no kernel helper, then nothing in SceShell either,
     * then nothing at all for one start. */
    int unconfirmed = count_open();
    if (unconfirmed > 0)
        say("launcher: the last %d start(s) were not followed by a service that stayed up", unconfirmed);
    if (unconfirmed >= 3) {
        sceIoRemove(ATTEMPTS);
        say("launcher: nothing loaded or started this time; the next start tries everything again");
        return START_FAILED;
    }

    sceIoRemove(STOP_PATH);
    sceIoRemove(START_NOW);
    sceIoRemove(SHELL_READY);
    SceUID pid = find_shell();
    Shell shell = pid >= 0 ? load_shell_module(pid, unconfirmed >= 2) : SHELL_NONE;
    if (shell == SHELL_UNSUPPORTED || shell == SHELL_OLD) {
        sceIoRemove(ATTEMPTS);
        say(shell == SHELL_OLD ? "launcher: an older shell module is loaded; the Vita has to restart first"
                               : "launcher: firmware not supported");
        return shell == SHELL_OLD ? START_NEEDS_RESTART : START_UNSUPPORTED;
    }
#ifndef WITHOUT_CAPTURE
    if (shell == SHELL_OK)
        load_capture_module(pid, unconfirmed >= 1);
#endif

    touch(KEEP_PATH);
    if (shell == SHELL_OK) {
        touch(START_NOW);
        say("launcher: asked the SceShell watchdog to start the service");
        return START_OK;
    }
    return start_service_directly() ? START_OK : START_FAILED;
}
