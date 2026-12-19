/* The system's Latin sans-serif font, with the settings VitDirStat uses. */
#include "font.h"

#include <psp2/pvf.h>
#include <stdlib.h>
#include <string.h>

#define DPI 128.0f

static ScePvfLibId g_lib;
static ScePvfFontId g_faces[2];
static int g_sizes[2];

static ScePvfPointer pvf_alloc(ScePvfPointer user, ScePvfU32 size)
{
    (void)user;
    return malloc(size);
}

static ScePvfPointer pvf_realloc(ScePvfPointer user, ScePvfPointer old, ScePvfU32 size)
{
    (void)user;
    return realloc(old, size);
}

static void pvf_free(ScePvfPointer user, ScePvfPointer ptr)
{
    (void)user;
    free(ptr);
}

static ScePvfFontIndex find_face(int style)
{
    ScePvfFontStyleInfo want;
    ScePvfError err = 0;
    memset(&want, 0, sizeof want);
    want.familyCode = SCE_PVF_FAMILY_SANSERIF;
    want.style = style;
    want.languageCode = SCE_PVF_LANGUAGE_LATIN;
    ScePvfFontIndex index = scePvfFindOptimumFont(g_lib, &want, &err);
    return err ? -1 : index;
}

int font_open(void)
{
    ScePvfInitRec init = { NULL, 2, NULL, NULL, pvf_alloc, pvf_realloc, pvf_free };
    ScePvfError err = 0;
    g_lib = scePvfNewLib(&init, &err);
    if (!g_lib)
        return 0;
    /* libpvf returns nothing until the EM is set. */
    scePvfSetEM(g_lib, 72.0f / (10.125f * DPI));
    scePvfSetResolution(g_lib, DPI, DPI);
    ScePvfFontIndex regular = find_face(SCE_PVF_STYLE_REGULAR);
    ScePvfFontIndex bold = find_face(SCE_PVF_STYLE_BOLD);
    if (regular < 0)
        return 0;
    g_faces[0] = scePvfOpen(g_lib, regular, SCE_PVF_FILEBASEDSTREAM, &err);
    if (!g_faces[0])
        return 0;
    g_faces[1] = scePvfOpen(g_lib, bold < 0 ? regular : bold, SCE_PVF_FILEBASEDSTREAM, &err);
    if (!g_faces[1])
        g_faces[1] = g_faces[0];
    else if (bold < 0 || bold == regular)
        scePvfSetEmboldenRate(g_faces[1], 10.0f);
    return 1;
}

int font_render(uint16_t c, int size, int is_bold, Glyph *out, uint8_t *alpha)
{
    ScePvfFontId face = g_faces[is_bold];
    ScePvfCharInfo info;
    ScePvfIrect rect = { 0, 0 };
    if (!face)
        return 0;
    if (g_sizes[is_bold] != size) {
        float pt = size * 72.0f / DPI;
        scePvfSetCharSize(face, pt, pt);
        g_sizes[is_bold] = size;
    }
    memset(&info, 0, sizeof info);
    if (scePvfGetCharInfo(face, c, &info) != 0)
        return 0;
    memset(out, 0, sizeof *out);
    out->advance64 = info.glyphMetrics.horizontalAdvance64;
    if (scePvfGetCharImageRect(face, c, &rect) != 0 || !rect.width || !rect.height)
        return 1;
    if (rect.width > GLYPH_MAX || rect.height > GLYPH_MAX)
        return 1;
    out->left = info.glyphMetrics.horizontalBearingX64 >> 6;
    out->top = (info.glyphMetrics.horizontalBearingY64 + 63) >> 6;
    out->w = rect.width;
    out->h = rect.height;
    ScePvfUserImageBufferRec image;
    memset(&image, 0, sizeof image);
    image.pixelFormat = SCE_PVF_USERIMAGE_DIRECT8;
    image.xPos64 = -out->left * 64;
    image.yPos64 = out->top * 64;
    image.rect = rect;
    image.bytesPerLine = rect.width;
    image.buffer = alpha;
    memset(alpha, 0, rect.width * rect.height);
    if (scePvfGetCharGlyphImage(face, c, &image) == 0)
        out->alpha = alpha;
    return 1;
}
