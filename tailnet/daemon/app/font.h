/* Glyphs at any pixel size. font_pvf.c draws them from the Vita's system font.
 * Kept apart from screen.c so the screen can be drawn on the host too. */
#ifndef TN_FONT_H
#define TN_FONT_H

#include <stdint.h>

typedef struct {
    int left, top; /* from the pen to the bitmap's top left, `top` upwards */
    int w, h;
    int advance64;
    const uint8_t *alpha; /* NULL for a space */
} Glyph;

/* Returns 0 if the font can't be opened. */
int font_open(void);
/* Renders into `alpha` (GLYPH_MAX * GLYPH_MAX bytes) and fills `out`. */
int font_render(uint16_t c, int size, int is_bold, Glyph *out, uint8_t *alpha);

#define GLYPH_MAX 32

#endif
