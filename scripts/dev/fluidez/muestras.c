// Where the UI thread of nosbar spends its time: LD_PRELOAD for a bar of a test session
// (`mide perfil`). A cycle counter of the thread itself interrupts it NOSBAR_MUESTRAS_HZ times a
// second of its own work (never while it waits) and the handler writes down who called whom.
// NOSBAR_MUESTRAS=FILE: the samples, `u64 ns, u64 n, u64 pc[62]` each; FILE.maps: what is where.
// cc -O2 -shared -fPIC -o muestras.so muestras.c
#define _GNU_SOURCE
#include <execinfo.h>
#include <fcntl.h>
#include <linux/perf_event.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#define DEEP 62
#define MOST 240000
struct sample { uint64_t ns, n, pc[DEEP]; };
static struct sample *all;
static uint64_t count;
static int counter = -1;

static void hit(int sig, siginfo_t *i, void *c) {
    (void)sig; (void)i; (void)c;
    if (count < MOST) {
        struct sample *s = &all[count];
        struct timespec t;
        clock_gettime(CLOCK_MONOTONIC, &t);
        s->ns = (uint64_t)t.tv_sec * 1000000000u + (uint64_t)t.tv_nsec;
        s->n = (uint64_t)backtrace((void **)s->pc, DEEP);
        count++;
    }
}

__attribute__((constructor)) static void start(void) {
    char *path = getenv("NOSBAR_MUESTRAS"), exe[4096], maps[4200], buf[65536];
    ssize_t n = readlink("/proc/self/exe", exe, sizeof exe - 1);
    // Only the bar: neither its children nor its other commands.
    if (!path || n <= 0) return;
    exe[n] = 0;
    n = open("/proc/self/cmdline", O_RDONLY);
    ssize_t len = read((int)n, buf, sizeof buf); close((int)n);
    if (!strstr(exe, "/nosbar") || len <= 0 || strlen(buf) + 1 != (size_t)len) return;
    unsetenv("LD_PRELOAD");
    int fd = open(path, O_RDWR | O_CREAT | O_TRUNC, 0600);
    if (fd < 0 || ftruncate(fd, sizeof(struct sample) * MOST)) return;
    all = mmap(0, sizeof(struct sample) * MOST, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    close(fd);
    if (all == MAP_FAILED) return;
    void *warm[4]; backtrace(warm, 4);
    snprintf(maps, sizeof maps, "%s.maps", path);
    int in = open("/proc/self/maps", O_RDONLY), out = open(maps, O_WRONLY | O_CREAT | O_TRUNC, 0600);
    while ((len = read(in, buf, sizeof buf)) > 0) if (write(out, buf, (size_t)len) < 0) break;
    close(in); close(out);
    struct sigaction a = {.sa_sigaction = hit, .sa_flags = SA_RESTART | SA_SIGINFO};
    int sig = SIGRTMIN + 7;
    sigaction(sig, &a, 0);
    char *hz = getenv("NOSBAR_MUESTRAS_HZ");
    struct perf_event_attr e = {.type = PERF_TYPE_HARDWARE, .size = sizeof e, .config = PERF_COUNT_HW_CPU_CYCLES,
        .freq = 1, .sample_freq = hz ? (uint64_t)atoi(hz) : 4000, .exclude_kernel = 1, .exclude_hv = 1, .disabled = 1, .wakeup_events = 1};
    counter = (int)syscall(SYS_perf_event_open, &e, 0, -1, -1, PERF_FLAG_FD_CLOEXEC);
    if (counter < 0) { perror("muestras: perf_event_open"); return; }
    struct f_owner_ex me = {F_OWNER_TID, (pid_t)syscall(SYS_gettid)};
    fcntl(counter, F_SETFL, O_ASYNC | O_NONBLOCK);
    fcntl(counter, F_SETSIG, sig);
    fcntl(counter, F_SETOWN_EX, &me);
    ioctl(counter, PERF_EVENT_IOC_ENABLE, 0);
}
