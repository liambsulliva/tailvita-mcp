#ifndef RECORDER_PATHS_H
#define RECORDER_PATHS_H

#define DATA_FOLDER "ux0:data/screen-recorder"
#define RECORDINGS_FOLDER DATA_FOLDER "/recordings"
#define LOG_PATH DATA_FOLDER "/log.txt"
#define REQUEST_PATH DATA_FOLDER "/request" // from the agent, read and deleted by the recorder
#define STATUS_PATH DATA_FOLDER "/status"
#define TEST_PATH DATA_FOLDER "/test" // "seconds=N" and "fps=60|30" for the test app
#define TEST_LOG_PATH DATA_FOLDER "/test.log"
#define REQUEST_BYTES 512

#endif
