# PS Vita packaging shared by the NX Zoo apps (master copy: nx-zoo/shared/psv.cmake; synced
# into <app>/psv/nxzoo_psv.cmake by tools/sync-shared.sh, edit it there).
#
# Built in wiliwili's PSV builder image (vitasdk + SDL2 + PVR_PSP2 GLES2 + libmpv + curl):
#   cmake -B build-psv -G Ninja -DPLATFORM_PSV=ON -DUSE_SYSTEM_SDL2=ON -DCMAKE_BUILD_TYPE=Release
# The app's tools/build_psv.sh runs that (and builds a Rust core first where there is one).

# vitasdk's libcurl.pc asks for an mbedtls.pc that vdpm does not install: link the list by hand.
set(NXZOO_PSV_CURL_LIBS -lcurl -lmbedtls -lmbedx509 -lmbedcrypto -lz)

# System modules the apps call into (network, power, app manager).
set(NXZOO_PSV_SYSTEM_LIBS SceNet_stub SceNetCtl_stub SceSysmodule_stub ScePower_stub SceAppMgr_stub)

# borealis links libpthread as a whole archive; a second copy from pkg-config's -pthread clashes
# ("multiple definition of pthread_setup"). Usage: nxzoo_psv_strip_pthread(MPV_STATIC_LDFLAGS ...)
macro(nxzoo_psv_strip_pthread)
    foreach (_var ${ARGN})
        list(REMOVE_ITEM ${_var} -pthread -lpthread)
    endforeach ()
endmacro()

# Builds <target>.vpk: eboot, LiveArea (psv/sce_sys), app0:resources (the app's resources plus
# borealis' fonts) and app0:module (the PVR_PSP2 GLES driver borealis loads at start).
# Needs VERSION_MAJOR/MINOR/ALTER, PROJECT_TITLE, PROJECT_RESOURCES, BOREALIS_DIR and VITA_TITLEID.
function(nxzoo_psv_package target)
    set(stage ${CMAKE_BINARY_DIR}/psv_stage)
    # Staged at configure time (vita_create_vpk wants the folders to exist) and again on every build.
    file(COPY ${PROJECT_RESOURCES}/ ${BOREALIS_DIR}/resources/ DESTINATION ${stage}/resources)
    file(COPY ${VITASDK}/arm-vita-eabi/suprx/ DESTINATION ${stage}/module)
    add_custom_target(${target}_psv_stage
            COMMAND ${CMAKE_COMMAND} -E copy_directory ${PROJECT_RESOURCES} ${stage}/resources
            COMMAND ${CMAKE_COMMAND} -E copy_directory ${BOREALIS_DIR}/resources ${stage}/resources)
    add_dependencies(${target} ${target}_psv_stage)

    # The Vita wants "XX.YY": 0.4.0 -> 00.40 (single-digit minor and patch).
    set(VITA_VERSION "0${VERSION_MAJOR}.${VERSION_MINOR}${VERSION_ALTER}")
    set(APP_VERSION "${VERSION_MAJOR}.${VERSION_MINOR}.${VERSION_ALTER}")
    configure_file(${CMAKE_CURRENT_SOURCE_DIR}/psv/template.xml.in ${CMAKE_BINARY_DIR}/template.xml)
    # ATTRIBUTE2=12: extended memory mode (the app sets _newlib_heap_size_user to match).
    set(VITA_MKSFOEX_FLAGS "${VITA_MKSFOEX_FLAGS} -d ATTRIBUTE2=12" PARENT_SCOPE)
    set(VITA_MKSFOEX_FLAGS "${VITA_MKSFOEX_FLAGS} -d ATTRIBUTE2=12")
    vita_create_self(${target}.self ${target} UNSAFE NOASLR)
    set(sys ${CMAKE_CURRENT_SOURCE_DIR}/psv/sce_sys)
    vita_create_vpk(${target}.vpk ${VITA_TITLEID} ${target}.self
            VERSION ${VITA_VERSION}
            NAME "${PROJECT_TITLE}"
            FILE ${sys}/icon0.png sce_sys/icon0.png
                 ${sys}/pic0.png sce_sys/pic0.png
                 ${sys}/livearea/contents/bg.png sce_sys/livearea/contents/bg.png
                 ${sys}/livearea/contents/startup.png sce_sys/livearea/contents/startup.png
                 ${CMAKE_BINARY_DIR}/template.xml sce_sys/livearea/contents/template.xml
                 ${stage}/resources resources
                 ${stage}/module module)
endfunction()
