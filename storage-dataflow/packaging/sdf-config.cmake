# find_package(sdf) config — the whole stack, imported targets per lib.
# Consumers pick what they call: sdf::sdf_wm, sdf::sdf_fountain, ...
find_package(Threads REQUIRED)
if(NOT TARGET sdf::sdf_common)
    add_library(sdf::sdf_common STATIC IMPORTED)
    set_target_properties(sdf::sdf_common PROPERTIES
        IMPORTED_LOCATION "${CMAKE_CURRENT_LIST_DIR}/../../libsdf_common.a"
        INTERFACE_INCLUDE_DIRECTORIES "${CMAKE_CURRENT_LIST_DIR}/../../../include")
    set_target_properties(sdf::sdf_common PROPERTIES
        INTERFACE_LINK_LIBRARIES "Threads::Threads")
endif()

foreach(_lib sdf_origin sdf_origin_loopback sdf_origin_http
             sdf_origin_registry sdf_wm sdf_fountain sdf_fluid sdf_arc)
    if(NOT TARGET sdf::${_lib})
        add_library(sdf::${_lib} STATIC IMPORTED)
        set_target_properties(sdf::${_lib} PROPERTIES
            IMPORTED_LOCATION "${CMAKE_CURRENT_LIST_DIR}/../../lib${_lib}.a"
            INTERFACE_INCLUDE_DIRECTORIES "${CMAKE_CURRENT_LIST_DIR}/../../../include")
    endif()
endforeach()

# Vendored RaptorQ archive: the fountain arm's private dep, exported so
# sdf::sdf_fountain links from the install tree (W6.4).
if(NOT TARGET sdf::nanorq)
    add_library(sdf::nanorq STATIC IMPORTED)
    set_target_properties(sdf::nanorq PROPERTIES
        IMPORTED_LOCATION "${CMAKE_CURRENT_LIST_DIR}/../../libnanorq.a")
endif()

# dependency chain (flat; m where math is used)
set_target_properties(sdf::sdf_origin_loopback PROPERTIES
    INTERFACE_LINK_LIBRARIES "sdf::sdf_origin;sdf::sdf_common")
# OpenSSL is listed only when the installed driver was built with
# SDF_HAVE_OPENSSL=ON; the default build stays dependency-free.
set_target_properties(sdf::sdf_origin_http PROPERTIES
    INTERFACE_LINK_LIBRARIES "sdf::sdf_origin;sdf::sdf_common;@SDF_ORIGIN_HTTP_CMAKE_LIBS@")
set_target_properties(sdf::sdf_origin_registry PROPERTIES
    INTERFACE_LINK_LIBRARIES "sdf::sdf_common;sdf::sdf_origin;sdf::sdf_origin_loopback;sdf::sdf_origin_http")
set_target_properties(sdf::sdf_wm PROPERTIES
    INTERFACE_LINK_LIBRARIES "sdf::sdf_common;sdf::sdf_origin_registry")
# Configured from the selected C/Rust LT implementation (W6.8). Rust's
# staticlib needs the native support libraries reported by rustc; the C arm
# retains the original m-only surface.
set(_sdf_fountain_native_libs "@SDF_FOUNTAIN_CMAKE_NATIVE_LIBS@")
set_target_properties(sdf::sdf_fountain PROPERTIES
    INTERFACE_LINK_LIBRARIES "sdf::sdf_common;sdf::nanorq;${_sdf_fountain_native_libs}")
set_target_properties(sdf::sdf_fluid PROPERTIES
    INTERFACE_LINK_LIBRARIES "sdf::sdf_common;sdf::sdf_wm;sdf::sdf_fountain;sdf::sdf_origin_registry;m")
# The Rust sidecar arm needs rustc's native support libraries; the C arm
# keeps the original m-only surface.
set(_sdf_arc_native_libs "@SDF_ARC_CMAKE_NATIVE_LIBS@")
set_target_properties(sdf::sdf_arc PROPERTIES
    INTERFACE_LINK_LIBRARIES "sdf::sdf_common;${_sdf_arc_native_libs}")
