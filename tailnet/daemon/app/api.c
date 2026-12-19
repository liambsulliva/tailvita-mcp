#include "api.h"

#include <arpa/inet.h>
#include <netinet/in.h>
#include <psp2/io/fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>

#define TOKEN_PATH "ux0:data/tailscale-vita-api/token"
#define PORT 41112
/* POST /logout waits for Tailscale, so this is longer than the rest needs. */
#define TIMEOUT_S 20

static int send_all(int fd, const char *data, size_t len)
{
    while (len) {
        ssize_t n = send(fd, data, len, 0);
        if (n <= 0)
            return 0;
        data += n;
        len -= n;
    }
    return 1;
}

int api_call(const char *method, const char *path, const char *body, char *out, size_t size)
{
    static char buf[4096];
    char token[80];
    struct timeval limit = { TIMEOUT_S, 0 };
    struct sockaddr_in to;
    int fd, len, status = 0;
    char *end;

    out[0] = 0;
    fd = sceIoOpen(TOKEN_PATH, SCE_O_RDONLY, 0);
    if (fd < 0)
        return 0;
    len = sceIoRead(fd, token, sizeof token - 1);
    sceIoClose(fd);
    if (len <= 0)
        return 0;
    token[len] = 0;

    fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0)
        return 0;
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &limit, sizeof limit);
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &limit, sizeof limit);
    memset(&to, 0, sizeof to);
    to.sin_family = AF_INET;
    to.sin_port = htons(PORT);
    to.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (connect(fd, (struct sockaddr *)&to, sizeof to) < 0)
        goto done;
    len = snprintf(buf, sizeof buf,
                   "%s %s HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nAuthorization: Bearer %s\r\n"
                   "Content-Type: application/json\r\nContent-Length: %u\r\nConnection: close\r\n\r\n%s",
                   method, path, PORT, token, body ? (unsigned)strlen(body) : 0, body ? body : "");
    memset(token, 0, sizeof token);
    if (len >= (int)sizeof buf || !send_all(fd, buf, len))
        goto done;
    for (len = 0; len < (int)sizeof buf - 1;) {
        ssize_t n = recv(fd, buf + len, sizeof buf - 1 - len, 0);
        if (n <= 0)
            break;
        len += n;
    }
    buf[len] = 0;
    if (strncmp(buf, "HTTP/1.", 7) != 0 || len < 12)
        goto done;
    end = strstr(buf, "\r\n\r\n");
    if (!end)
        goto done;
    status = atoi(buf + 9);
    snprintf(out, size, "%s", end + 4);
done:
    close(fd);
    return status;
}
