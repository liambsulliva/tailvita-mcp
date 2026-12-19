cmake_minimum_required(VERSION 3.16)

if(NOT DEFINED CMAKE_TOOLCHAIN_FILE)
  if(DEFINED ENV{VITASDK})
    set(CMAKE_TOOLCHAIN_FILE "$ENV{VITASDK}/share/vita.toolchain.cmake" CACHE PATH "toolchain file")
  else()
    message(FATAL_ERROR "Please define VITASDK to point to your SDK path!")
  endif()
endif()

project(screen_recorder C)
include("${VITASDK}/share/vita.cmake" REQUIRED)
add_compile_options(-Wall -O2 -std=gnu11)

add_executable(bubble device/bubble.c device/test_pattern.c)
target_link_libraries(bubble
  taihen_stub
  SceAppMgr_stub
  SceAudio_stub
  SceDisplay_stub
  m)
# before the modules, because vita.cmake's CONFIG leaks into later calls
vita_create_self(eboot.bin bubble UNSAFE)

add_executable(recorder_shell device/shell_module.c device/clib.c)
target_link_options(recorder_shell PRIVATE -Wl,-q -nostdlib)
target_link_libraries(recorder_shell
  taihen_stub
  SceLibKernel_stub
  SceKernelModulemgr_stub
  SceKernelThreadMgr_stub
  SceIofilemgr_stub
  SceAppMgr_stub
  gcc)
vita_create_self(recorder_shell.suprx recorder_shell
  CONFIG ${CMAKE_CURRENT_SOURCE_DIR}/device/recorder_shell.yml
  UNSAFE)

# the codec stubs are weak, since the system loads that library only when the recording starts
add_executable(recorder_app device/app_module.c device/encoder.c device/pack.c device/clib.c)
target_link_options(recorder_app PRIVATE -Wl,-q -nostdlib)
target_link_libraries(recorder_app
  taihen_stub
  SceLibKernel_stub
  SceKernelModulemgr_stub
  SceKernelThreadMgr_stub
  SceIofilemgr_stub
  SceSysmem_stub
  SceProcessmgr_stub
  SceAppMgr_stub
  SceAudio_stub
  SceDisplay_stub
  SceSysmodule_stub
  SceRtc_stub
  SceAvcodecUser_stub_weak
  SceCodecEngine_stub_weak
  gcc)
vita_create_self(recorder_app.suprx recorder_app
  CONFIG ${CMAKE_CURRENT_SOURCE_DIR}/device/recorder_app.yml
  UNSAFE)

vita_create_vpk(screen-recorder.vpk TVIT00015 eboot.bin
  VERSION 01.00
  NAME "Screen Recorder"
  FILE ${CMAKE_CURRENT_BINARY_DIR}/recorder_app.suprx recorder_app.suprx
  FILE ${CMAKE_CURRENT_BINARY_DIR}/recorder_shell.suprx recorder_shell.suprx)
add_dependencies(screen-recorder.vpk-vpk recorder_app.suprx-self recorder_shell.suprx-self)
