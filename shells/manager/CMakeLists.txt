cmake_minimum_required(VERSION 3.21)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON CACHE BOOL "Export compilation commands for clangd")
project(chengyi-ime-manager LANGUAGES CXX)
if(WIN32)
  enable_language(RC)
endif()

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
include(GNUInstallDirs)

find_package(Qt6 6.5 REQUIRED COMPONENTS Core Concurrent Gui Network Qml Quick QuickControls2)
if(NOT WIN32)
  find_package(Qt6 6.5 REQUIRED COMPONENTS DBus)
endif()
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
if(WIN32)
  include(../cmake/WindowsRustTarget.cmake)
  list(APPEND CARGO_FLAGS --target "${RUST_TARGET}")
  set(FFI_LIB "${CARGO_TARGET}/${RUST_TARGET}/${RUST_PROFILE}/${RUST_LIB_PREFIX}ime_client_ffi${RUST_LIB_SUFFIX}")
  set(FFI_SYSTEM_LIBRARIES ${RUST_WINDOWS_SYSTEM_LIBRARIES})
  file(STRINGS "${REPO_ROOT}/Cargo.toml" CHENGYI_VERSION REGEX "^version = ")
  string(REGEX REPLACE "^version = \"(.*)\"$" "\\1" CHENGYI_VERSION "${CHENGYI_VERSION}")
else()
  set(FFI_LIB "${CARGO_TARGET}/${RUST_PROFILE}/libime_client_ffi.a")
  set(FFI_SYSTEM_LIBRARIES pthread dl m)
endif()

add_custom_target(ime_client_ffi_manager ALL
  COMMAND "${CARGO}" build --locked -p ime-client-ffi ${CARGO_FLAGS}
  WORKING_DIRECTORY "${REPO_ROOT}"
  BYPRODUCTS "${FFI_LIB}"
  USES_TERMINAL
  COMMENT "Building ime-client-ffi")

qt_add_executable(chengyi-ime-manager src/main.cpp src/backend.cpp src/backend.h src/session.cpp src/session.h
  src/models.cpp src/models.h src/modeldownloadtask.cpp src/modeldownloadtask.h src/inputsettings.cpp)
if(WIN32)
  target_sources(chengyi-ime-manager PRIVATE src/releaseupdate.cpp src/releaseupdate.h
    "${REPO_ROOT}/shells/windows-tsf/resources.rc")
else()
  qt_add_resources(chengyi-ime-manager "updater" PREFIX "/" FILES update.sh)
endif()
set(CHENGYI_ICON "${REPO_ROOT}/shells/fcitx5/icons/hicolor/scalable/apps/chengyi-ime.svg")
set_source_files_properties("${CHENGYI_ICON}" PROPERTIES QT_RESOURCE_ALIAS "chengyi-ime.svg")
qt_add_resources(chengyi-ime-manager "brand" PREFIX "/brand" FILES "${CHENGYI_ICON}")
add_dependencies(chengyi-ime-manager ime_client_ffi_manager)
target_include_directories(chengyi-ime-manager PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/src" "${REPO_ROOT}/shells/fcitx5/src")
if(MSVC)
  target_compile_options(chengyi-ime-manager PRIVATE /W4 /utf-8)
else()
  target_compile_options(chengyi-ime-manager PRIVATE -Wall -Wextra)
endif()

qt_policy(SET QTP0001 NEW)
if(Qt6_VERSION VERSION_GREATER_EQUAL 6.8)
  qt_policy(SET QTP0004 NEW)
endif()
set_source_files_properties(qml/Theme.qml PROPERTIES QT_QML_SINGLETON_TYPE TRUE)
qt_add_qml_module(chengyi-ime-manager
  URI ChengyiManager
  VERSION 1.0
  QML_FILES
    qml/Main.qml
    qml/Theme.qml
    qml/Btn.qml
    qml/Icon.qml
    qml/Logo.qml
    qml/Card.qml
    qml/ModelPicker.qml
    qml/Panel.qml
    qml/Elevated.qml
    qml/Sheet.qml
    qml/PageHeader.qml
    qml/PageFrame.qml
    qml/ScrollColumn.qml
    qml/Segmented.qml
    qml/CardTitle.qml
    qml/GroupLabel.qml
    qml/Divider.qml
    qml/Toggle.qml
    qml/SettingLabel.qml
    qml/ToggleRow.qml
    qml/NumberRow.qml
    qml/ChoiceRow.qml
    qml/ActionRow.qml
    qml/FieldFrame.qml
    qml/Field.qml
    qml/ZhuyinField.qml
    qml/ImeInput.qml
    qml/WordAddForm.qml
    qml/ConfirmDialog.qml
    qml/SettingsWriter.qml
    qml/ModelState.qml
    qml/UpdatePanel.qml
    qml/HomePage.qml
    qml/WordsPage.qml
    qml/ModelsPage.qml
    qml/PluginsPage.qml
    qml/SettingsPage.qml)

target_link_libraries(chengyi-ime-manager PRIVATE
  Qt6::Core Qt6::Concurrent Qt6::Gui Qt6::Network Qt6::Qml Qt6::Quick Qt6::QuickControls2
  "${FFI_LIB}" ${FFI_SYSTEM_LIBRARIES})

if(WIN32)
  set_target_properties(chengyi-ime-manager PROPERTIES WIN32_EXECUTABLE TRUE)
  target_compile_definitions(chengyi-ime-manager PRIVATE CHENGYI_VERSION="${CHENGYI_VERSION}" NOMINMAX)
  install(TARGETS chengyi-ime-manager RUNTIME DESTINATION ".")
else()
  target_link_libraries(chengyi-ime-manager PRIVATE Qt6::DBus)
  install(TARGETS chengyi-ime-manager RUNTIME DESTINATION "${CMAKE_INSTALL_BINDIR}")
  install(FILES chengyi-ime-manager.desktop DESTINATION "${CMAKE_INSTALL_DATADIR}/applications")
endif()

if(BUILD_TESTING)
  enable_testing()
  if(NOT WIN32)
    add_test(NAME updater COMMAND bash "${CMAKE_CURRENT_SOURCE_DIR}/tests/update.sh" "${CMAKE_CURRENT_SOURCE_DIR}/update.sh")
    add_test(NAME reload-session COMMAND bash "${REPO_ROOT}/dist/fcitx5/tests/reload-session.sh")
  endif()
  add_executable(test-admin tests/admin.cpp)
  add_dependencies(test-admin ime_client_ffi_manager)
  target_include_directories(test-admin PRIVATE src "${REPO_ROOT}/shells/fcitx5/src")
  target_link_libraries(test-admin PRIVATE Qt6::Core Qt6::Concurrent "${FFI_LIB}" ${FFI_SYSTEM_LIBRARIES})
  add_test(NAME admin COMMAND test-admin)
  add_executable(test-textedit tests/textedit.cpp)
  target_include_directories(test-textedit PRIVATE src)
  target_link_libraries(test-textedit PRIVATE Qt6::Core)
  add_test(NAME textedit COMMAND test-textedit)
  add_executable(test-inputsettings tests/inputsettings.cpp src/inputsettings.cpp)
  target_include_directories(test-inputsettings PRIVATE src)
  target_link_libraries(test-inputsettings PRIVATE Qt6::Core)
  add_test(NAME inputsettings COMMAND test-inputsettings)
  add_executable(test-modeldownload tests/modeldownload.cpp)
  target_include_directories(test-modeldownload PRIVATE src)
  target_link_libraries(test-modeldownload PRIVATE Qt6::Core)
  add_test(NAME modeldownload COMMAND test-modeldownload)
  add_executable(test-modeldownloadtask tests/modeldownloadtask.cpp src/modeldownloadtask.cpp src/modeldownloadtask.h)
  add_dependencies(test-modeldownloadtask ime_client_ffi_manager)
  target_include_directories(test-modeldownloadtask PRIVATE src "${REPO_ROOT}/shells/fcitx5/src")
  target_link_libraries(test-modeldownloadtask PRIVATE Qt6::Core Qt6::Network "${FFI_LIB}" ${FFI_SYSTEM_LIBRARIES})
  add_test(NAME modeldownloadtask COMMAND test-modeldownloadtask)
  add_executable(test-releaseupdate tests/releaseupdate.cpp src/releaseupdate.cpp src/releaseupdate.h)
  target_include_directories(test-releaseupdate PRIVATE src)
  target_link_libraries(test-releaseupdate PRIVATE Qt6::Core Qt6::Network)
  add_test(NAME releaseupdate COMMAND test-releaseupdate)
endif()
