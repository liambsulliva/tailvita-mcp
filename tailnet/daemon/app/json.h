#ifndef TN_JSON_H
#define TN_JSON_H

#include <stddef.h>

/* Finds `path` ("tailnet.login_url") in one JSON object and returns where its
 * value starts, or NULL. Enough for the local API's answers: no arrays in the
 * path, and keys without escapes. */
const char *json_find(const char *json, const char *path);

/* Copies a string value. `out` is empty, and the result 0, for null, another
 * type or a value that doesn't fit. */
int json_str(const char *json, const char *path, char *out, size_t size);

int json_bool(const char *json, const char *path);

/* Whether the array at `path` has a string that starts with `prefix`. */
int json_has(const char *json, const char *path, const char *prefix);

/* Returns the start of element `index` in the array at `path`, or NULL. */
const char *json_at(const char *json, const char *path, int index);

#endif
