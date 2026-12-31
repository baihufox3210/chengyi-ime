cmake_minimum_required(VERSION 3.21)
project(chengyi-tsf LANGUAGES CXX RC)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

if(NOT WIN32)
  message(FATAL_ERROR "The TSF frontend needs a Windows target.")
endif()
include(../cmake/WindowsRustTarget.cmake)

find_program(CARGO cargo REQUIRED)
get_filename_component(REPO_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../.." ABSOLUTE)
set(CARGO_TARGET_DIR "${CMAKE_CURRENT_BINARY_DIR}/cargo")

set(RUST_LIBRARY "${CARGO_TARGET_DIR}/${RUST_TARGET}/release/${RUST_LIB_PREFIX}ime_windows_frontend${RUST_LIB_SUFFIX}")
set(SERVER_EXPORTS chengyi-tsf.def)
if(RUST_TARGET STREQUAL "i686-pc-windows-msvc")
  set(SERVER_EXPORTS chengyi-tsf-x86.def)
endif()
add_custom_target(chengyi-tsf-rust
  COMMAND "${CARGO}" build --release --locked -p ime-windows-frontend
          --target "${RUST_TARGET}" --target-dir "${CARGO_TARGET_DIR}"
  WORKING_DIRECTORY "${REPO_ROOT}"
  BYPRODUCTS "${RUST_LIBRARY}"
  VERBATIM
)

add_library(chengyi-tsf SHARED server.cpp text_service.cpp candidate_ui.cpp "${SERVER_EXPORTS}" resources.rc)
add_dependencies(chengyi-tsf chengyi-tsf-rust)
set_target_properties(chengyi-tsf PROPERTIES PREFIX "" OUTPUT_NAME "chengyi-tsf")
target_compile_definitions(chengyi-tsf PRIVATE UNICODE _UNICODE NOMINMAX _WIN32_WINNT=0x0A00)
target_link_libraries(chengyi-tsf PRIVATE "${RUST_LIBRARY}" uuid ole32 oleaut32 user32
  gdi32 comctl32 ${RUST_WINDOWS_SYSTEM_LIBRARIES})
if(MSVC)
  target_compile_options(chengyi-tsf PRIVATE $<$<COMPILE_LANGUAGE:CXX>:/W4;/utf-8>)
else()
  target_compile_options(chengyi-tsf PRIVATE $<$<COMPILE_LANGUAGE:CXX>:-Wall;-Wextra>)
  target_link_options(chengyi-tsf PRIVATE -static)
endif()

include(CTest)
if(BUILD_TESTING)
  add_executable(chengyi-tsf-smoke tests/smoke.cpp)
  add_dependencies(chengyi-tsf-smoke chengyi-tsf)
  target_include_directories(chengyi-tsf-smoke PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
  target_compile_definitions(chengyi-tsf-smoke PRIVATE UNICODE _UNICODE NOMINMAX _WIN32_WINNT=0x0A00)
  target_link_libraries(chengyi-tsf-smoke PRIVATE "${RUST_LIBRARY}" uuid ole32 ${RUST_WINDOWS_SYSTEM_LIBRARIES})
  if(MSVC)
    target_compile_options(chengyi-tsf-smoke PRIVATE /W4 /utf-8)
  else()
    target_compile_options(chengyi-tsf-smoke PRIVATE -Wall -Wextra)
    target_link_options(chengyi-tsf-smoke PRIVATE -static)
  endif()
  file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/test-data")
  add_test(NAME tsf-dll COMMAND chengyi-tsf-smoke dll)
  add_test(NAME tsf-frontend-abi COMMAND chengyi-tsf-smoke frontend)
  set_tests_properties(tsf-frontend-abi PROPERTIES WORKING_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/test-data")
endif()

set(CHENGYI_LEXICON "" CACHE FILEPATH "Production Zhuyin lexicon (lexicon.bin or lexicon.tsv)")
set(CHENGYI_ENGLISH "" CACHE FILEPATH "Production English word list")
install(TARGETS chengyi-tsf RUNTIME DESTINATION ".")
install(DIRECTORY "${REPO_ROOT}/data/plugins" DESTINATION ".")
install(FILES "${REPO_ROOT}/LICENSE" "${REPO_ROOT}/THIRD_PARTY_LICENSES.md" DESTINATION ".")
if(CHENGYI_LEXICON)
  get_filename_component(LEXICON_EXTENSION "${CHENGYI_LEXICON}" LAST_EXT)
  install(FILES "${CHENGYI_LEXICON}" DESTINATION "." RENAME "lexicon${LEXICON_EXTENSION}")
endif()
if(CHENGYI_ENGLISH)
  install(FILES "${CHENGYI_ENGLISH}" DESTINATION "." RENAME english.txt)
endif()
