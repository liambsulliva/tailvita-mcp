// the two calls the compiler adds on its own, for modules that link no C library
#include <psp2/kernel/clib.h>

void *memcpy(void *to, const void *from, SceSize bytes) { return sceClibMemcpy(to, from, bytes); }
void *memset(void *to, int value, SceSize bytes) { return sceClibMemset(to, value, bytes); }
