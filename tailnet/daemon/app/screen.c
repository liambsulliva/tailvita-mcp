#include "screen.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../vendor/qrcodegen.h"
#include "font.h"

/* 0x00BBGGRR; every colour but the code's is a gray, so the order is moot. */
#define BG 0x0F0F0F
#define FG 0xFFFFFF
#define MUTED 0xB5B5B5
#define LINE 0x333333
#define HOVER 0x2A2A2A

#define BAR_H 48
#define ROW_H 44
#define FOOTER_H 47
#define PAD_X 24
#define BODY 18
#define META 15
#define META_MIN 11
#define HEADING 22
#define DIALOG_W 520
#define CODE_CHROME 168
#define QUIET 4
#define QR_VERSION_MAX 15
#define STRIP_H 32

static uint32_t g_strip[SCREEN_W * STRIP_H];
static int g_top; /* the strip's first row on the screen */
static unsigned g_spin; /* advances each frame drawn */

#define CACHE_SIZE 256 /* a power of two, and more than the screens use */
typedef struct {
    uint16_t c;
    uint8_t size, is_bold;
    Glyph glyph;
    uint8_t alpha[GLYPH_MAX * GLYPH_MAX];
} Cached;

static Cached *g_cache;

static const Glyph *glyph(uint16_t c, int size, int is_bold)
{
    unsigned at = (c * 31 + size * 7 + is_bold) % CACHE_SIZE;
    Cached *slot;
    if (!g_cache && !(g_cache = calloc(CACHE_SIZE, sizeof *g_cache)))
        return NULL;
    for (int i = 0; i < CACHE_SIZE; i++, at = (at + 1) % CACHE_SIZE) {
        slot = &g_cache[at];
        if (slot->c == c && slot->size == size && slot->is_bold == is_bold)
            return &slot->glyph;
        if (!slot->c)
            break;
    }
    slot = &g_cache[at];
    if (!font_render(c, size, is_bold, &slot->glyph, slot->alpha))
        return NULL;
    slot->c = c;
    slot->size = size;
    slot->is_bold = is_bold;
    return &slot->glyph;
}

static void put(int x, int y, uint32_t color, unsigned alpha)
{
    uint32_t *p, d, out = 0xFF000000;
    y -= g_top;
    if (x < 0 || x >= SCREEN_W || y < 0 || y >= STRIP_H || !alpha)
        return;
    p = &g_strip[y * SCREEN_W + x];
    d = *p;
    for (int s = 0; s < 24; s += 8) {
        unsigned a = (color >> s) & 0xFF, b = (d >> s) & 0xFF;
        out |= ((a * alpha + b * (255 - alpha) + 128) * 257 >> 16) << s;
    }
    *p = out;
}

/* Always inside the screen's width. */
static void fill(int x, int y, int w, int h, uint32_t color, unsigned alpha)
{
    int from = y < g_top ? g_top : y;
    int to = y + h > g_top + STRIP_H ? g_top + STRIP_H : y + h;
    for (int j = from; j < to; j++) {
        uint32_t *row = &g_strip[(j - g_top) * SCREEN_W];
        for (int i = x; i < x + w; i++)
            if (alpha == 255)
                row[i] = 0xFF000000 | color;
            else
                put(i, j, color, alpha);
    }
}

/* The next character. The screen's own words need nothing past U+FFFF. */
static uint16_t next_char(const char **text)
{
    const unsigned char *p = (const unsigned char *)*text;
    unsigned c = *p++;
    int more = c >= 0xE0 ? 2 : c >= 0xC0 ? 1 : 0;
    c &= more == 2 ? 0x0F : more == 1 ? 0x1F : 0x7F;
    while (more-- && (*p & 0xC0) == 0x80)
        c = c << 6 | (*p++ & 0x3F);
    *text = (const char *)p;
    return c;
}

static int text_width(const char *text, int size, int is_bold)
{
    int pen = 0;
    while (*text) {
        const Glyph *g = glyph(next_char(&text), size, is_bold);
        pen += g ? g->advance64 : 0;
    }
    return (pen + 63) >> 6;
}

/* `y` is the middle of the line. The text ends in "…" where it doesn't fit. */
static void text_at(int x, int y, const char *text, int size, int is_bold, uint32_t color, int max_w)
{
    static const char dots[] = "\xE2\x80\xA6";
    const Glyph *h;
    int is_cut, room, base, pen = 0;
    if (y + size < g_top || y - size > g_top + STRIP_H)
        return;
    is_cut = text_width(text, size, is_bold) > max_w;
    room = (max_w - (is_cut ? text_width(dots, size, is_bold) : 0)) * 64;
    h = glyph('H', size, is_bold);
    base = y + (h ? (h->top + 1) / 2 : size / 3);
    while (*text) {
        const char *from = text;
        const Glyph *g = glyph(next_char(&text), size, is_bold);
        if (!g)
            continue;
        if (is_cut && pen + g->advance64 > room && from != dots) {
            text = dots;
            is_cut = 0;
            continue;
        }
        if (g->alpha)
            for (int j = 0; j < g->h; j++)
                for (int i = 0; i < g->w; i++)
                    put(x + ((pen + 32) >> 6) + g->left + i, base - g->top + j, color, g->alpha[j * g->w + i]);
        pen += g->advance64;
    }
}

/* The × and ○ of the buttons, drawn here because the system font may have
 * neither. `x` is the left edge of an 11 px box. */
static void button_mark(int x, int y, int is_circle)
{
    if (y + 6 < g_top || y - 6 >= g_top + STRIP_H)
        return;
    for (int j = -6; j <= 6; j++)
        for (int i = -6; i <= 6; i++) {
            int hits = 0;
            for (int s = 0; s < 16; s++) {
                int u = i * 8 + (s % 4) * 2 - 3, v = j * 8 + (s / 4) * 2 - 3;
                int r = u * u + v * v, d1 = abs(u - v), d2 = abs(u + v);
                hits += is_circle ? r <= 44 * 44 && r >= 30 * 30 : (d1 <= 9 || d2 <= 9) && abs(u) <= 36 && abs(v) <= 36;
            }
            put(x + 5 + i, y + j, FG, hits * 255 / 16);
        }
}

/* Draws one hint and returns where the next one starts. */
static int hint(int x, int y, int is_circle, const char *label)
{
    button_mark(x, y, is_circle);
    text_at(x + 17, y, label, META, 0, MUTED, 300);
    return x + 17 + text_width(label, META, 0) + 18;
}

static void hints(int x, int y, const Dialog *d)
{
    if (d->verb)
        x = hint(x, y, 0, d->verb);
    if (d->dismiss)
        hint(x, y, 1, d->dismiss);
}

typedef struct {
    char url[512];
    int count; /* modules a side, 0 if there is no code */
    uint8_t code[qrcodegen_BUFFER_LEN_FOR_VERSION(QR_VERSION_MAX)];
} Code;

static const Code *code_for(const char *url)
{
    static Code c;
    if (strcmp(c.url, url) != 0) {
        uint8_t temp[sizeof c.code];
        snprintf(c.url, sizeof c.url, "%s", url);
        c.count = qrcodegen_encodeText(c.url, temp, c.code, qrcodegen_Ecc_MEDIUM, 1, QR_VERSION_MAX,
                                       qrcodegen_Mask_AUTO, false)
                      ? qrcodegen_getSize(c.code)
                      : 0;
    }
    return c.url[0] ? &c : NULL;
}

static void frame(int x, int y, int w, int h)
{
    fill(x, y, w, h, LINE, 255);
    fill(x + 1, y + 1, w - 2, h - 2, BG, 255);
    fill(x, y + h - FOOTER_H - 1, w, 1, LINE, 255);
}

/* The link without its scheme, smaller until it fits. */
static void link_text(int y, const char *url, int max_w)
{
    const char *text = strstr(url, "://");
    int size = META, w;
    text = text ? text + 3 : url;
    while ((w = text_width(text, size, 0)) > max_w && size > META_MIN)
        size--;
    if (w > max_w)
        w = max_w;
    text_at((SCREEN_W - w) / 2, y, text, size, 0, FG, max_w);
}

static void code_dialog(const Dialog *d)
{
    const Code *c = code_for(d->url);
    int count = c && c->count ? c->count : 29; /* as large as the codes usually are */
    int px = (SCREEN_H - CODE_CHROME) / (count + 2 * QUIET);
    int side, panel, x, y, qx, qy;
    if (px > 6)
        px = 6;
    side = (count + 2 * QUIET) * px;
    panel = side + CODE_CHROME;
    x = (SCREEN_W - panel) / 2;
    y = (SCREEN_H - panel) / 2;
    frame(x, y, panel, panel);
    text_at((SCREEN_W - text_width(d->title, HEADING, 1)) / 2, y + 33, d->title, HEADING, 1, FG, panel - 2 * PAD_X);
    qx = (SCREEN_W - side) / 2;
    qy = y + 60;
    if (c && c->count) {
        fill(qx, qy, side, side, FG, 255);
        for (int j = 0; j < count; j++)
            for (int i = 0; i < count; i++)
                if (qrcodegen_getModule(c->code, i, j))
                    fill(qx + (i + QUIET) * px, qy + (j + QUIET) * px, px, px, 0, 255);
        link_text(qy + side + 28, d->url, panel - 2 * PAD_X);
    } else {
        static const char wait[] = "Getting the link\xE2\x80\xA6";
        text_at((SCREEN_W - text_width(wait, META, 0)) / 2, qy + side / 2, wait, META, 0, MUTED, side);
    }
    hints(x + PAD_X, y + panel - FOOTER_H / 2 - 1, d);
}

/* Word-wraps `text` within `max_w` and draws each line starting at `y`,
 * returning the y coordinate below the last line. */
static int text_wrapped(int x, int y, const char *text, int size, uint32_t color, int max_w, int line_h)
{
    char buf[160];
    const char *p = text;
    while (*p) {
        while (*p == ' ')
            p++;
        if (!*p)
            break;
        size_t fit = 0, last_sp = 0;
        for (size_t i = 0; p[i] && i < sizeof buf - 1; i++) {
            buf[i] = p[i];
            buf[i + 1] = 0;
            if (text_width(buf, size, 0) > max_w)
                break;
            fit = i + 1;
            if (p[i] == ' ')
                last_sp = i;
        }
        if (!fit)
            break;
        if (p[fit] && last_sp)
            fit = last_sp;
        memcpy(buf, p, fit);
        buf[fit] = 0;
        text_at(x, y, buf, size, 0, color, max_w);
        y += line_h;
        p += fit;
    }
    return y;
}

static void text_dialog(const Dialog *d)
{
    if (d->lines[0]) {
        int w = 740, h = 300;
        int x = (SCREEN_W - w) / 2;
        int y = (SCREEN_H - h) / 2;
        int cy = y + 66;
        frame(x, y, w, h);
        text_at(x + PAD_X, y + 33, d->title, HEADING, 1, FG, w - 2 * PAD_X);
        for (int i = 0; i < 3 && d->lines[i]; i++)
            cy = text_wrapped(x + PAD_X, cy, d->lines[i], META, FG, w - 2 * PAD_X, 22) + 10;
        hints(x + PAD_X, y + h - FOOTER_H / 2 - 1, d);
        return;
    }
    int note_w = d->note ? text_width(d->note, META, 0) + 2 * PAD_X : 0;
    int w = note_w > DIALOG_W ? note_w : DIALOG_W;
    int h = (d->note ? 98 : 66) + FOOTER_H;
    int x, y;
    if (w > SCREEN_W - 2 * PAD_X)
        w = SCREEN_W - 2 * PAD_X;
    x = (SCREEN_W - w) / 2;
    y = (SCREEN_H - h) / 2;
    frame(x, y, w, h);
    text_at(x + PAD_X, y + 33, d->title, HEADING, 1, FG, w - 2 * PAD_X);
    if (d->note)
        text_at(x + PAD_X, y + 68, d->note, META, 0, FG, w - 2 * PAD_X);
    hints(x + PAD_X, y + h - FOOTER_H / 2 - 1, d);
}

/* A small filled white dot for a completed install step, centered at (x+5, y). */
static void dot_mark(int x, int y)
{
    if (y + 4 < g_top || y - 4 >= g_top + STRIP_H)
        return;
    for (int j = -4; j <= 4; j++)
        for (int i = -4; i <= 4; i++) {
            int hits = 0;
            for (int s = 0; s < 16; s++) {
                int u = i * 8 + (s % 4) * 2 - 3, v = j * 8 + (s / 4) * 2 - 3;
                hits += (u * u + v * v <= 26 * 26);
            }
            put(x + 5 + i, y + j, FG, hits * 255 / 16);
        }
}

static void install_dialog(const Dialog *d, const State *s)
{
    static const char *const labels[INSTALL_STEP_COUNT] = {
        "1. Download VitaCompanion 1.08",
        "2. Copy it to ur0:tai",
        "3. Add it to the taiHEN config",
        "4. Restart the Vita",
    };
    static const char *const spin_chars[4] = { "|", "/", "-", "\\" };
    int w = 680, h = 340;
    int x = (SCREEN_W - w) / 2;
    int y = (SCREEN_H - h) / 2;
    int pad = 28;
    int cy = y + 74;

    frame(x, y, w, h);
    text_at(x + pad, y + 36, d->title, HEADING, 1, FG, w - 2 * pad);
    for (int i = 0; i < INSTALL_STEP_COUNT; i++) {
        InstallStepState st = s->install_steps[i].state;
        uint32_t col = MUTED;
        int is_bold = 0;
        if (st == ISTEP_DONE) {
            dot_mark(x + pad, cy);
            col = FG;
            is_bold = 1;
        } else if (st == ISTEP_RUNNING) {
            text_at(x + pad, cy, spin_chars[g_spin % 4], BODY, 0, FG, 24);
            col = FG;
        } else if (st == ISTEP_FAILED) {
            text_at(x + pad, cy, "x", BODY, 1, FG, 24);
            col = FG;
            is_bold = 1;
        }
        text_at(x + pad + 28, cy, labels[i], BODY, is_bold, col, w - 2 * pad - 28);
        if (st == ISTEP_RUNNING && s->install_steps[i].detail[0]) {
            text_at(x + pad + 28, cy + 22, s->install_steps[i].detail, META, 0, MUTED, w - 2 * pad - 28);
            cy += 58;
        } else if (st == ISTEP_FAILED && s->install_steps[i].error[0]) {
            text_at(x + pad + 28, cy + 22, s->install_steps[i].error, META, 0, MUTED, w - 2 * pad - 28);
            cy += 58;
        } else {
            cy += 44;
        }
    }
    hints(x + pad, y + h - FOOTER_H / 2 - 1, d);
}

static void draw_strip(const Ui *ui)
{
    char status[256];
    Row rows[UI_MAX_ROWS];
    Dialog d;
    int count = ui_rows(ui, rows);
    int index = ui_index(ui, rows, count);
    int title_w = text_width("Tailvita-MCP", BODY, 1);
    int room = SCREEN_W - 2 * PAD_X - title_w - PAD_X;
    int w;

    fill(0, g_top, SCREEN_W, STRIP_H, BG, 255);
    text_at(PAD_X, 24, "Tailvita-MCP", BODY, 1, FG, title_w);
    ui_status(ui, status, sizeof status);
    w = text_width(status, META, 0);
    if (w > room)
        w = room;
    text_at(SCREEN_W - PAD_X - w, 24, status, META, 0, MUTED, room);
    fill(0, BAR_H - 1, SCREEN_W, 1, LINE, 255);
    for (int i = 0; i < count; i++) {
        int y = BAR_H + i * ROW_H;
        if (i == index)
            fill(0, y, SCREEN_W, ROW_H, HOVER, 255);
        text_at(PAD_X, y + ROW_H / 2, rows[i].label, BODY, 0, FG, 600);
        if (rows[i].value)
            text_at(SCREEN_W - PAD_X - text_width(rows[i].value, META, 0), y + ROW_H / 2, rows[i].value, META, 0,
                    MUTED, 200);
    }
    if (count) {
        fill(0, SCREEN_H - FOOTER_H, SCREEN_W, 1, LINE, 255);
        hint(PAD_X, SCREEN_H - FOOTER_H / 2, 0, "Select");
    }
    if (ui_dialog(ui, &d)) {
        fill(0, g_top, SCREEN_W, STRIP_H, BG, 179);
        if (d.url)
            code_dialog(&d);
        else if (d.is_install_steps)
            install_dialog(&d, &ui->state);
        else
            text_dialog(&d);
    }
}

void screen_draw(uint32_t *fb, int stride, const Ui *ui)
{
    g_spin++;
    for (g_top = 0; g_top < SCREEN_H; g_top += STRIP_H) {
        draw_strip(ui);
        for (int j = 0; j < STRIP_H && g_top + j < SCREEN_H; j++)
            memcpy(fb + (g_top + j) * stride, g_strip + j * SCREEN_W, SCREEN_W * sizeof *fb);
    }
}
