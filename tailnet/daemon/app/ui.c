#include "ui.h"

#include <stdio.h>
#include <string.h>

#include "json.h"

#define SELF_USER "app:TVIT00013"
/* How long VitaCompanion may take to come up after a restart of the Vita. */
#define COMPANION_WAIT_MS 10000

int state_parse(const char *json, State *out)
{
    static const char *const tailnets[] = { "signed_out", "signing_in", "connecting", "up", "offline", "error" };
    static const char *const steps[] = { "none", "installing", "ready", "restarting", "done" };
    static const char *const istates[] = { "", "running", "ready", "done", "failed" };
    static const char *const istep_states[] = { "waiting", "running", "done", "failed" };
    char word[16];
    State s;
    int i;

    memset(&s, 0, sizeof s);
    if (!json_str(json, "tailnet.state", word, sizeof word))
        return 0;
    for (i = 0; i < 6 && strcmp(word, tailnets[i]) != 0; i++)
        ;
    if (i == 6)
        return 0;
    s.tailnet = (Tailnet)i;
    if (!json_str(json, "tailnet.name", s.name, sizeof s.name))
        json_str(json, "tailnet.ip", s.name, sizeof s.name);
    json_str(json, "tailnet.login_url", s.login_url, sizeof s.login_url);
    json_str(json, "tailnet.error", s.error, sizeof s.error);
    s.is_expired = json_bool(json, "tailnet.expired");
    s.is_companion_running = json_bool(json, "companion.running");
    s.is_companion_update = json_bool(json, "companion.update_available");
    s.is_shared = json_bool(json, "companion.shared");
    json_str(json, "setup.step", word, sizeof word);
    for (i = 0; i < 5; i++)
        if (strcmp(word, steps[i]) == 0)
            s.step = (Step)i;
    json_str(json, "setup.url", s.setup_url, sizeof s.setup_url);
    json_str(json, "setup.files", word, sizeof word);
    s.has_files = strcmp(word, "missing") != 0;
    json_str(json, "setup.config", word, sizeof word);
    s.has_config = strcmp(word, "missing") != 0;
    if (json_str(json, "setup.install.state", word, sizeof word)) {
        for (i = 1; i < 5; i++)
            if (strcmp(word, istates[i]) == 0)
                s.install_state = (InstallState)i;
        for (int k = 0; k < INSTALL_STEP_COUNT; k++) {
            const char *elem = json_at(json, "setup.install.steps", k);
            if (!elem)
                continue;
            if (json_str(elem, "state", word, sizeof word)) {
                for (i = 0; i < 4; i++)
                    if (strcmp(word, istep_states[i]) == 0)
                        s.install_steps[k].state = (InstallStepState)i;
            }
            json_str(elem, "detail", s.install_steps[k].detail, sizeof s.install_steps[k].detail);
            json_str(elem, "error", s.install_steps[k].error, sizeof s.install_steps[k].error);
        }
    }
    s.has_ftp = json_has(json, "users", "ftp");
    s.is_user = json_has(json, "users", SELF_USER);
    *out = s;
    return 1;
}

static void queue(Ui *ui, Command cmd)
{
    if (ui->cmd_count < UI_MAX_CMDS)
        ui->cmds[ui->cmd_count++] = cmd;
}

int ui_next(Ui *ui, Command *cmd)
{
    if (ui->cmd_count == 0)
        return 0;
    *cmd = ui->cmds[0];
    memmove(ui->cmds, ui->cmds + 1, --ui->cmd_count * sizeof ui->cmds[0]);
    return 1;
}

void ui_init(Ui *ui)
{
    memset(ui, 0, sizeof *ui);
    ui->is_supported = 1;
}

static int is_signed_in(const Ui *ui)
{
    return ui->state.tailnet == TAILNET_UP || ui->state.tailnet == TAILNET_CONNECTING ||
           ui->state.tailnet == TAILNET_OFFLINE;
}

static const char *missing(const Ui *ui)
{
    if (!ui->state.has_files)
        return "Its two files are missing from ur0:tai.";
    if (!ui->state.has_config)
        return "config.txt doesn't load both of its files.";
    return NULL;
}

static void show_notice(Ui *ui, const char *title, const char *note)
{
    ui->overlay = OVERLAY_NOTICE;
    ui->notice_title = title;
    ui->notice = note;
}

static void open_setup(Ui *ui)
{
    ui->overlay = OVERLAY_BOUNDARY;
}

static void start_install(Ui *ui)
{
    memset(ui->state.install_steps, 0, sizeof ui->state.install_steps);
    ui->state.install_state = INSTALL_RUNNING;
    ui->state.install_steps[0].state = ISTEP_RUNNING;
    queue(ui, CMD_SETUP_INSTALL);
    ui->overlay = OVERLAY_INSTALL;
}

static void sign_in(Ui *ui, int is_companion_next)
{
    queue(ui, CMD_LOGIN);
    ui->is_companion_next = is_companion_next;
    ui->has_seen_sign_in = 0;
    ui->state.login_url[0] = 0;
    ui->overlay = OVERLAY_SIGN_IN;
}

/* Share VitaCompanion, or set it up first, or sign in before either. */
static void go_companion(Ui *ui)
{
    if (!is_signed_in(ui))
        sign_in(ui, 1);
    else if (ui->state.is_companion_running)
        ui->overlay = OVERLAY_SHARE;
    else
        open_setup(ui);
}

/* Picks the VitaCompanion setup up from the step saved on the card. */
static void continue_setup(Ui *ui, int elapsed_ms)
{
    const State *s = &ui->state;
    if (ui->is_setup_checked || ui->overlay != OVERLAY_NONE)
        return;
    if (s->step == STEP_NONE) {
        ui->is_setup_checked = 1;
    } else if (s->is_companion_running && !s->is_companion_update) {
        ui->is_setup_checked = 1;
        if (s->is_shared)
            queue(ui, CMD_SETUP_END);
        else
            go_companion(ui);
    } else if (s->step == STEP_RESTARTING) {
        ui->wait_ms += elapsed_ms;
        if (ui->wait_ms < COMPANION_WAIT_MS)
            return;
        ui->is_setup_checked = 1;
        ui->overlay = OVERLAY_NOT_RUNNING;
    } else if (s->step == STEP_READY || s->step == STEP_INSTALLING) {
        ui->is_setup_checked = 1;
        ui->overlay = OVERLAY_INSTALL;
    } else {
        ui->is_setup_checked = 1;
        open_setup(ui);
    }
}

void ui_state(Ui *ui, const State *state, int elapsed_ms)
{
    ui->state = *state;
    ui->service = SERVICE_RUNNING;
    if (ui->overlay == OVERLAY_SIGN_IN) {
        if (state->tailnet == TAILNET_SIGNING_IN) {
            ui->has_seen_sign_in = 1;
        } else if (is_signed_in(ui)) {
            ui->overlay = OVERLAY_NONE;
            ui->row = -1;
            if (ui->is_companion_next)
                go_companion(ui);
            ui->is_companion_next = 0;
        } else if (ui->has_seen_sign_in) {
            ui->overlay = OVERLAY_NONE;
        }
    } else if (ui->overlay == OVERLAY_INSTALL && state->is_companion_running && !state->is_companion_update) {
        ui->overlay = OVERLAY_NONE;
        go_companion(ui);
    }
    continue_setup(ui, elapsed_ms);
}

void ui_service(Ui *ui, Service service)
{
    if (ui->service == service)
        return;
    ui->service = service;
    ui->row = -1;
    if (service != SERVICE_RUNNING) {
        ui->overlay = OVERLAY_NONE;
        ui->is_companion_next = 0;
        ui->is_setup_checked = 0;
        ui->wait_ms = 0;
    }
}

static void start(Ui *ui)
{
    ui->has_started = 1;
    ui_service(ui, SERVICE_STARTING);
    queue(ui, CMD_START);
}

void ui_wifi(Ui *ui, int is_on)
{
    if (ui->is_wifi_on != is_on)
        ui->row = -1;
    ui->is_wifi_on = is_on;
    if (is_on && !ui->has_started)
        start(ui);
}

void ui_done(Ui *ui, Command cmd, int status)
{
    int ok = status >= 200 && status < 300;
    switch (cmd) {
    case CMD_LOGOUT:
        ui->is_signing_out = 0;
        ui->row = -1;
        if (!ok)
            show_notice(ui, "Still signed in", "Tailscale didn't confirm it, so try again.");
        break;
    case CMD_SHARE_ON:
        if (ok) {
            queue(ui, CMD_SETUP);
            ui->state.setup_url[0] = 0;
            ui->overlay = OVERLAY_CONNECT;
        } else {
            show_notice(ui, "VitaCompanion isn't running", "Restart the Vita and try again.");
        }
        break;
    case CMD_SETUP:
        if (!ok && ui->overlay == OVERLAY_CONNECT)
            show_notice(ui, "The page didn't open", "Check that Wi-Fi is on and try again.");
        break;
    case CMD_SETUP_INSTALL:
        if (!ok && ui->overlay == OVERLAY_INSTALL)
            show_notice(ui, "Couldn't start install", "Check that Wi-Fi is on and try again.");
        break;
    case CMD_SETUP_RESTART:
        if (ok)
            queue(ui, CMD_REBOOT);
        else
            ui->overlay = OVERLAY_NOT_READY;
        break;
    case CMD_STOP:
        ui_service(ui, SERVICE_STOPPED);
        break;
    default:
        break;
    }
}

int ui_rows(const Ui *ui, Row rows[UI_MAX_ROWS])
{
    const State *s = &ui->state;
    int n = 0;
    if (!ui->is_supported)
        return 0;
    if (ui->is_update_pending) {
        rows[n++] = (Row){ ROW_RESTART, "Restart Vita", NULL };
        return n;
    }
    if (ui->service == SERVICE_STARTING || !ui->is_wifi_on || ui->is_signing_out)
        return 0;
    if (ui->service != SERVICE_RUNNING) {
        rows[n++] = (Row){ ROW_START, "Start", NULL };
        return n;
    }
    if (!is_signed_in(ui))
        rows[n++] = (Row){ ROW_SIGN_IN, "Sign in", NULL };
    rows[n++] = (Row){ ROW_COMPANION, "VitaCompanion over Tailnet",
                       s->is_shared ? "On" : s->is_companion_running ? "Off" : "Set up" };
    if (s->is_companion_update)
        rows[n++] = (Row){ ROW_UPDATE_COMPANION, "Update VitaCompanion", "1.13" };
    if (!is_signed_in(ui))
        return n;
    if (s->is_shared)
        rows[n++] = (Row){ ROW_CONNECT, "Connect a computer", NULL };
    if (s->tailnet == TAILNET_UP)
        rows[n++] = (Row){ ROW_SIGN_OUT, "Sign out", NULL };
    rows[n++] = (Row){ ROW_STOP, "Stop", NULL };
    return n;
}

int ui_index(const Ui *ui, const Row *rows, int count)
{
    for (int i = 0; i < count; i++)
        if ((int)rows[i].id == ui->row)
            return i;
    return 0;
}

void ui_status(const Ui *ui, char *out, size_t size)
{
    const State *s = &ui->state;
    const char *text = "Connecting…";
    if (!ui->is_supported)
        text = "This firmware isn't supported";
    else if (ui->is_update_pending)
        text = "Restart the Vita to finish updating";
    else if (!ui->is_wifi_on)
        text = "Wi-Fi is off";
    else if (ui->service == SERVICE_FAILED)
        text = "Didn't start, so restart the Vita and try again";
    else if (ui->service == SERVICE_STOPPED)
        text = "Stopped";
    else if (ui->service == SERVICE_STARTING)
        text = "Connecting…";
    else if (ui->is_signing_out)
        text = "Signing out…";
    else if (s->tailnet == TAILNET_SIGNED_OUT || s->tailnet == TAILNET_SIGNING_IN)
        text = s->is_expired ? "Sign-in expired" : "Signed out";
    else if (s->tailnet == TAILNET_OFFLINE)
        text = "Tailscale doesn't answer";
    else if (s->tailnet == TAILNET_ERROR)
        text = s->error[0] ? s->error : "Tailscale error";
    else if (s->tailnet == TAILNET_UP) {
        snprintf(out, size, s->name[0] ? "Connected, %s" : "Connected", s->name);
        return;
    }
    snprintf(out, size, "%s", text);
}

int ui_dialog(const Ui *ui, Dialog *out)
{
    const State *s = &ui->state;
    Dialog d = { NULL, NULL, { NULL, NULL, NULL }, NULL, "Cancel", NULL, 0 };
    switch (ui->overlay) {
    case OVERLAY_NONE:
        return 0;
    case OVERLAY_SIGN_IN:
        d.title = "Sign in to Tailscale";
        d.url = s->login_url;
        break;
    case OVERLAY_BOUNDARY:
        d.title = s->is_companion_update ? "Update VitaCompanion to 1.13?" : "Install VitaCompanion?";
        d.lines[0] = "This build is derived from devnoname120's VitaCompanion, and neither devnoname120 nor Tailvita MCP supports it.";
        d.lines[1] = "Its ports have no password, so anyone on your Wi-Fi can read, change and delete your files and open apps.";
        d.lines[2] = "It adds a kernel plugin that loads at every boot, so a faulty copy can stop the Vita from starting.";
        d.verb = s->is_companion_update ? "Update" : "Install";
        d.dismiss = "Cancel";
        break;
    case OVERLAY_INSTALL:
        d.title = s->is_companion_update ? "Update VitaCompanion" : "Install VitaCompanion";
        d.is_install_steps = 1;
        if (s->install_state == INSTALL_READY || s->step == STEP_READY) {
            d.verb = "Restart Vita";
            d.dismiss = "Later";
        } else if (s->install_state == INSTALL_FAILED) {
            d.verb = "Retry";
            d.dismiss = "Cancel";
        } else {
            d.verb = NULL;
            d.dismiss = NULL;
        }
        break;
    case OVERLAY_CONNECT:
        d.title = "Connect a computer";
        d.url = s->setup_url;
        d.verb = "Done";
        d.dismiss = NULL;
        break;
    case OVERLAY_SHARE:
        d.title = "Share VitaCompanion over Tailnet?";
        d.note = "Devices on your tailnet can then control this Vita without a password.";
        d.verb = "Share";
        break;
    case OVERLAY_RESTART:
        d.title = "Restart the Vita?";
        d.note = "If it gets stuck starting, turn it off and hold L while it starts.";
        d.verb = "Restart";
        break;
    case OVERLAY_SIGN_OUT:
        d.title = "Sign out of Tailscale?";
        d.note = s->is_shared ? "VitaCompanion sharing turns off too." : NULL;
        d.verb = "Sign out";
        break;
    case OVERLAY_STOP:
        d.title = "Stop Tailvita MCP?";
        d.note = s->has_ftp ? "FTP from VitDirStat stops too." : "VitaCompanion is shared again when you start it.";
        d.verb = "Stop";
        break;
    case OVERLAY_NOT_RUNNING:
        d.title = "VitaCompanion isn't running";
        d.note = missing(ui);
        d.verb = "Install again";
        break;
    case OVERLAY_NOT_READY:
        d.title = "VitaCompanion isn't ready";
        d.note = missing(ui);
        d.dismiss = "Back";
        break;
    case OVERLAY_NOTICE:
        d.title = ui->notice_title;
        d.note = ui->notice;
        d.dismiss = "Back";
        break;
    }
    *out = d;
    return 1;
}

static void run_row(Ui *ui, RowId id)
{
    const State *s = &ui->state;
    switch (id) {
    case ROW_SIGN_IN:
        sign_in(ui, 0);
        break;
    case ROW_COMPANION:
        if (s->is_shared) {
            queue(ui, CMD_SHARE_OFF);
            ui->state.is_shared = 0;
        } else {
            go_companion(ui);
        }
        break;
    case ROW_UPDATE_COMPANION:
        open_setup(ui);
        break;
    case ROW_CONNECT:
        queue(ui, CMD_SETUP);
        ui->state.setup_url[0] = 0;
        ui->overlay = OVERLAY_CONNECT;
        break;
    case ROW_SIGN_OUT:
        ui->overlay = OVERLAY_SIGN_OUT;
        break;
    case ROW_STOP:
        if (s->has_ftp || s->is_shared)
            ui->overlay = OVERLAY_STOP;
        else
            queue(ui, CMD_STOP);
        break;
    case ROW_START:
        start(ui);
        break;
    case ROW_RESTART:
        queue(ui, CMD_REBOOT);
        break;
    }
}

static void confirm(Ui *ui)
{
    Overlay o = ui->overlay;
    if (o == OVERLAY_SIGN_IN || o == OVERLAY_NOT_READY || o == OVERLAY_NOTICE)
        return;
    if (o == OVERLAY_INSTALL) {
        if (ui->state.install_state == INSTALL_READY || ui->state.step == STEP_READY) {
            ui->overlay = missing(ui) ? OVERLAY_NOT_READY : OVERLAY_NONE;
            if (!missing(ui))
                queue(ui, CMD_SETUP_RESTART);
        } else if (ui->state.install_state == INSTALL_FAILED) {
            start_install(ui);
        }
        return;
    }
    ui->overlay = OVERLAY_NONE;
    switch (o) {
    case OVERLAY_BOUNDARY:
        start_install(ui);
        break;
    case OVERLAY_CONNECT:
        queue(ui, CMD_SETUP_END);
        break;
    case OVERLAY_SHARE:
        queue(ui, CMD_SHARE_ON);
        break;
    case OVERLAY_RESTART:
        queue(ui, CMD_SETUP_RESTART);
        break;
    case OVERLAY_SIGN_OUT:
        ui->is_signing_out = 1;
        queue(ui, CMD_LOGOUT);
        break;
    case OVERLAY_STOP:
        queue(ui, CMD_STOP);
        break;
    case OVERLAY_NOT_RUNNING:
        if (is_signed_in(ui))
            open_setup(ui);
        else
            sign_in(ui, 1);
        break;
    default:
        break;
    }
}

static void dismiss(Ui *ui)
{
    Overlay o = ui->overlay;
    if (o == OVERLAY_CONNECT)
        return;
    if (o == OVERLAY_INSTALL) {
        if (ui->state.install_state == INSTALL_READY || ui->state.step == STEP_READY) {
            ui->overlay = OVERLAY_NONE;
        } else if (ui->state.install_state == INSTALL_FAILED) {
            ui->overlay = OVERLAY_NONE;
            queue(ui, CMD_SETUP_END);
        }
        return;
    }
    ui->overlay = OVERLAY_NONE;
    switch (o) {
    case OVERLAY_SIGN_IN:
        ui->is_companion_next = 0;
        queue(ui, CMD_LOGIN_CANCEL);
        break;
    case OVERLAY_RESTART:
    case OVERLAY_NOT_READY:
        ui->overlay = OVERLAY_INSTALL;
        break;
    case OVERLAY_SHARE:
    case OVERLAY_NOT_RUNNING:
        if (ui->state.step != STEP_NONE)
            queue(ui, CMD_SETUP_END);
        break;
    default:
        break;
    }
}

void ui_press(Ui *ui, Button btn)
{
    Row rows[UI_MAX_ROWS];
    int count, index;
    if (ui->overlay != OVERLAY_NONE) {
        if (btn == BTN_CROSS)
            confirm(ui);
        else if (btn == BTN_CIRCLE)
            dismiss(ui);
        return;
    }
    count = ui_rows(ui, rows);
    if (!count)
        return;
    index = ui_index(ui, rows, count);
    if (btn == BTN_UP)
        ui->row = rows[(index + count - 1) % count].id;
    else if (btn == BTN_DOWN)
        ui->row = rows[(index + 1) % count].id;
    else if (btn == BTN_CROSS)
        run_row(ui, rows[index].id);
}
