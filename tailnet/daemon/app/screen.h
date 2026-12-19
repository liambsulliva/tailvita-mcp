#ifndef TN_SCREEN_H
#define TN_SCREEN_H

#include <stdint.h>

#include "ui.h"

#define SCREEN_W 960
#define SCREEN_H 544

/* Draws the whole screen into `fb`, `stride` pixels a row, as 0xAABBGGRR. It
 * is put together in strips in ordinary memory, so nothing flashes in the one
 * framebuffer, and `fb` is only ever written. */
void screen_draw(uint32_t *fb, int stride, const Ui *ui);

#endif
