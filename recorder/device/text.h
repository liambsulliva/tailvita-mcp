// small helpers shared by the two modules, which link no C library
#ifndef RECORDER_TEXT_H
#define RECORDER_TEXT_H

#include <psp2/io/fcntl.h>
#include <psp2/io/stat.h>
#include <psp2/kernel/clib.h>

static inline void write_text(const char *path, int flags, const char *text)
{
    SceUID file = sceIoOpen(path, SCE_O_WRONLY | SCE_O_CREAT | flags, 0666);
    if (file < 0)
        return;
    sceIoWrite(file, text, sceClibStrnlen(text, 4096));
    sceIoClose(file);
}

//* reads a whole small file and deletes it, or returns a negative value when there is none
static inline int take_text(const char *path, char *text, int size)
{
    SceUID file = sceIoOpen(path, SCE_O_RDONLY, 0);
    if (file < 0)
        return file;
    int bytes = sceIoRead(file, text, size - 1);
    sceIoClose(file);
    text[bytes > 0 ? bytes : 0] = 0;
    // an empty file is one that is still arriving
    if (bytes > 0)
        sceIoRemove(path);
    return bytes;
}

//* copies the value of a "key=value" line, or returns 0 and leaves an empty string
static inline int read_setting(const char *text, const char *key, char *value, int size)
{
    int length = (int)sceClibStrnlen(key, 64);
    value[0] = 0;
    while (*text) {
        if (sceClibStrncmp(text, key, length) == 0 && text[length] == '=') {
            int at = 0;
            for (text += length + 1; *text && *text != '\n' && at < size - 1; text++)
                value[at++] = *text;
            value[at] = 0;
            return at > 0;
        }
        while (*text && *text != '\n')
            text++;
        if (*text)
            text++;
    }
    return 0;
}

static inline int read_number(const char *text, const char *key, int fallback)
{
    char value[16];
    int number = 0;
    if (!read_setting(text, key, value, sizeof value))
        return fallback;
    for (const char *at = value; *at; at++) {
        if (*at < '0' || *at > '9')
            return fallback;
        number = number * 10 + (*at - '0');
    }
    return number;
}

#endif
