/* Preloaded into one `codeproof` process: names each step the process takes on the log and its lock file, writes it
 * down, and kills or pauses the process at a named step. It changes no result of any call. See README.md.
 *
 * Environment (removed again before main, so that child processes run without it):
 *   CHRONOS_LOG      the log's absolute path; the lock is that path with `.lock`
 *   CHRONOS_EVENTS   the file the events are appended to
 *   CHRONOS_READS    what reading the log without the lock is: `gate-read` or `verify-read`
 *   CHRONOS_FAULTS   `ID kill WHEN STEP AT;` or `ID pause before STEP AT LENGTH;`, times in ns of CLOCK_MONOTONIC
 *   CHRONOS_CLOCK    ns added to CLOCK_REALTIME
 *   CHRONOS_LIE      for check_harness.py only: strike elsewhere than the events say
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

enum when { BEFORE, DURING, AFTER, NEVER };

struct fault {
    int id, pause;
    enum when when;
    char step[32];
    long long at, length;
};

static char log_path[4096], lock_path[4104], reads[32] = "gate-read", lie[32];
static struct fault faults[16];
static int fault_count, events = -1, lock_fd = -1, log_fd = -1, holding;
static const char *last = "";
static long long clock_offset;

static int (*real_open)(const char *, int, ...);
static ssize_t (*real_write)(int, const void *, size_t);
static int (*real_close)(int);
static int (*real_fsync)(int);
static int (*real_unlink)(const char *);
static int (*real_statx)(int, const char *, int, unsigned, struct statx *);
static int (*real_clock)(clockid_t, struct timespec *);

static long long now(void) {
    struct timespec t;
    syscall(SYS_clock_gettime, CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000000000LL + t.tv_nsec;
}

/* One line in one write, so a kill never leaves half of it. */
static void event(const char *text, const void *bytes, size_t n) {
    static const char hex[] = "0123456789abcdef";
    size_t head = strlen(text);
    char *line = malloc(head + 2 * n + 2);
    if (!line) abort();
    memcpy(line, text, head);
    for (size_t i = 0; i < n; i++) {
        unsigned char c = ((const unsigned char *)bytes)[i];
        line[head + 2 * i] = hex[c >> 4];
        line[head + 2 * i + 1] = hex[c & 15];
    }
    line[head + 2 * n] = '\n';
    if (syscall(SYS_write, events, line, head + 2 * n + 1) < 0) abort();
    free(line);
}

static struct fault *due(int pause, enum when when, const char *step) {
    for (int i = 0; i < fault_count; i++) {
        struct fault *f = &faults[i];
        if (f->pause == pause && f->when == when && !strcmp(f->step, step) && f->at <= now()) return f;
    }
    return NULL;
}

static void die(struct fault *f) {
    char text[128];
    snprintf(text, sizeof text, "struck %lld %d", now(), f->id);
    event(text, NULL, 0);
    kill(getpid(), SIGKILL);
    for (;;) pause();
}

/* Called before a step: pauses, then kills. Returns the kill that must strike during the step, if there is one. */
static struct fault *before(const char *step) {
    struct fault *f;
    while ((f = due(1, BEFORE, step))) {
        char text[128];
        f->when = NEVER;
        snprintf(text, sizeof text, "struck %lld %d", now(), f->id);
        event(text, NULL, 0);
        long long length = strcmp(lie, "short-pause") ? f->length : f->length / 10;
        struct timespec t = {length / 1000000000LL, length % 1000000000LL};
        while (nanosleep(&t, &t) && errno == EINTR) {}
    }
    if ((f = due(0, BEFORE, step))) {
        if (!strcmp(lie, "late-kill")) return f;
        die(f);
    }
    return due(0, DURING, step);
}

/* Called after a step, which ran from `from` and gave `result`. */
static void after(const char *step, long long from, long result, const void *bytes, size_t n) {
    char text[160];
    int kept = errno;
    snprintf(text, sizeof text, "step %lld %lld %s %ld ", from, now(), step, result);
    event(text, bytes, n);
    last = step;
    struct fault *f = due(0, AFTER, step);
    if (f) die(f);
    errno = kept;
}

#define REAL(f, name) \
    if (!f) f = dlsym(RTLD_NEXT, name)

static int opened(const char *path, int flags, mode_t mode) {
    REAL(real_open, "open64");
    const char *step = NULL;
    int write_only = (flags & O_ACCMODE) != O_RDONLY;
    const char *base = strrchr(path, '/');
    base = base ? base + 1 : path;
    if (events < 0) return real_open(path, flags, mode);
    if (!strcmp(path, lock_path)) {
        if (flags & O_EXCL) step = "create-lock";
        else if (!write_only) step = holding ? "reread-lock" : strcmp(last, "read-holder") ? "read-holder" : "reread-holder";
    } else if (!strcmp(path, log_path)) {
        if (write_only) return log_fd = real_open(path, flags, mode);
        step = holding ? "read-log" : reads;
    } else if ((flags & O_CREAT) && !strncmp(base, ".codeproof-", 11)) {
        step = "write-decision";
    }
    if (!step) return real_open(path, flags, mode);
    struct fault *f = before(step);
    long long from = now();
    int fd = real_open(path, flags, mode);
    if (f) die(f);
    long result = fd < 0 ? -errno : fd;
    if (!strcmp(step, "create-lock") && fd >= 0) {
        lock_fd = fd;
        holding = 1;
    }
    if (!strcmp(path, log_path) && fd >= 0) {
        struct stat s;
        result = fstat(fd, &s) ? -errno : (long)s.st_size;
    }
    after(step, from, result, NULL, 0);
    return fd;
}

int open64(const char *path, int flags, ...) {
    va_list a;
    va_start(a, flags);
    mode_t mode = va_arg(a, mode_t);
    va_end(a);
    return opened(path, flags, mode);
}

int open(const char *path, int flags, ...) {
    va_list a;
    va_start(a, flags);
    mode_t mode = va_arg(a, mode_t);
    va_end(a);
    return opened(path, flags, mode);
}

/* CodeProof reads the log by looking whether it is there and then opening it, so a fault before the read strikes here.
 * A log that is not there is never opened, and this is then the whole step. */
int statx(int dir, const char *path, int flags, unsigned mask, struct statx *out) {
    REAL(real_statx, "statx");
    /* Rust asks with no path whether statx works. The header says that never happens, hence `volatile`. */
    const char *volatile given = path;
    if (events < 0 || !given || strcmp(path, log_path) || (flags & AT_SYMLINK_NOFOLLOW))
        return real_statx(dir, path, flags, mask, out);
    const char *step = holding ? "read-log" : reads;
    struct fault *f = before(step);
    long long from = now();
    int r = real_statx(dir, path, flags, mask, out);
    if (f) die(f);
    if (r < 0 && errno == ENOENT) after(step, from, -ENOENT, NULL, 0);
    return r;
}

ssize_t write(int fd, const void *bytes, size_t n) {
    REAL(real_write, "write");
    if (events < 0 || fd < 0 || (fd != lock_fd && fd != log_fd)) return real_write(fd, bytes, n);
    const char *step = fd == lock_fd                             ? "write-lock"
                       : n == 1 && *(const char *)bytes == '\n' ? "write-newline"
                                                                 : "write-entry";
    struct fault *f = before(step);
    int half = f && f->when == DURING;
    long long from = now();
    ssize_t r = real_write(fd, bytes, half ? n / 2 : n);
    if (f && !half) die(f);
    after(step, from, r < 0 ? -errno : r, bytes, r < 0 ? 0 : (size_t)r);
    if (f) die(f);
    return r;
}

int fsync(int fd) {
    REAL(real_fsync, "fsync");
    if (events < 0 || fd < 0 || fd != log_fd) return real_fsync(fd);
    struct fault *f = before("sync");
    long long from = now();
    int r = real_fsync(fd);
    if (f) die(f);
    after("sync", from, r ? -errno : 0, NULL, 0);
    return r;
}

int unlink(const char *path) {
    REAL(real_unlink, "unlink");
    if (events < 0 || strcmp(path, lock_path)) return real_unlink(path);
    const char *step = holding ? "remove-lock" : "take-over";
    struct fault *f = before(step);
    long long from = now();
    int r = real_unlink(path);
    if (f) die(f);
    after(step, from, r ? -errno : 0, NULL, 0);
    return r;
}

int close(int fd) {
    REAL(real_close, "close");
    if (fd >= 0 && fd == lock_fd) lock_fd = -1;
    if (fd >= 0 && fd == log_fd) log_fd = -1;
    return real_close(fd);
}

int clock_gettime(clockid_t clock, struct timespec *t) {
    REAL(real_clock, "clock_gettime");
    int r = real_clock(clock, t);
    if (!r && clock_offset && (clock == CLOCK_REALTIME || clock == CLOCK_REALTIME_COARSE)) {
        long long ns = t->tv_sec * 1000000000LL + t->tv_nsec + clock_offset;
        t->tv_sec = ns / 1000000000LL;
        t->tv_nsec = ns % 1000000000LL;
    }
    return r;
}

static void take(const char *name, char *out, size_t n) {
    const char *v = getenv(name);
    if (v && strlen(v) >= n) abort();
    if (v) strcpy(out, v);
    unsetenv(name);
}

__attribute__((constructor)) static void start(void) {
    char path[4096] = "", list[4096] = "", offset[32] = "";
    take("CHRONOS_LOG", log_path, sizeof log_path);
    take("CHRONOS_EVENTS", path, sizeof path);
    take("CHRONOS_READS", reads, sizeof reads);
    take("CHRONOS_FAULTS", list, sizeof list);
    take("CHRONOS_CLOCK", offset, sizeof offset);
    take("CHRONOS_LIE", lie, sizeof lie);
    unsetenv("LD_PRELOAD");
    if (!*path) return;
    snprintf(lock_path, sizeof lock_path, "%s.lock", log_path);
    clock_offset = atoll(offset);
    char *rest = NULL;
    for (char *one = strtok_r(list, ";", &rest); one; one = strtok_r(NULL, ";", &rest)) {
        char kind[8], when[8];
        if (fault_count == 16) abort();
        struct fault *f = &faults[fault_count];
        int got = sscanf(one, "%d %7s %7s %31s %lld %lld", &f->id, kind, when, f->step, &f->at, &f->length);
        f->pause = got && !strcmp(kind, "pause");
        if (got != (f->pause ? 6 : 5)) abort();
        f->when = !strcmp(when, "before") ? BEFORE : !strcmp(when, "during") ? DURING : AFTER;
        fault_count++;
    }
    events = (int)syscall(SYS_openat, AT_FDCWD, path, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0644);
    if (events < 0) abort();
    char text[64];
    snprintf(text, sizeof text, "loaded %lld %d", now(), (int)getpid());
    event(text, NULL, 0);
}

__attribute__((destructor)) static void end(void) {
    if (events < 0) return;
    struct fault *f = before("exit");
    if (f) die(f);
    long long from = now();
    after("exit", from, 0, NULL, 0);
}
