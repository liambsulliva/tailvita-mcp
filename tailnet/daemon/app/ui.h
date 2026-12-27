/* What the screen shows and what the buttons do, with no Vita calls, so the
 * host tests can press through every flow (test/ui_test.c). main.c feeds it
 * the service's state and carries out the commands it queues. */
#ifndef TN_UI_H
#define TN_UI_H

#include <stddef.h>

#define UI_MAX_ROWS 6
#define UI_MAX_CMDS 8

typedef enum { SERVICE_STOPPED, SERVICE_STARTING, SERVICE_RUNNING, SERVICE_FAILED } Service;

typedef enum {
    TAILNET_SIGNED_OUT,
    TAILNET_SIGNING_IN,
    TAILNET_CONNECTING,
    TAILNET_UP,
    TAILNET_OFFLINE,
    TAILNET_ERROR
} Tailnet;

typedef enum { STEP_NONE, STEP_INSTALLING, STEP_READY, STEP_RESTARTING, STEP_DONE } Step;

typedef enum { INSTALL_NONE, INSTALL_RUNNING, INSTALL_READY, INSTALL_DONE, INSTALL_FAILED } InstallState;

typedef enum { ISTEP_WAITING, ISTEP_RUNNING, ISTEP_DONE, ISTEP_FAILED } InstallStepState;

#define INSTALL_STEP_COUNT 4

typedef struct {
    InstallStepState state;
    char detail[96];
    char error[96];
} InstallStep;

/* `GET /state`, as far as the screen needs it. */
typedef struct {
    Tailnet tailnet;
    char name[128]; /* MagicDNS name, or the address before there is one */
    char login_url[512];
    char error[96];
    int is_expired;
    int is_companion_running;
    int is_companion_update;
    int is_shared;
    Step step;
    char setup_url[64];
    int has_files; /* also 1 when the service can't tell */
    int has_config;
    InstallState install_state;
    InstallStep install_steps[INSTALL_STEP_COUNT];
    int has_ftp;
    int is_user; /* this app is counted as a user */
} State;

/* Returns 0 if `json` isn't a `GET /state` answer. */
int state_parse(const char *json, State *out);

typedef enum { BTN_UP, BTN_DOWN, BTN_CROSS, BTN_CIRCLE } Button;

typedef enum {
    CMD_START,
    CMD_LOGIN,
    CMD_LOGIN_CANCEL,
    CMD_LOGOUT,
    CMD_SHARE_ON,
    CMD_SHARE_OFF,
    CMD_SETUP,
    CMD_SETUP_INSTALL,
    CMD_SETUP_END,
    CMD_SETUP_RESTART, /* saves the progress; ui_done then queues CMD_REBOOT */
    CMD_STOP,
    CMD_REBOOT
} Command;

typedef enum {
    ROW_SIGN_IN,
    ROW_COMPANION,
    ROW_UPDATE_COMPANION,
    ROW_CONNECT,
    ROW_SIGN_OUT,
    ROW_STOP,
    ROW_START,
    ROW_RESTART
} RowId;

typedef struct {
    RowId id;
    const char *label;
    const char *value; /* NULL for none */
} Row;

typedef enum {
    OVERLAY_NONE,
    OVERLAY_SIGN_IN,
    OVERLAY_BOUNDARY,
    OVERLAY_INSTALL,
    OVERLAY_CONNECT,
    OVERLAY_SHARE,
    OVERLAY_RESTART,
    OVERLAY_SIGN_OUT,
    OVERLAY_STOP,
    OVERLAY_NOT_RUNNING,
    OVERLAY_NOT_READY,
    OVERLAY_NOTICE
} Overlay;

typedef struct {
    Service service;
    State state;
    int is_wifi_on;
    int is_supported;
    int is_update_pending; /* the SceShell module is from an older version */
    int has_started;       /* started by itself once since the launch */
    int row; /* the selected RowId, so that it stays selected when rows come and go, or -1 for the first */
    Overlay overlay;
    const char *notice_title;
    const char *notice;
    int is_companion_next; /* go on with VitaCompanion after the sign-in */
    int has_seen_sign_in;  /* the service has reported signing_in */
    int is_setup_checked;  /* the saved setup was picked up */
    int wait_ms;           /* how long VitaCompanion has been waited for */
    Command cmds[UI_MAX_CMDS];
    int cmd_count;
    int is_signing_out;
} Ui;

/* What to draw on top of the rows. `url` is set for a QR code, and empty
 * until the service has it. */
typedef struct {
    const char *title;
    const char *note;
    const char *lines[3]; /* extra body lines for multi-line dialogs, or NULL */
    const char *verb;     /* × */
    const char *dismiss;  /* ○ */
    const char *url;
    int is_install_steps; /* CLI-style 4-step installer view */
} Dialog;

void ui_init(Ui *ui);
void ui_press(Ui *ui, Button btn);
/* The service answered `GET /state`; `elapsed_ms` since the last answer. */
void ui_state(Ui *ui, const State *state, int elapsed_ms);
/* The environment changed. Starts the service the first time it can. */
void ui_wifi(Ui *ui, int is_on);
void ui_service(Ui *ui, Service service);
/* A command finished. `status` is the API's HTTP status, or 0. */
void ui_done(Ui *ui, Command cmd, int status);
/* Takes the next command. Returns 0 if there is none. */
int ui_next(Ui *ui, Command *cmd);

int ui_rows(const Ui *ui, Row rows[UI_MAX_ROWS]);
/* Where the selected row is, or 0 when it is gone. */
int ui_index(const Ui *ui, const Row *rows, int count);
void ui_status(const Ui *ui, char *out, size_t size);
/* Returns 0 when no dialog is open. */
int ui_dialog(const Ui *ui, Dialog *out);

#endif
