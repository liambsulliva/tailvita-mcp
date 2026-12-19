/* A client for the service's local API (API.md). */
#ifndef TN_API_H
#define TN_API_H

#include <stddef.h>

/* Sends one request and returns the HTTP status, or 0 without an answer.
 * `body` may be NULL. `out` gets the answer's body. */
int api_call(const char *method, const char *path, const char *body, char *out, size_t size);

#endif
