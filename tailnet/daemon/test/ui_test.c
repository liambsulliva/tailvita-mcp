/* Presses through every flow of the app's screen on the host, against a
 * stand-in for the service. Run with test/run.sh. */
#include <assert.h>
#include <stdio.h>
#include <string.h>

#include "../app/json.h"
#include "../app/ui.h"

static Ui ui;
static State st;
static char log_line[256];

static const char *const names[] = { "start", "login", "login-cancel", "logout", "share-on", "share-off",
                                     "setup", "setup-install", "setup-end", "setup-restart", "stop", "reboot" };

static int eq(const char *what, const char *got, const char *want, int line)
{
    if (strcmp(got, want) == 0)
        return 1;
    printf("line %d: %s is \"%s\", not \"%s\"\n", line, what, got, want);
    return 0;
}

static void drain(void)
{
    Command c;
    log_line[0] = 0;
    while (ui_next(&ui, &c)) {
        if (log_line[0])
            strcat(log_line, " ");
        strcat(log_line, names[c]);
    }
}

static const char *status(void)
{
    static char text[256];
    ui_status(&ui, text, sizeof text);
    return text;
}

static const char *title(void)
{
    Dialog d;
    return ui_dialog(&ui, &d) ? d.title : "";
}

static const char *note(void)
{
    Dialog d;
    return ui_dialog(&ui, &d) && d.note ? d.note : "";
}

static const char *rows(void)
{
    static char text[256];
    Row r[UI_MAX_ROWS];
    int n = ui_rows(&ui, r);
    text[0] = 0;
    for (int i = 0; i < n; i++) {
        strcat(text, i ? ", " : "");
        strcat(text, r[i].label);
        if (r[i].value) {
            strcat(text, "=");
            strcat(text, r[i].value);
        }
    }
    return text;
}

#define CMDS(want) (drain(), assert(eq("commands", log_line, want, __LINE__)))
#define STATUS(want) assert(eq("status", status(), want, __LINE__))
#define TITLE(want) assert(eq("title", title(), want, __LINE__))
#define NOTE(want) assert(eq("note", note(), want, __LINE__))
#define ROWS(want) assert(eq("rows", rows(), want, __LINE__))

static void poll(void) { ui_state(&ui, &st, 1000); }

static void choose(const char *label)
{
    Row r[UI_MAX_ROWS];
    int n = ui_rows(&ui, r);
    for (int i = 0; i < n; i++)
        if (strcmp(r[i].label, label) == 0) {
            ui.row = r[i].id;
            ui_press(&ui, BTN_CROSS);
            return;
        }
    printf("no row \"%s\" in: %s\n", label, rows());
    assert(0);
}

/* A launch with Wi-Fi on, up to the first answer. */
static void launch(void)
{
    ui_init(&ui);
    ui_wifi(&ui, 1);
    CMDS("start");
    STATUS("Connecting…");
    ROWS("");
    poll();
}

static void signed_out(void)
{
    memset(&st, 0, sizeof st);
}

static void signed_in(void)
{
    signed_out();
    st.tailnet = TAILNET_UP;
    strcpy(st.name, "vita.example.ts.net");
}

static void test_json(void)
{
    const char *j = "{\"version\":\"1.1.0\",\"api\":2,\"companion\":{\"running\":true,\"version\":\"1.08\",\"shared\":false,"
                    "\"ports\":\"closed\",\"update_available\":true},\"setup\":{\"config\":\"missing\",\"files\":\"unknown\",\"step\":\"installing\",\"url\":"
                    "\"http://192.0.2.7:8080\",\"install\":{\"version\":\"1.08\",\"state\":\"failed\",\"steps\":["
                    "{\"id\":\"download\",\"state\":\"done\",\"error\":null},"
                    "{\"id\":\"copy\",\"state\":\"failed\",\"error\":\"disk full\"},"
                    "{\"id\":\"config\",\"state\":\"waiting\",\"error\":null},"
                    "{\"id\":\"restart\",\"state\":\"waiting\",\"error\":null}]}},"
                    "\"tailnet\":{\"error\":null,\"expired\":false,\"ip\":\"100.64.0.7\",\"login_url\":"
                    "null,\"name\":null,\"state\":\"up\"},\"users\":[\"companion\",\"ftp:VDST00001\"]}";
    char out[8];
    State s;
    assert(state_parse(j, &s));
    assert(s.tailnet == TAILNET_UP && strcmp(s.name, "100.64.0.7") == 0 && !s.login_url[0]);
    assert(s.is_companion_running && s.is_companion_update && !s.is_shared && s.step == STEP_INSTALLING && s.has_files && !s.has_config);
    assert(s.install_state == INSTALL_FAILED && s.install_steps[0].state == ISTEP_DONE &&
           s.install_steps[1].state == ISTEP_FAILED && strcmp(s.install_steps[1].error, "disk full") == 0);
    assert(s.has_ftp && !s.is_user && strcmp(s.setup_url, "http://192.0.2.7:8080") == 0);
    assert(!json_str(j, "setup.url", out, sizeof out) && !out[0]);
    assert(!state_parse("{\"error\":\"missing or wrong token\"}", &s));
    /* Cut short at every length: no crash, no read past the end. */
    char cut[900];
    for (size_t n = 0; n < strlen(j); n++) {
        memcpy(cut, j, n);
        cut[n] = 0;
        state_parse(cut, &s);
        json_has(cut, "users", "x");
    }
    assert(json_str("{\"a\":{\"b\":\"}\"},\"c\":\"x\\\"y\"}", "c", out, sizeof out) && strcmp(out, "x\"y") == 0);
}

static void test_sign_in(void)
{
    Dialog d;
    signed_out();
    launch();
    STATUS("Signed out");
    ROWS("Sign in, VitaCompanion over Tailnet=Set up");
    choose("Sign in");
    CMDS("login");
    TITLE("Sign in to Tailscale");
    poll(); /* an answer from before the request */
    TITLE("Sign in to Tailscale");
    st.tailnet = TAILNET_SIGNING_IN;
    poll();
    assert(ui_dialog(&ui, &d) && !d.url[0] && !d.verb);
    strcpy(st.login_url, "https://login.tailscale.com/a/1a2b3c4d5e6f");
    poll();
    assert(ui_dialog(&ui, &d) && strcmp(d.url, st.login_url) == 0);
    ui_press(&ui, BTN_CROSS);
    TITLE("Sign in to Tailscale");
    ui_press(&ui, BTN_CIRCLE);
    CMDS("login-cancel");
    TITLE("");
    choose("Sign in");
    CMDS("login");
    signed_in();
    poll();
    TITLE("");
    STATUS("Connected, vita.example.ts.net");
    ROWS("VitaCompanion over Tailnet=Set up, Sign out, Stop");
    signed_out();
    st.is_expired = 1;
    poll();
    STATUS("Sign-in expired");
}

static void test_setup(void)
{
    Dialog d;
    signed_out();
    launch();
    choose("VitaCompanion over Tailnet");
    CMDS("login");
    signed_in();
    poll();
    CMDS("");
    TITLE("Install VitaCompanion?");
    assert(ui_dialog(&ui, &d) && d.lines[0] && d.lines[1] && d.lines[2]);
    assert(strstr(d.lines[0], "derived from devnoname120's VitaCompanion"));
    /* Confirming the boundary screen starts the install. */
    ui_press(&ui, BTN_CROSS);
    CMDS("setup-install");
    TITLE("Install VitaCompanion");
    st.step = STEP_INSTALLING;
    st.install_state = INSTALL_RUNNING;
    st.install_steps[0].state = ISTEP_RUNNING;
    poll();
    /* Buttons are ignored while steps 1 to 3 run. */
    ui_press(&ui, BTN_CIRCLE);
    CMDS("");
    TITLE("Install VitaCompanion");
    /* A failure stops and offers Retry or Cancel. */
    st.install_state = INSTALL_FAILED;
    st.install_steps[0].state = ISTEP_FAILED;
    strcpy(st.install_steps[0].error, "download failed");
    poll();
    ui_press(&ui, BTN_CROSS);
    CMDS("setup-install");
    /* Steps 1 to 3 succeed; step 4 offers Restart Vita or Later. */
    st.step = STEP_READY;
    st.install_state = INSTALL_READY;
    st.has_files = 1;
    st.has_config = 1;
    poll();
    /* Later keeps progress on the card without calling setup-end. */
    ui_press(&ui, BTN_CIRCLE);
    CMDS("");
    TITLE("");
    /* Reopening picks up at step 4. */
    launch();
    TITLE("Install VitaCompanion");
    ui_press(&ui, BTN_CROSS);
    CMDS("setup-restart");
    ui_done(&ui, CMD_SETUP_RESTART, 200);
    CMDS("reboot");

    /* After the restart VitaCompanion runs. */
    st.step = STEP_RESTARTING;
    launch();
    TITLE("");
    st.step = STEP_DONE;
    st.is_companion_running = 1;
    poll();
    TITLE("Share VitaCompanion over Tailnet?");
    ui_press(&ui, BTN_CROSS);
    CMDS("share-on");
    ui_done(&ui, CMD_SHARE_ON, 200);
    CMDS("setup");
    TITLE("Connect a computer");
    ui_press(&ui, BTN_CIRCLE);
    TITLE("Connect a computer");
    ui_press(&ui, BTN_CROSS);
    CMDS("setup-end");
    st.is_shared = 1;
    st.step = STEP_NONE;
    poll();
    ROWS("VitaCompanion over Tailnet=On, Connect a computer, Sign out, Stop");

    /* Or it doesn't, and the app says so after 10 s. */
    signed_in();
    st.step = STEP_RESTARTING;
    launch();
    for (int i = 0; i < 8; i++)
        poll();
    TITLE("");
    poll();
    TITLE("VitaCompanion isn't running");
    NOTE("Its two files are missing from ur0:tai.");
    ui_press(&ui, BTN_CROSS);
    CMDS("");
    TITLE("Install VitaCompanion?");
    ui_press(&ui, BTN_CIRCLE);
    CMDS("");
    TITLE("");
}

static void test_sharing(void)
{
    signed_in();
    st.is_companion_running = 1;
    launch();
    ROWS("VitaCompanion over Tailnet=Off, Sign out, Stop");
    choose("VitaCompanion over Tailnet");
    TITLE("Share VitaCompanion over Tailnet?");
    ui_press(&ui, BTN_CIRCLE);
    CMDS("");
    choose("VitaCompanion over Tailnet");
    ui_press(&ui, BTN_CROSS);
    CMDS("share-on");
    ui_done(&ui, CMD_SHARE_ON, 409);
    TITLE("VitaCompanion isn't running");
    ui_press(&ui, BTN_CIRCLE);
    st.is_shared = 1;
    poll();
    choose("Connect a computer");
    CMDS("setup");
    TITLE("Connect a computer");
    ui_done(&ui, CMD_SETUP, 409);
    TITLE("The page didn't open");
    ui_press(&ui, BTN_CIRCLE);
    choose("VitaCompanion over Tailnet");
    CMDS("share-off");
    ROWS("VitaCompanion over Tailnet=Off, Sign out, Stop");
}

static void test_sign_out_and_stop(void)
{
    signed_in();
    st.is_shared = 1;
    launch();
    choose("Sign out");
    NOTE("VitaCompanion sharing turns off too.");
    ui_press(&ui, BTN_CROSS);
    CMDS("logout");
    STATUS("Signing out…");
    ROWS("");
    ui_done(&ui, CMD_LOGOUT, 502);
    TITLE("Still signed in");
    ui_press(&ui, BTN_CIRCLE);
    choose("Stop");
    NOTE("VitaCompanion is shared again when you start it.");
    st.has_ftp = 1;
    poll();
    NOTE("FTP from VitDirStat stops too.");
    ui_press(&ui, BTN_CROSS);
    CMDS("stop");
    ui_done(&ui, CMD_STOP, 200);
    STATUS("Stopped");
    ROWS("Start");
    choose("Start");
    CMDS("start");
    signed_in();
    poll();
    choose("Stop");
    TITLE("");
    CMDS("stop");
}

static void test_states(void)
{
    ui_init(&ui);
    ui_wifi(&ui, 0);
    CMDS("");
    STATUS("Wi-Fi is off");
    ROWS("");
    ui_wifi(&ui, 1);
    CMDS("start");
    ui_service(&ui, SERVICE_FAILED);
    STATUS("Didn't start, so restart the Vita and try again");
    ROWS("Start");
    ui.is_update_pending = 1;
    STATUS("Restart the Vita to finish updating");
    ROWS("Restart Vita");
    ui_press(&ui, BTN_CROSS);
    CMDS("reboot");
    ui.is_supported = 0;
    STATUS("This firmware isn't supported");
    ROWS("");
    signed_in();
    st.tailnet = TAILNET_OFFLINE;
    launch();
    STATUS("Tailscale doesn't answer");
    ROWS("VitaCompanion over Tailnet=Set up, Stop");
    st.tailnet = TAILNET_ERROR;
    strcpy(st.error, "the Tailscale config can't be read");
    poll();
    STATUS("the Tailscale config can't be read");
    /* Moving wraps, and the selected row stays selected when the list changes. */
    signed_in();
    launch();
    ui_press(&ui, BTN_UP);
    assert(ui.row == ROW_STOP);
    signed_out();
    poll();
    ui_press(&ui, BTN_DOWN);
    assert(ui.row == ROW_COMPANION);
    signed_in();
    st.tailnet = TAILNET_CONNECTING;
    st.is_shared = 1;
    launch();
    ROWS("VitaCompanion over Tailnet=On, Connect a computer, Stop");
    ui_press(&ui, BTN_UP);
    st.tailnet = TAILNET_UP;
    poll();
    ROWS("VitaCompanion over Tailnet=On, Connect a computer, Sign out, Stop");
    ui_press(&ui, BTN_CROSS);
    TITLE("Stop Tailvita MCP?");
}

static void test_upgrade(void)
{
    Dialog d;
    signed_in();
    st.is_companion_running = 1;
    st.is_companion_update = 1;
    st.is_shared = 1;
    launch();
    ROWS("VitaCompanion over Tailnet=On, Update VitaCompanion=1.13, Connect a computer, Sign out, Stop");
    choose("Update VitaCompanion");
    TITLE("Update VitaCompanion to 1.13?");
    assert(ui_dialog(&ui, &d) && strcmp(d.verb, "Update") == 0);
    ui_press(&ui, BTN_CROSS);
    CMDS("setup-install");
    TITLE("Update VitaCompanion");
    /* Polling while 1.08 is still running keeps the install dialog open. */
    st.step = STEP_INSTALLING;
    st.install_state = INSTALL_RUNNING;
    poll();
    TITLE("Update VitaCompanion");
    st.step = STEP_READY;
    st.install_state = INSTALL_READY;
    st.has_files = 1;
    st.has_config = 1;
    poll();
    assert(ui_dialog(&ui, &d) && strcmp(d.verb, "Restart Vita") == 0 && strcmp(d.dismiss, "Later") == 0);
    /* Choosing Later keeps the ready step, and reopening brings the dialog back. */
    ui_press(&ui, BTN_CIRCLE);
    TITLE("");
    launch();
    TITLE("Update VitaCompanion");
    ui_press(&ui, BTN_CROSS);
    CMDS("setup-restart");
    ui_done(&ui, CMD_SETUP_RESTART, 200);
    CMDS("reboot");
    /* After the restart with 1.13 running, update_available clears and setup ends. */
    st.is_companion_update = 0;
    st.step = STEP_DONE;
    launch();
    CMDS("setup-end");
    ROWS("VitaCompanion over Tailnet=On, Connect a computer, Sign out, Stop");
}

int main(void)
{
    test_json();
    test_sign_in();
    test_setup();
    test_sharing();
    test_sign_out_and_stop();
    test_states();
    test_upgrade();
    puts("ui: ok");
    return 0;
}
