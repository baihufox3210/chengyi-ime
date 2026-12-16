# ggml strips the archive prefix on Windows, but llama-cpp-sys-2 looks for lib*.a
# on the GNU target. Apply the prefix to the targets after ggml configures them.
function(chengyi_prefix_ggml_archives)
  foreach(target IN ITEMS ggml ggml-base ggml-cpu ggml-vulkan)
    if(TARGET "${target}")
      set_target_properties("${target}" PROPERTIES PREFIX "lib")
    endif()
  endforeach()
endfunction()

if(MINGW AND NOT BUILD_SHARED_LIBS)
  cmake_language(DEFER CALL chengyi_prefix_ggml_archives)
endif()
