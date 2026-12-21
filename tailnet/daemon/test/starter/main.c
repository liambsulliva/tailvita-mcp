/* Starts Tailvita-MCP's service from another app, as VitDirStat does, for tests
 * 1 and 2 in TESTS.md. It has no screen. Each launch does one start, waits for
 * the API, counts itself as a user for HOLD_S seconds and closes. The steps go
 * to ux0:data/tailnet-listener/launcher.log as `starter:`.
 */
#include <psp2/kernel/processmgr.h>
#include <psp2/kernel/threadmgr.h>
#include <psp2/net/net.h>
#include <psp2/sysmodule.h>

#include "../../app/api.h"
#include "../../app/start.h"
#include "../../app/ui.h"

#define LIMIT_MS 30000
#define STEP_MS 250
#define HOLD_S 10

static int is_answering(State *state)
{
    static char body[2048];
    return api_call("GET", "/state", NULL, body, sizeof body) == 200 && state_parse(body, state);
}

int main(void)
{
    static char pool[64 * 1024], body[2048];
    SceNetInitParam init = { pool, sizeof pool, 0 };
    State state;
    int ms = 0;

    sceSysmoduleLoadModule(SCE_SYSMODULE_NET);
    sceNetInit(&init);
    if (is_answering(&state)) {
        say("starter: the service runs already");
    } else {
        StartResult result = service_start();
        say("starter: start -> %d", (int)result);
        if (result == START_OK)
            while (ms < LIMIT_MS && !is_answering(&state)) {
                sceKernelDelayThread(STEP_MS * 1000);
                ms += STEP_MS;
            }
        if (result != START_OK || ms >= LIMIT_MS) {
            say("starter: FAILED, no answer after %d ms", ms);
            sceKernelExitProcess(1);
        }
        say("starter: the service answered after about %d ms", ms);
    }
    say("starter: POST /app -> %d", api_call("POST", "/app", "{\"app\":\"TVIT00016\"}", body, sizeof body));
    sceKernelDelayThread(HOLD_S * 1000 * 1000);
    say("starter: still answering after %d s: %s", HOLD_S, is_answering(&state) ? "yes" : "NO");
    sceKernelExitProcess(0);
    return 0;
}
