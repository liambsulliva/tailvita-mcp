#ifndef TN_START_H
#define TN_START_H

typedef enum { START_OK, START_FAILED, START_NEEDS_RESTART, START_UNSUPPORTED } StartResult;

void say(const char *fmt, ...);
/* Asks for the service. START_OK means it is coming up, not that it answers. */
StartResult service_start(void);
int service_is_running(void);
/* Whether the watchdog keeps the service up. */
int service_is_kept(void);

#endif
