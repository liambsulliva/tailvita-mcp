cmake_minimum_required(VERSION 3.16)
set(CMAKE_TOOLCHAIN_FILE "$ENV{VITASDK}/share/vita.toolchain.cmake" CACHE PATH "toolchain file")
project(tailnet_starter C)
include("${VITASDK}/share/vita.cmake" REQUIRED)

# A test app, never released: cmake -S test/starter -B build/starter && cmake --build build/starter
add_executable(starter main.c ../../app/start.c ../../app/api.c ../../app/ui.c ../../app/json.c)
target_compile_options(starter PRIVATE -Wall -Wextra -O2 -std=gnu11)
target_compile_definitions(starter PRIVATE WITHOUT_CAPTURE MOD_SRC="ux0:app/TVIT00013/tailnet_shell.suprx")
# Room for vita-elf-create's data, as in ../../../build.rs.
target_link_options(starter PRIVATE -Wl,--defsym,__sce_headroom=0x1000)
target_link_libraries(starter
  taihen_stub
  SceBgAppUtil_stub
  SceAppMgr_stub
  SceNet_stub
  SceSysmodule_stub)
vita_create_self(eboot.bin starter UNSAFE)
vita_create_vpk(tailnet-starter.vpk TVIT00016 eboot.bin VERSION 01.00 NAME "Tailnet starter test")
