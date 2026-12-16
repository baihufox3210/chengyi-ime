cmake_minimum_required(VERSION 3.21)
project(chengyi-tsf LANGUAGES CXX RC)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

if(NOT WIN32 OR NOT CMAKE_SIZEOF_VOID_P EQUAL 8 OR
   CMAKE_GENERATOR_PLATFORM MATCHES "ARM" OR CMAKE_SYSTEM_PROCESSOR MATCHES "^(ARM|arm|aarch64)")
  message(FATAL_ERROR "Build the TSF prototype with a Windows x64 compiler.")
endif()

find_program(CARGO cargo REQUIRED)
get_filename_component(REPO_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../.." ABSOLUTE)
set(CARGO_TARGET_DIR "${CMAKE_CURRENT_BINARY_DIR}/cargo")

if(MSVC)
  set(RUST_TARGET x86_64-pc-windows-msvc)
  set(RUST_LIBRARY ime_windows_frontend.lib)
elseif(MINGW)
  set(RUST_TARGET x86_64-pc-windows-gnu)
  set(RUST_LIBRARY libime_windows_frontend.a)
else()
  message(FATAL_ERROR "Use MSVC or MinGW-w64.")
endif()

set(RUST_LIBRARY "${CARGO_TARGET_DIR}/${RUST_TARGET}/release/${RUST_LIBRARY}")
add_custom_target(chengyi-tsf-rust
  COMMAND "${CARGO}" build --release --locked -p ime-windows-frontend
          --target "${RUST_TARGET}" --target-dir "${CARGO_TARGET_DIR}"
  WORKING_DIRECTORY "${REPO_ROOT}"
  BYPRODUCTS "${RUST_LIBRARY}"
  VERBATIM
)

add_library(chengyi-tsf SHARED server.cpp text_service.cpp chengyi-tsf.def resources.rc)
add_dependencies(chengyi-tsf chengyi-tsf-rust)
set_target_properties(chengyi-tsf PROPERTIES PREFIX "" OUTPUT_NAME "chengyi-tsf")
target_compile_definitions(chengyi-tsf PRIVATE UNICODE _UNICODE NOMINMAX _WIN32_WINNT=0x0A00)
set(RUST_SYSTEM_LIBRARIES ws2_32 userenv ntdll dbghelp)
target_link_libraries(chengyi-tsf PRIVATE "${RUST_LIBRARY}" uuid ole32 oleaut32 user32
  gdi32 advapi32 ${RUST_SYSTEM_LIBRARIES})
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
  target_link_libraries(chengyi-tsf-smoke PRIVATE "${RUST_LIBRARY}" uuid ole32 ${RUST_SYSTEM_LIBRARIES})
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

set(CHENGYI_LEXICON "" CACHE FILEPATH "Production Zhuyin lexicon.tsv")
set(CHENGYI_ENGLISH "" CACHE FILEPATH "Production English word list")
install(TARGETS chengyi-tsf RUNTIME DESTINATION ".")
install(FILES "${REPO_ROOT}/LICENSE" "${REPO_ROOT}/THIRD_PARTY_LICENSES.md" DESTINATION ".")
if(CHENGYI_LEXICON)
  install(FILES "${CHENGYI_LEXICON}" DESTINATION "." RENAME lexicon.tsv)
endif()
if(CHENGYI_ENGLISH)
  install(FILES "${CHENGYI_ENGLISH}" DESTINATION "." RENAME english.txt)
endif()
