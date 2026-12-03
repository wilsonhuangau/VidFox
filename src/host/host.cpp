// The OS layer under the Rust core. Everything here is plain C ABI with only primitive
// arguments, so no libc struct layout ever has to match between C and Rust.
#include "host/host.hpp"

#include <libxml/xmlmemory.h>
#include <pthread.h>

#include <cerrno>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dirent.h>
#include <mutex>
#include <sys/stat.h>
#include <thread>
#include <unistd.h>

#if defined(__SWITCH__) || defined(__PSV__)
#include <malloc.h>
#endif

namespace kz {
namespace {
void stderrSink(int level, const char* msg) {
    static const char* names[] = {"ERROR", "WARN", "INFO", "DEBUG"};
    fprintf(stderr, "[core %s] %s\n", names[level < 0 || level > 3 ? 2 : level], msg);
}
LogSink gSink = stderrSink;
}  // namespace

void setLogSink(LogSink sink) { gSink = sink ? sink : stderrSink; }
}  // namespace kz

extern "C" {

void* kz_host_aligned_alloc(size_t align, size_t size) {
#if defined(__SWITCH__) || defined(__PSV__)
    return memalign(align, size);
#else
    void* p = nullptr;
    return posix_memalign(&p, align, size) == 0 ? p : nullptr;
#endif
}

void* kz_host_mutex_new() { return new std::mutex(); }
void kz_host_mutex_free(void* m) { delete static_cast<std::mutex*>(m); }
void kz_host_mutex_lock(void* m) { static_cast<std::mutex*>(m)->lock(); }
void kz_host_mutex_unlock(void* m) { static_cast<std::mutex*>(m)->unlock(); }

void* kz_host_cond_new() { return new std::condition_variable(); }
void kz_host_cond_free(void* c) { delete static_cast<std::condition_variable*>(c); }
void kz_host_cond_wait(void* c, void* m, uint32_t timeoutMs) {
    // The caller holds m; hand it to a unique_lock for the wait and take it back after.
    std::unique_lock<std::mutex> lk(*static_cast<std::mutex*>(m), std::adopt_lock);
    static_cast<std::condition_variable*>(c)->wait_for(lk, std::chrono::milliseconds(timeoutMs));
    lk.release();
}
void kz_host_cond_notify_all(void* c) { static_cast<std::condition_variable*>(c)->notify_all(); }

struct HostThread {
    pthread_t t;
    void (*fn)(void*);
    void* arg;
};

static void* threadMain(void* p) {
    auto* h = static_cast<HostThread*>(p);
    h->fn(h->arg);
    return nullptr;
}

// Joinable thread with an explicit stack size (libnx cannot detach threads, and its default
// stack is only 128 KB). Returns NULL if the thread could not start.
void* kz_host_spawn(void (*fn)(void*), void* arg, size_t stack) {
    auto* h = new HostThread{{}, fn, arg};
    pthread_attr_t attr;
    pthread_attr_init(&attr);
    if (stack) pthread_attr_setstacksize(&attr, stack);
    int rc = pthread_create(&h->t, &attr, threadMain, h);
    pthread_attr_destroy(&attr);
    if (rc != 0) {
        delete h;
        return nullptr;
    }
    return h;
}

void kz_host_join(void* t) {
    if (!t) return;
    auto* h = static_cast<HostThread*>(t);
    pthread_join(h->t, nullptr);
    delete h;
}

void kz_host_sleep_ms(uint32_t ms) { std::this_thread::sleep_for(std::chrono::milliseconds(ms)); }

uint64_t kz_host_now_ms() {
    return (uint64_t)std::chrono::duration_cast<std::chrono::milliseconds>(
               std::chrono::steady_clock::now().time_since_epoch())
        .count();
}

int64_t kz_host_unix_secs() {
    return (int64_t)std::chrono::duration_cast<std::chrono::seconds>(
               std::chrono::system_clock::now().time_since_epoch())
        .count();
}

}  // extern "C"

// File gate. When quitting, libnx unmounts the SD card; a worker thread still inside fread then
// crashed (Data Abort in _read_r, seen 2026-12-02: a chapter-list thread fell back to its offline
// copy because HTTP had just been shut down). kz_host_io_shutdown closes the gate and waits for
// calls in progress; after that every file call fails without touching the filesystem.
namespace {
std::mutex gIoMutex;
std::condition_variable gIoIdle;
int gIoBusy = 0;
bool gIoClosed = false;

struct IoOp {
    bool ok;
    IoOp() {
        std::lock_guard<std::mutex> l(gIoMutex);
        ok = !gIoClosed;
        if (ok) ++gIoBusy;
    }
    ~IoOp() {
        if (!ok) return;
        std::lock_guard<std::mutex> l(gIoMutex);
        if (--gIoBusy == 0) gIoIdle.notify_all();
    }
    IoOp(const IoOp&) = delete;
    IoOp& operator=(const IoOp&) = delete;
};
}  // namespace

extern "C" {

bool kz_host_io_shutdown(uint32_t timeoutMs) {
    std::unique_lock<std::mutex> l(gIoMutex);
    gIoClosed = true;
    return gIoIdle.wait_for(l, std::chrono::milliseconds(timeoutMs), [] { return gIoBusy == 0; });
}

void* kz_host_fopen(const char* path, const char* mode) {
    IoOp op;
    if (!op.ok) return nullptr;
    FILE* f = fopen(path, mode);
    // The SD card is slow with small writes: buffer writes in larger blocks.
    if (f && std::strpbrk(mode, "wa+")) setvbuf(f, nullptr, _IOFBF, 256 * 1024);
    return f;
}
int kz_host_fflush(void* f) {
    IoOp op;
    return op.ok ? fflush(static_cast<FILE*>(f)) : EOF;
}
int kz_host_fseek(void* f, int64_t off) {
    IoOp op;
    return op.ok ? fseeko(static_cast<FILE*>(f), (off_t)off, SEEK_SET) : -1;
}
int kz_host_truncate(const char* path, int64_t len) {
    IoOp op;
    if (!op.ok) return -1;
    FILE* f = fopen(path, "r+b");
    if (!f) return -1;
    int rc = ftruncate(fileno(f), (off_t)len);
    fclose(f);
    return rc;
}
size_t kz_host_fread(void* f, void* buf, size_t n) {
    IoOp op;
    return op.ok ? fread(buf, 1, n, static_cast<FILE*>(f)) : 0;
}
size_t kz_host_fwrite(void* f, const void* buf, size_t n) {
    IoOp op;
    return op.ok ? fwrite(buf, 1, n, static_cast<FILE*>(f)) : 0;
}
// After the gate closes the FILE is leaked on purpose (the process is ending; its data only ever
// goes to temp files that are renamed into place after a successful close).
int kz_host_fclose(void* f) {
    IoOp op;
    return op.ok ? fclose(static_cast<FILE*>(f)) : EOF;
}

int kz_host_stat(const char* path, int64_t* size, int* isDir) {
    IoOp op;
    if (!op.ok) return -1;
    struct stat st {};
    if (stat(path, &st) != 0) return -1;
    *size = (int64_t)st.st_size;
    *isDir = S_ISDIR(st.st_mode) ? 1 : 0;
    return 0;
}

int kz_host_mkdir(const char* path) {
    IoOp op;
    if (!op.ok) return EIO;
    return mkdir(path, 0755) == 0 ? 0 : errno;
}
int kz_host_rmdir(const char* path) {
    IoOp op;
    return op.ok ? rmdir(path) : -1;
}
int kz_host_unlink(const char* path) {
    IoOp op;
    return op.ok ? remove(path) : -1;
}
int kz_host_rename(const char* from, const char* to) {
    IoOp op;
    return op.ok ? rename(from, to) : -1;
}

int kz_host_list_dir(const char* path, void (*cb)(void*, const char*, int), void* ctx) {
    IoOp op;
    if (!op.ok) return -1;
    DIR* d = opendir(path);
    if (!d) return -1;
    while (dirent* e = readdir(d)) {
        if (strcmp(e->d_name, ".") == 0 || strcmp(e->d_name, "..") == 0) continue;
#ifdef __PSV__
        cb(ctx, e->d_name, SCE_S_ISDIR(e->d_stat.st_mode) ? 1 : 0);  // vitasdk's dirent has no d_type
#else
        cb(ctx, e->d_name, e->d_type == DT_DIR ? 1 : 0);
#endif
    }
    closedir(d);
    return 0;
}

int kz_host_errno() { return errno; }

void kz_host_strerror(int err, char* buf, size_t n) {
    snprintf(buf, n, "%s", strerror(err));
}

const char* kz_host_getenv(const char* name) { return getenv(name); }

void kz_host_log(int level, const char* msg) { kz::gSink(level, msg); }

void kz_host_xml_free(void* p) { xmlFree(p); }

}  // extern "C"
