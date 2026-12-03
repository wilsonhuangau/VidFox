//! VidFox core, rewritten in Rust.
//!
//! `no_std` + `alloc` so one code path builds for both the desktop and the Switch
//! (`aarch64-nintendo-switch-freestanding`, which has no Rust std). Everything the OS provides
//! (threads, locks, files, clock, logging) comes from the small C++ host layer in
//! `src/host/host.cpp` through plain C functions, so no libc struct layouts cross the boundary.
//! HTTP goes through libcurl and HTML/XPath through libxml2, both called directly.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod adskip;
mod bangumi;
mod check;
mod curl;
mod douban;
mod download;
mod engine;
mod ffi;
mod host;
mod http;
mod offline;
mod page;
mod player;
mod pool;
mod rule;
mod search;
mod storage;
mod stores;
mod sync;
mod ts;
mod util;
mod vod;
mod xml;

#[cfg(test)]
mod test_host;
#[cfg(test)]
mod tests;

#[cfg(not(test))]
#[global_allocator]
static ALLOC: host::Malloc = host::Malloc;

#[cfg(not(test))]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    host::log(host::LogLevel::Error, &alloc::format!("kazumi-core panic: {info}"));
    host::abort()
}

/// The prebuilt `core` of a stable desktop toolchain is compiled with unwinding and refers to
/// this symbol; panics abort here, so it is never called. (The Switch and PS Vita builds compile `core`
/// itself with panic=abort and does not need it.)
#[cfg(not(any(test, target_os = "horizon", target_os = "vita")))]
#[no_mangle]
pub extern "C" fn rust_eh_personality() {}
