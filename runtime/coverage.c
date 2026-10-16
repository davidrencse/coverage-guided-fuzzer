/* ABI v1, little-endian Linux x86-64. Compile WITHOUT SanitizerCoverage. */
#define _GNU_SOURCE
#include <stdint.h>
#include <stdlib.h>
#include <stdatomic.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <fcntl.h>
#include <unistd.h>

#define MAGIC 0x5a464743u
#define ABI 1u
#define HEADER 32u
static unsigned char *region;
static uint32_t slots;
static uint32_t *registered_start, *registered_stop;

static void fail(void) {
    if (region) atomic_store_explicit((_Atomic uint32_t *)(region + 24), 2, memory_order_release);
    _exit(86);
}

void __sanitizer_cov_trace_pc_guard_init(uint32_t *start, uint32_t *stop) {
    if (start == stop) return;
    if (registered_start) {
        if (start == registered_start && stop == registered_stop) return;
        fail(); /* Multiple instrumented DSOs are unsupported in ABI v1. */
    }
    registered_start = start; registered_stop = stop;
    const char *path = getenv("CGF_COVERAGE");
    if (!path) return; /* Standalone execution is useful for reproduction. */
    int fd = open(path, O_RDWR | O_CLOEXEC | O_NOFOLLOW);
    if (fd < 0) fail();
    struct stat info;
    if (fstat(fd, &info) || !S_ISREG(info.st_mode) || info.st_size < HEADER || info.st_size > HEADER + 16777216) { close(fd); fail(); }
    void *mapped = mmap(NULL, (size_t)info.st_size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    close(fd);
    if (mapped == MAP_FAILED) fail();
    region = mapped;
    uint32_t *words = (uint32_t *)region;
    slots = words[2];
    if (words[0] != MAGIC || words[1] != ABI || slots != (uint64_t)info.st_size - HEADER || slots < 64 || (slots & (slots-1))) fail();
    size_t count = (size_t)(stop-start);
    if (count > slots) fail();
    words[3] = (uint32_t)count;
    uint32_t id = 0;
    for (uint32_t *guard = start; guard < stop; ++guard) *guard = ++id;
    atomic_store_explicit((_Atomic uint32_t *)(region + 24), 1, memory_order_release);
}

void __sanitizer_cov_trace_pc_guard(uint32_t *guard) {
    uint32_t id = *guard;
    if (!id || !region) return;
    if (id > slots) fail();
    atomic_store_explicit((_Atomic unsigned char *)(region + HEADER + id - 1), 1, memory_order_relaxed);
}
