#include "json.h"

#include <string.h>

static const char *space(const char *p)
{
    while (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r')
        p++;
    return p;
}

/* Past a string that starts at `p`, or NULL. */
static const char *string_end(const char *p)
{
    for (p++; *p && *p != '"'; p++)
        if (*p == '\\' && !*++p)
            return NULL;
    return *p ? p + 1 : NULL;
}

/* Past the value at `p`, or NULL. */
static const char *value_end(const char *p)
{
    int depth = 0;
    do {
        if (*p == '"') {
            p = string_end(p);
            if (!p)
                return NULL;
        } else {
            if (*p == '{' || *p == '[')
                depth++;
            else if (*p == '}' || *p == ']')
                depth--;
            else if (!*p)
                return NULL;
            p++;
        }
    } while (depth > 0 || (*p && *p != ',' && *p != '}' && *p != ']'));
    return p;
}

const char *json_find(const char *json, const char *path)
{
    const char *p = space(json);
    for (;;) {
        size_t len = strcspn(path, ".");
        if (*p != '{')
            return NULL;
        p = space(p + 1);
        for (;;) {
            if (*p != '"')
                return NULL;
            const char *key = p + 1;
            p = string_end(p);
            if (!p)
                return NULL;
            int found = (size_t)(p - 1 - key) == len && strncmp(key, path, len) == 0;
            p = space(p);
            if (*p != ':')
                return NULL;
            p = space(p + 1);
            if (found)
                break;
            p = value_end(p);
            if (!p || *p != ',')
                return NULL;
            p = space(p + 1);
        }
        if (!path[len])
            return p;
        path += len + 1;
    }
}

int json_str(const char *json, const char *path, char *out, size_t size)
{
    const char *p = json_find(json, path);
    size_t n = 0;
    out[0] = 0;
    if (!p || *p != '"')
        return 0;
    for (p++; *p && *p != '"'; p++) {
        char c = *p;
        if (c == '\\') {
            c = *++p;
            /* The API escapes nothing it sends here but quotes and slashes. */
            if (c != '"' && c != '\\' && c != '/')
                c = ' ';
            if (!*p)
                break;
        }
        if (n + 1 >= size) {
            out[0] = 0;
            return 0;
        }
        out[n++] = c;
    }
    out[n] = 0;
    return 1;
}

int json_bool(const char *json, const char *path)
{
    const char *p = json_find(json, path);
    return p && strncmp(p, "true", 4) == 0;
}

int json_has(const char *json, const char *path, const char *prefix)
{
    const char *p = json_find(json, path);
    size_t len = strlen(prefix);
    if (!p || *p != '[')
        return 0;
    for (p = space(p + 1); *p == '"';) {
        if (strncmp(p + 1, prefix, len) == 0)
            return 1;
        p = string_end(p);
        if (!p)
            return 0;
        p = space(p);
        if (*p == ',')
            p = space(p + 1);
    }
    return 0;
}

const char *json_at(const char *json, const char *path, int index)
{
    const char *p = json_find(json, path);
    if (!p || *p != '[' || index < 0)
        return NULL;
    p = space(p + 1);
    if (*p == ']')
        return NULL;
    for (int i = 0; i < index; i++) {
        p = value_end(p);
        if (!p || *p != ',')
            return NULL;
        p = space(p + 1);
    }
    return *p && *p != ']' ? p : NULL;
}
