cmake_minimum_required(VERSION 3.10)
project(kazumi_cli CXX)
set(CMAKE_CXX_STANDARD 17)
set(ROOT ${CMAKE_CURRENT_SOURCE_DIR}/../..)

find_package(CURL REQUIRED)
find_package(LibXml2 REQUIRED)
find_package(Threads REQUIRED)

file(GLOB CORE_SRC ${ROOT}/src/core/*.cpp ${ROOT}/src/host/*.cpp)
# The Rust core: build it first with `cargo build --release` in rust/.
set(RUST_LIB ${ROOT}/rust/target/release/libkazumi_core.a)
add_executable(kazumi_cli main.cpp ${CORE_SRC})
target_include_directories(kazumi_cli PRIVATE ${ROOT}/src ${ROOT}/library/borealis/library/include/borealis/extern)
target_link_libraries(kazumi_cli PRIVATE ${RUST_LIB} CURL::libcurl LibXml2::LibXml2 Threads::Threads)
target_compile_options(kazumi_cli PRIVATE -Wall -Wno-unused-parameter)
