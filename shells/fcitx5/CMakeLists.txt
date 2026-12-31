cmake_minimum_required(VERSION 3.16)
project(fcitx5-chengyi-ime LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
include(GNUInstallDirs)

find_package(Fcitx5Core REQUIRED)
find_package(Fcitx5ModuleNotifications REQUIRED)
find_program(CARGO cargo REQUIRED)

get_filename_component(REPO_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../.." ABSOLUTE)
set(RUST_PROFILE "release" CACHE STRING "cargo profile: release or debug")
set_property(CACHE RUST_PROFILE PROPERTY STRINGS release debug)
if(RUST_PROFILE STREQUAL "release")
  set(CARGO_FLAGS --release)
endif()
if(DEFINED ENV{CARGO_TARGET_DIR})
  set(CARGO_TARGET "$ENV{CARGO_TARGET_DIR}")
else()
  set(CARGO_TARGET "${REPO_ROOT}/target")
endif()
set(FFI_LIB "${CARGO_TARGET}/${RUST_PROFILE}/libime_client_ffi.a")

add_custom_target(ime_client_ffi ALL
  COMMAND "${CARGO}" build --locked -p ime-client-ffi ${CARGO_FLAGS}
  WORKING_DIRECTORY "${REPO_ROOT}"
  BYPRODUCTS "${FFI_LIB}"
  USES_TERMINAL
  COMMENT "Building ime-client-ffi")

add_library(chengyi-ime MODULE src/engine.cpp)
add_dependencies(chengyi-ime ime_client_ffi)
target_compile_options(chengyi-ime PRIVATE -Wall -Wextra)
target_link_libraries(chengyi-ime PRIVATE Fcitx5::Core Fcitx5::Module::Notifications "${FFI_LIB}" pthread dl m)
set_target_properties(chengyi-ime PROPERTIES PREFIX "")

install(TARGETS chengyi-ime DESTINATION "${CMAKE_INSTALL_LIBDIR}/fcitx5")
install(FILES conf/chengyi-ime-addon.conf RENAME chengyi-ime.conf
        DESTINATION "${CMAKE_INSTALL_DATADIR}/fcitx5/addon")

find_program(RSVG_CONVERT rsvg-convert REQUIRED)
set(ICON_THEME_DIR "${CMAKE_CURRENT_SOURCE_DIR}/icons/hicolor")
set(ICON_SOURCE "${ICON_THEME_DIR}/scalable/apps/chengyi-ime.svg")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${ICON_SOURCE}")
file(SHA256 "${ICON_SOURCE}" ICON_HASH)
string(SUBSTRING "${ICON_HASH}" 0 16 ICON_HASH)

foreach(SIZE IN ITEMS 16 22 24 32 48 64 128 256)
  set(ICON_OUTPUT_DIR "${CMAKE_CURRENT_BINARY_DIR}/icons/${SIZE}")
  set(ICON_PNG "${ICON_OUTPUT_DIR}/chengyi-ime-${ICON_HASH}.png")
  add_custom_command(OUTPUT "${ICON_PNG}"
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${ICON_OUTPUT_DIR}"
    COMMAND "${RSVG_CONVERT}" --width "${SIZE}" --height "${SIZE}"
            --output "${ICON_PNG}" "${ICON_SOURCE}"
    DEPENDS "${ICON_SOURCE}"
    VERBATIM)
  list(APPEND ICON_PNGS "${ICON_PNG}")
  install(FILES "${ICON_PNG}" RENAME chengyi-ime.png
          DESTINATION "${CMAKE_INSTALL_DATADIR}/icons/hicolor/${SIZE}x${SIZE}/apps")
endforeach()
add_custom_target(chengyi-icons ALL DEPENDS ${ICON_PNGS})

# Status notifier hosts can load this PNG without a theme lookup. A different
# filename after an artwork change also invalidates cached tray images.
set(TRAY_ICON_NAME "chengyi-ime-${ICON_HASH}.png")
set(TRAY_ICON_PATH "${CMAKE_INSTALL_FULL_DATADIR}/chengyi-ime/icons/${TRAY_ICON_NAME}")
install(FILES "${CMAKE_CURRENT_BINARY_DIR}/icons/128/${TRAY_ICON_NAME}"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/chengyi-ime/icons")
configure_file(conf/chengyi-ime.conf.in chengyi-ime.conf @ONLY)
install(FILES "${CMAKE_CURRENT_BINARY_DIR}/chengyi-ime.conf"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/fcitx5/inputmethod")
install(DIRECTORY "${ICON_THEME_DIR}/scalable" DESTINATION "${CMAKE_INSTALL_DATADIR}/icons/hicolor")
install(DIRECTORY themes/ DESTINATION "${CMAKE_INSTALL_DATADIR}/fcitx5/themes")
