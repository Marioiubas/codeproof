/* Preloaded into one `codeproof` process: names each step the process takes on the log and its lock file, writes it
 * down, and at a named step kills it, pauses it, or has the disk report an error. It changes no other result of any
 * call. See README.md.
 *
 * Environment (removed again before main, so that child processes run without it):
 *   CHRONOS_LOG       the log's absolute path; the lock is that path with `.lock`
 *   CHRONOS_DECISION  the gate's --decision-out, if it has one
 *   CHRONOS_EVENTS    the file the events are appended to
 *   CHRONOS_READS     what reading the log without the lock is: `gate-read`, `verify-read`, or nothing
 *   CHRONOS_FAULTS    `ID kill WHEN STEP AT;`, `ID pause before STEP AT LENGTH;` or `ID fail at STEP AT;`, times in ns of
 *                     CLOCK_MONOTONIC
 *   CHRONOS_CLOCK     ns added to CLOCK_REALTIME
 *   CHRONOS_LIE       for check_harness.py only: do something else than the events say
 *
 * Events, one a line: `loaded NOW PID`, `struck NOW ID`, `closed FROM TO INODE` (the lock file was let go), and
 * `step FROM TO NAME RESULT INODE BYTES`.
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
#include <sys/file.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

enum kind { KILL, PAUSE, FAIL };
enum when { BEFORE, DURING, AFTER, AT, NEVER };

struct fault {
    int id;
    enum kind kind;
    enum when when;
    char step[32];
    long long at, length;
};

static char log_path[4096], lock_path[4104], decision[4096], reads[32], lie[32];
static struct fault faults[16];
static int fault_count, events = -1;
static long long clock_offset;

/* Where the process is. The same system call is another step in another place. */
static int lock_fd = -1;     /* the lock file, made or opened */
static int log_fd = -1;      /* the log, opened to append an entry */
static int back_fd = -1;     /* the log, opened to cut an entry off again */
static int place_fd = -1;    /* the file that will become the decision */
static int refused;          /* the lock file could not be made; the next call looks at the one that is there */
static int named;            /* the lock file was made or taken over by this process */
static int taken;            /* flock gave this process the lock file */
static int checked;          /* it has looked whether that is the file at the path */
static int looked;           /* the log was read without the lock */
static int missing;          /* the log was not there when it was looked for with the lock */
static int have_read;        /* the log was read with the lock */
static int preparing;        /* the decision is being written beside its place */
static int broken;           /* the disk reported an error for the entry: 1, and 2 once it is being taken back */
static int done;             /* the entry is confirmed */
static struct fault *cut;    /* a kill that strikes during `take-over`, which is two calls */
static struct fault *fails;  /* an error of the disk during `take-over` */
static long long since;      /* when a step of several calls began */

static int (*real_open)(const char *, int, ...);
static ssize_t (*real_write)(int, const void *, size_t);
static int (*real_close)(int);
static int (*real_fsync)(int);
static int (*real_unlink)(const char *);
static int (*real_statx)(int, const char *, int, unsigned, struct statx *);
static int (*real_clock)(clockid_t, struct timespec *);
static int (*real_flock)(int, int);
static int (*real_truncate)(int, off64_t);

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

static struct fault *due(enum kind kind, enum when when, const char *step) {
    for (int i = 0; i < fault_count; i++) {
        struct fault *f = &faults[i];
        if (f->kind == kind && f->when == when && !strcmp(f->step, step) && f->at <= now()) return f;
    }
    return NULL;
}

static void struck(struct fault *f) {
    char text[128];
    f->when = NEVER;
    snprintf(text, sizeof text, "struck %lld %d", now(), f->id);
    event(text, NULL, 0);
}

static void die(struct fault *f) {
    struck(f);
    kill(getpid(), SIGKILL);
    for (;;) pause();
}

/* Called before a step: pauses, then kills. Returns the kill that must strike during the step, if there is one. */
static struct fault *before(const char *step) {
    struct fault *f;
    while ((f = due(PAUSE, BEFORE, step))) {
        struck(f);
        long long length = strcmp(lie, "short-pause") ? f->length : f->length / 10;
        struct timespec t = {length / 1000000000LL, length % 1000000000LL};
        while (nanosleep(&t, &t) && errno == EINTR) {}
    }
    if ((f = due(KILL, BEFORE, step))) {
        if (!strcmp(lie, "late-kill")) return f;
        die(f);
    }
    return due(KILL, DURING, step);
}

static long inode(int fd) {
    struct stat s;
    return fd < 0 || fstat(fd, &s) ? 0 : (long)s.st_ino;
}

/* Called after a step, which ran from `from` and gave `result` on the lock file `ino`. */
static void after(const char *step, long long from, long long result, long ino, const void *bytes, size_t n) {
    char text[192];
    int kept = errno;
    snprintf(text, sizeof text, "step %lld %lld %s %lld %ld ", from, now(), step, result, ino);
    event(text, bytes, n);
    struct fault *f = due(KILL, AFTER, step);
    if (f) die(f);
    errno = kept;
}

/* The disk is to report an error at this step. */
static struct fault *failing(const char *step) {
    struct fault *f = due(FAIL, AT, step);
    if (f) struck(f);
    return f && strcmp(lie, "no-error") ? f : NULL;
}

#define REAL(f, name) \
    if (!f) f = dlsym(RTLD_NEXT, name)

static int opened(const char *path, int flags, mode_t mode) {
    REAL(real_open, "open64");
    if (events < 0) return real_open(path, flags, mode);
    int reading = (flags & O_ACCMODE) == O_RDONLY;
    const char *base = strrchr(path, '/');
    base = base ? base + 1 : path;

    if (!strcmp(path, lock_path) && !reading) {
        /* Made, or the one that is there. Looking into it is no step. */
        int makes = flags & O_EXCL;
        const char *step = makes ? "create-lock" : "open-lock";
        struct fault *f = before(step);
        long long from = now();
        int fd = real_open(path, flags, mode);
        if (f) die(f);
        int error = errno;
        refused = makes && fd < 0 && error == EEXIST;
        if (fd >= 0) lock_fd = fd;
        named = taken = checked = 0;
        long ino = inode(fd);
        errno = error;
        after(step, from, fd < 0 ? -error : 0, ino, NULL, 0);
        return fd;
    }
    if (!strcmp(path, log_path)) {
        const char *step = NULL;
        if (!reading) {
            if (broken) return back_fd = real_open(path, flags, mode);
            /* Without O_CREAT it is opened only to be locked. */
            if (flags & O_CREAT) step = "open-log";
        } else if (broken) {
            broken = 2;
            struct fault *f = before("take-back");
            since = now();
            int fd = real_open(path, flags, mode);
            if (f) die(f);
            return fd;
        } else {
            step = checked ? "read-log" : reads;
        }
        if (!step || !*step) return real_open(path, flags, mode);
        struct fault *f = before(step);
        struct stat s;
        int there = !stat(path, &s);
        long long from = now();
        int fd = real_open(path, flags, mode);
        if (f) die(f);
        long long result = fd < 0 ? -errno : 0;
        if (reading) {
            if (checked) have_read = 1;
            else looked = 1;
            if (fd >= 0) result = fstat(fd, &s) ? -errno : s.st_size;
        } else {
            log_fd = fd;
            if (fd >= 0) result = !there;
        }
        after(step, from, result, 0, NULL, 0);
        return fd;
    }
    int fd = real_open(path, flags, mode);
    if (preparing && fd >= 0 && (flags & O_CREAT) && !strncmp(base, ".codeproof-", 11)) place_fd = fd;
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

/* What the lock file at the path is for this process now, by where it is. */
static int looks_at_lock(int dir, const char *path, int flags, unsigned mask, struct statx *out) {
    const char *step = lock_fd < 0 ? (refused ? "open-lock" : "look-lock") : checked ? "reread-lock" : "check-lock";
    if (!strcmp(step, "reread-lock") && done && *decision) {
        /* The decision is put in its place by a call that does not pass here. It is there now, or it will not be. */
        struct stat s;
        if (!stat(decision, &s) && s.st_size > 0) after("write-decision", since, 0, 0, NULL, 0);
    }
    struct fault *f = before(step);
    long long from = now();
    int r = real_statx(dir, path, flags, mask, out);
    if (f) die(f);
    int error = errno;
    long there = r ? 0 : (long)out->stx_ino, own = inode(lock_fd);
    char text[256];
    ssize_t n = lock_fd < 0 ? 0 : pread(lock_fd, text, sizeof text, 0);
    errno = error;
    if (!strcmp(step, "open-lock")) {
        /* The same step opens it, if it is there. */
        if (r && error == ENOENT) {
            refused = 0;
            after(step, from, -error, 0, NULL, 0);
        }
        return r;
    }
    if (!strcmp(step, "look-lock")) {
        after(step, from, r ? -error : 0, there, NULL, 0);
        return r;
    }
    checked = 1;
    after(step, from, there == own, own, text, n < 0 ? 0 : (size_t)n);
    return r;
}

/* CodeProof looks whether the log is there and then opens it, so a fault before the read strikes here. A log that is
 * not there is never opened, and this is then the whole step. With the lock it asks twice: to lock it, and to read it. */
int statx(int dir, const char *path, int flags, unsigned mask, struct statx *out) {
    REAL(real_statx, "statx");
    /* Rust asks with no path whether statx works. The header says that never happens, hence `volatile`. */
    const char *volatile given = path;
    if (events < 0 || !given) return real_statx(dir, path, flags, mask, out);
    if (!strcmp(path, lock_path) && (flags & AT_SYMLINK_NOFOLLOW)) return looks_at_lock(dir, path, flags, mask, out);
    if (*decision && !strcmp(path, decision) && have_read && !preparing && !done && !broken) {
        preparing = 1;
        struct fault *f = before("prepare-decision");
        since = now();
        int r = real_statx(dir, path, flags, mask, out);
        if (f) die(f);
        return r;
    }
    if (strcmp(path, log_path) || (flags & AT_SYMLINK_NOFOLLOW) || (checked ? have_read : looked))
        return real_statx(dir, path, flags, mask, out);
    const char *step = checked ? "read-log" : reads;
    if (!*step) return real_statx(dir, path, flags, mask, out);
    struct fault *f = before(step);
    long long from = now();
    int r = real_statx(dir, path, flags, mask, out);
    if (f) die(f);
    if (r < 0 && errno == ENOENT) {
        if (checked && !missing) {
            missing = 1;
            return r;
        }
        if (checked) have_read = 1;
        else looked = 1;
        after(step, from, -ENOENT, 0, NULL, 0);
    }
    return r;
}

ssize_t write(int fd, const void *bytes, size_t n) {
    REAL(real_write, "write");
    if (events < 0 || fd < 0 || (fd != lock_fd && fd != log_fd && fd != place_fd)) return real_write(fd, bytes, n);
    if (fd == place_fd) {
        if (!failing("prepare-decision")) return real_write(fd, bytes, n);
        if (real_write(fd, bytes, n / 2) < 0) abort();
        after("prepare-decision", since, -ENOSPC, 0, NULL, 0);
        errno = ENOSPC;
        return -1;
    }
    /* A claim has cut the old name off just before. */
    int claims = fd == lock_fd && checked;
    const char *step = fd == log_fd ? "write-entry" : claims ? "take-over" : "write-lock";
    struct fault *f = claims ? cut : before(step), *error = claims ? fails : failing(step);
    struct fault *last = fd == log_fd ? due(KILL, BEFORE, "write-newline") : NULL;
    int half = f && f->when == DURING;
    long long from = claims ? since : now();
    ssize_t r = real_write(fd, bytes, half || error ? n / 2 : last ? n - 1 : n);
    if (f && !half) die(f);
    size_t wrote = r < 0 ? 0 : (size_t)r;
    if (fd == lock_fd) named = 1;
    if (fd == log_fd && error) broken = 1;
    after(step, from, error ? -ENOSPC : r < 0 ? -errno : r, fd == lock_fd ? inode(fd) : 0, bytes, wrote);
    if (f) die(f);
    if (last) die(last);
    if (!error) return r;
    errno = ENOSPC;
    return -1;
}

int ftruncate64(int fd, off64_t size) {
    REAL(real_truncate, "ftruncate64");
    if (events < 0 || fd < 0) return real_truncate(fd, size);
    if (fd == lock_fd && checked && !named) {
        /* The first half of taking a dead writer's file over. Its own name follows. */
        cut = before("take-over");
        fails = failing("take-over");
        since = now();
        return real_truncate(fd, size);
    }
    if (fd == back_fd && failing("take-back")) {
        after("take-back", since, -EIO, 0, NULL, 0);
        errno = EIO;
        return -1;
    }
    return real_truncate(fd, size);
}

int fsync(int fd) {
    REAL(real_fsync, "fsync");
    if (events < 0 || fd < 0) return real_fsync(fd);
    if (fd == place_fd) {
        int r = real_fsync(fd);
        place_fd = -1;
        after("prepare-decision", since, r ? -errno : 0, 0, NULL, 0);
        return r;
    }
    if (fd == back_fd) {
        int r = real_fsync(fd);
        struct stat s;
        if (fstat(fd, &s)) abort();
        /* Whether the entry was cut off is for the harness to see. */
        after("take-back", since, r ? -errno : s.st_size, 0, NULL, 0);
        return r;
    }
    if (fd != log_fd) return real_fsync(fd);
    struct fault *f = before("sync"), *error = failing("sync");
    long long from = now();
    int r = error ? -1 : real_fsync(fd);
    if (error) errno = EIO;
    if (f) die(f);
    if (r) broken = 1;
    else done = 1;
    after("sync", from, r ? -errno : 0, 0, NULL, 0);
    if (done && *decision && (f = before("write-decision"))) die(f);
    since = now();
    return r;
}

int flock(int fd, int how) {
    REAL(real_flock, "flock");
    if (events < 0 || fd < 0 || fd != lock_fd) return real_flock(fd, how);
    struct fault *f = before("take-lock");
    long long from = now();
    int r = real_flock(fd, how);
    if (f) die(f);
    taken = !r;
    after("take-lock", from, r ? -errno : 0, inode(fd), NULL, 0);
    return r;
}

int unlink(const char *path) {
    REAL(real_unlink, "unlink");
    if (events < 0 || strcmp(path, lock_path)) return real_unlink(path);
    struct fault *f = before("remove-lock");
    long long from = now();
    int r = real_unlink(path);
    if (f) die(f);
    after("remove-lock", from, r ? -errno : 0, inode(lock_fd), NULL, 0);
    return r;
}

int close(int fd) {
    REAL(real_close, "close");
    if (events >= 0 && fd >= 0 && fd == lock_fd) {
        char text[128];
        long ino = inode(fd);
        long long from = now();
        int r = real_close(fd);
        lock_fd = -1;
        named = taken = checked = refused = 0;
        snprintf(text, sizeof text, "closed %lld %lld %ld", from, now(), ino);
        event(text, NULL, 0);
        return r;
    }
    if (fd >= 0 && fd == log_fd) log_fd = -1;
    if (fd >= 0 && fd == back_fd) back_fd = -1;
    if (fd >= 0 && fd == place_fd) place_fd = -1;
    return real_close(fd);
}

int clock_gettime(clockid_t clock, struct timespec *t) {
    REAL(real_clock, "clock_gettime");
    int wall = clock == CLOCK_REALTIME || clock == CLOCK_REALTIME_COARSE;
    int step = events >= 0 && wall && have_read && !preparing && log_fd < 0 && !broken && !done;
    struct fault *f = step ? before("read-clock") : NULL;
    long long from = step ? now() : 0;
    int r = real_clock(clock, t);
    if (f) die(f);
    if (!r && wall) {
        long long ns = t->tv_sec * 1000000000LL + t->tv_nsec + clock_offset;
        t->tv_sec = ns / 1000000000LL;
        t->tv_nsec = ns % 1000000000LL;
        if (step) after("read-clock", from, ns, 0, NULL, 0);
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
    take("CHRONOS_DECISION", decision, sizeof decision);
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
        if (got < 5) abort();
        f->kind = !strcmp(kind, "kill") ? KILL : !strcmp(kind, "pause") ? PAUSE : FAIL;
        if (got != (f->kind == PAUSE ? 6 : 5)) abort();
        f->when = !strcmp(when, "before") ? BEFORE : !strcmp(when, "during") ? DURING : !strcmp(when, "after") ? AFTER : AT;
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
    after("exit", from, 0, 0, NULL, 0);
}
