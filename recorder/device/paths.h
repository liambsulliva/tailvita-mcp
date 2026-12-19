#ifndef RECORDER_PATHS_H
#define RECORDER_PATHS_H

#define DATA_FOLDER "ux0:data/screen-recorder"
#define RECORDINGS_FOLDER DATA_FOLDER "/recordings"
#define LOG_PATH DATA_FOLDER "/log.txt"
#define REQUEST_PATH DATA_FOLDER "/request"         // from the agent, read by the SceShell module
#define APP_REQUEST_PATH DATA_FOLDER "/app-request" // from the SceShell module, read in the app
#define STATUS_PATH DATA_FOLDER "/status"           // written by whichever part acted last
#define SHELL_ID_PATH DATA_FOLDER "/shell-module"   // the loaded SceShell module, so a newer one can replace it
#define TEST_PATH DATA_FOLDER "/test"               // "seconds=N" makes the bubble draw the test pattern
#define TEST_LOG_PATH DATA_FOLDER "/test.log"
#define APP_MODULE_PATH DATA_FOLDER "/recorder_app.suprx"
#define SHELL_MODULE_PATH DATA_FOLDER "/recorder_shell.suprx"
#define BUBBLE_ID "TVIT00015"
#define REQUEST_BYTES 512

#endif
