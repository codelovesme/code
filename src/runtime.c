/* Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License. */
/* Runtime support linked into every compiled program. Mirrors src/value.rs's
 * `Value` (the six JSON-shaped kinds) so a compiled program manipulates values
 * identically to the interpreter. Programs themselves are silent unless they
 * emit through a linked module (such as `terminal`, which writes straight to
 * stdout) — there is no bindings dump anymore, so nothing here renders values
 * for display; the only text this file produces is error messages on stderr.
 *
 * Every constructor writes into a caller-owned `CodeValue*` (rather than
 * returning by value) specifically to sidestep C-struct-by-value calling-
 * convention/ABI matching between this file and the LLVM IR that calls it.
 * codegen.rs passes pointers, and reads only three fields itself — `tag` at
 * 0, `number` at 8 and `boolean` after `str` (see its
 * `bool_offset`). See codegen.rs's VALUE_SIZE comment for the size contract.
 */
#define _GNU_SOURCE
#ifdef CODE_WASM
#include "wasm_shim.h"
#else
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#define _CRT_SECURE_NO_WARNINGS
#define _CRT_NONSTDC_NO_WARNINGS
#include <windows.h>
#include <fcntl.h>
#include <io.h>
#include <malloc.h>
#include <sys/stat.h>
#else
#include <dirent.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <sys/mman.h>
#include <unistd.h>
#include <pthread.h>
#endif
#include <math.h>
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef __GLIBC__
#include <malloc.h>
#include <spawn.h>
#endif
#ifdef __APPLE__
#include <mach-o/dyld.h>
#include <malloc/malloc.h>
#endif
#endif

#if defined(__GLIBC__) && !defined(CODE_WASM)
#if __GLIBC_PREREQ(2, 29)
/* A linked-in module that starts a child process (`process`) reaches for
 * `posix_spawn_file_actions_addchdir`, which glibc only spells that way from
 * 2.42; before, it is `..._np`. Rust's standard library refers to it weakly,
 * so alone it links, but the archives of modules built beside it can carry
 * the same name as a strong undefined reference, and then a release build
 * that links `process` with any of them fails. Weak, so a libc that has the
 * real one is not overridden in behaviour: both do the same thing. */
int posix_spawn_file_actions_addchdir_np(posix_spawn_file_actions_t *actions,
                                         const char *path);
__attribute__((weak)) int
posix_spawn_file_actions_addchdir(posix_spawn_file_actions_t *actions,
                                  const char *path) {
    return posix_spawn_file_actions_addchdir_np(actions, path);
}
#endif
#endif

#include "code_abi.h"

#if defined(_WIN32) && !defined(CODE_WASM)
/* Windows: the few POSIX calls this file makes, in Windows' own terms, so
 * the code below reads the same on every system. */
typedef intptr_t ssize_t;
#define RTLD_NOW 0
/* Every descriptor here is a file copied byte for byte, and none is meant
 * for a child: binary, not inherited. */
#define O_CLOEXEC (_O_BINARY | _O_NOINHERIT)
#define open _open
#define read(fd, buf, n) _read((fd), (buf), (unsigned)(n))
#define write(fd, buf, n) _write((fd), (buf), (unsigned)(n))
#define close _close
#define unlink _unlink
#define strdup _strdup

/* A line printed ends in "\n" alone, as `code run` prints it: the C
 * library's text mode would write "\r\n" instead. Every copy of the runtime
 * has a C library of its own (linked in statically), so each sets its own. */
__attribute__((constructor)) static void code_binary_stdio(void) {
    _setmode(_fileno(stdout), _O_BINARY);
    _setmode(_fileno(stderr), _O_BINARY);
}

static char code_dl_error[512];

/* `LoadLibrary` takes backslashes, and searches for a relative name the way
 * it searches for a system library: the path is made whole first, as
 * `dlopen` takes a path with a slash as written. The library's own
 * dependencies are then looked for beside it. */
static void *dlopen(const char *path, int flags) {
    (void)flags;
    char slashed[MAX_PATH * 4], full[MAX_PATH * 4];
    snprintf(slashed, sizeof slashed, "%s", path);
    for (char *c = slashed; *c; c++) {
        if (*c == '/') *c = '\\';
    }
    DWORD n = GetFullPathNameA(slashed, sizeof full, full, NULL);
    const char *name = n > 0 && n < sizeof full ? full : slashed;
    HMODULE lib = LoadLibraryExA(name, NULL, LOAD_WITH_ALTERED_SEARCH_PATH);
    if (!lib) {
        DWORD e = GetLastError();
        int len = snprintf(code_dl_error, sizeof code_dl_error, "error %lu: ", (unsigned long)e);
        FormatMessageA(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, NULL, e, 0,
                       code_dl_error + len, (DWORD)(sizeof code_dl_error - (size_t)len), NULL);
    }
    return (void *)lib;
}
static void *dlsym(void *lib, const char *name) {
    return (void *)(uintptr_t)GetProcAddress((HMODULE)lib, name);
}
static int dlclose(void *lib) {
    return FreeLibrary((HMODULE)lib) ? 0 : -1;
}
static const char *dlerror(void) {
    return code_dl_error;
}

typedef SRWLOCK pthread_mutex_t;
#define PTHREAD_MUTEX_INITIALIZER SRWLOCK_INIT
#define pthread_mutex_init(m, attr) (InitializeSRWLock(m), 0)
#define pthread_mutex_lock(m) AcquireSRWLockExclusive(m)
#define pthread_mutex_unlock(m) ReleaseSRWLockExclusive(m)
typedef CONDITION_VARIABLE pthread_cond_t;
#define PTHREAD_COND_INITIALIZER CONDITION_VARIABLE_INIT
#define pthread_cond_broadcast(c) WakeAllConditionVariable(c)

#define CLOCK_REALTIME 0
#define CLOCK_MONOTONIC 1
static int clock_gettime(int clock, struct timespec *t) {
    if (clock == CLOCK_MONOTONIC) {
        LARGE_INTEGER freq, now;
        QueryPerformanceFrequency(&freq);
        QueryPerformanceCounter(&now);
        t->tv_sec = (time_t)(now.QuadPart / freq.QuadPart);
        t->tv_nsec = (long)((now.QuadPart % freq.QuadPart) * 1000000000LL / freq.QuadPart);
        return 0;
    }
    return timespec_get(t, TIME_UTC) ? 0 : -1;
}

/* Until the absolute `deadline` on `CLOCK_REALTIME`, as POSIX has it. */
static int pthread_cond_timedwait(pthread_cond_t *c, pthread_mutex_t *m,
                                  const struct timespec *deadline) {
    struct timespec now;
    clock_gettime(CLOCK_REALTIME, &now);
    long long ms = (long long)(deadline->tv_sec - now.tv_sec) * 1000
                   + (deadline->tv_nsec - now.tv_nsec) / 1000000;
    if (ms < 0) ms = 0;
    return SleepConditionVariableSRW(c, m, (DWORD)ms, 0) ? 0 : 1;
}

static void *memmem(const void *hay, size_t hay_len, const void *needle, size_t needle_len) {
    const unsigned char *h = (const unsigned char *)hay;
    if (needle_len == 0) return (void *)h;
    for (size_t i = 0; i + needle_len <= hay_len; i++) {
        if (h[i] == *(const unsigned char *)needle && memcmp(h + i, needle, needle_len) == 0) {
            return (void *)(h + i);
        }
    }
    return NULL;
}
#endif

/* A list's or object's count, slots and keys (`code_abi.h`). */
#define LEN(v) code_list_len(v)
#define ITEMS(v) code_list_items(v)
#define KEYS(v) code_list_keys(v)

/* See `code_most_live`. */
#define CODE_MOST_LIVE 64

/* `CodeTag`/`CodeValue`/`CODE_VALUE_SLOT_SIZE` now live in code_abi.h — it's
 * the native-module ABI, so runtime.c and every module built against it (see
 * that header) share one definition instead of two that could drift apart.
 *
 * Must match codegen.rs's VALUE_SIZE exactly. The assert below is the only
 * thing standing between a struct that outgrew the stride and codegen
 * silently reading the wrong slot, so keep it. */
_Static_assert(sizeof(CodeValue) <= CODE_VALUE_SLOT_SIZE,
               "CodeValue outgrew codegen.rs's VALUE_SIZE stride");

static CodeValue *slot_at(void *base, long long index) {
    return (CodeValue *)((char *)base + index * CODE_VALUE_SLOT_SIZE);
}

/* Mirrors what `code run` does on an interpreter `Err(String)`
 * (src/main.rs: `eprintln!("error: {e}"); ExitCode::FAILURE`) — operand
 * types are only known once the program is actually running, so a type
 * mismatch/division-by-zero can only ever be caught here, not at compile
 * time (unlike `verify_defined`'s undefined-variable check).
 *
 * Not `static`: a `.a` static module (see the "Native modules" section
 * below) links directly against the host's own copy of this runtime rather
 * than bringing its own, so it needs this externally visible to raise its
 * own fatal errors the same way `core`'s handlers do. */
#ifndef CODE_WASM
/* Armed only while a `--target shared` build runs its top level (see
 * `code_run_start` below), and only on the thread running it. */
static _Thread_local jmp_buf *start_guard = NULL;
static char start_failure[1280];
static int start_failed = 0;
extern int code_failed;
#endif

_Noreturn void code_runtime_error(const char *message) {
#ifdef CODE_WASM
    code_host_error(message, (unsigned int)strlen(message));
    __builtin_trap();
#else
    fprintf(stderr, "error: %s\n", message);
    if (start_guard) {
        jmp_buf *guard = start_guard;
        start_guard = NULL;
        snprintf(start_failure, sizeof start_failure, "%s", message);
        start_failed = 1;
        longjmp(*guard, 1);
    }
    exit(1);
#endif
}

#ifndef CODE_WASM
/* A held application's top level, run so that its failure is not the end of
 * whoever holds it.
 *
 * A program whose top level fails ends with a non-zero status, and that is
 * right for a program: nothing is left to carry on. A `.so` is not one. Its
 * top level runs inside the process that opened it, on that process's
 * thread, so ending the process ends every other application held beside
 * it. Here the failure goes to the library's own `Exception … =>`, if it has
 * one, and then comes back to this call instead: the stream is abandoned where it stopped,
 * and every later `code_module_dispatch` answers with the failure as an
 * Exception (`code_start_failure`). The module is not usable after that;
 * whoever opened it is expected to unlink it.
 *
 * Abandoned, not unwound: frames the stream was in are skipped, so slots
 * they held are not released. The release point still sweeps the module's
 * globals, and the module is unloaded right after, so what is lost is what
 * an `exit` would have lost too. */
int code_run_start(void (*stream)(void)) {
    jmp_buf here;
    jmp_buf *outer = start_guard;
    start_guard = &here;
    if (setjmp(here) == 0) {
        stream();
        start_guard = outer;
        return 0;
    }
    start_guard = outer;
    code_failed = 0;
    return 1;
}

/* Whether this module's top level failed; when it did and `out` is given,
 * the failure as the Exception every dispatch answers with. */
int code_start_failure(CodeValue *out) {
    if (!start_failed) return 0;
    if (out) {
        char message[sizeof start_failure + 32];
        snprintf(message, sizeof message, "did not start: %s", start_failure);
        code_make_exception(out, "core", message, NULL);
    }
    return 1;
}
#endif

/* ---- The failure channel -------------------------------------------------
 *
 * `code_runtime_error` is `_Noreturn`: a helper that reaches it cannot tell
 * its caller anything, because there is no caller left. That is the whole
 * reason a `.code` program can never respond to its own runtime errors —
 * `10 / 0` ends the process from inside `code_div`, so no `if r ∈ Exception`
 * downstream ever runs.
 *
 * This is the way back. A helper that cannot do its work calls `fail` and
 * returns normally; `code_failed` is left set, and the generated code checks
 * it after every call that can set it (codegen.rs's `check_failed`, which is
 * the only way those helpers are ever called — see `call_fallible`). The
 * failing operation therefore reaches a landing block the caller chose,
 * instead of taking the process with it.
 *
 * In a handler that block makes the failure the handler's answer, or hands it
 * to the `Exception … =>` the handler ends with (`code_take_failure`); at the
 * top level it goes to the program's own (`code_top_failed`).
 *
 * Deliberately NOT in code_abi.h. A `.so` module carries its own copy of this
 * runtime, so a flag set inside one would be set on the *module's* copy and
 * the host would never look at it — a silently swallowed failure. Modules
 * report trouble by returning `code_make_exception`, which needs no channel
 * because a return value already is one. */
int code_failed = 0;
/* The failure's words, whole: a copy on the heap, as long as the message is.
 * A fixed buffer cut long ones (a module path and the loader's reason) where
 * the interpreter kept them, and the message is a value a program reads.
 * `failure_fallback` holds a shortened one only if that copy cannot be made. */
static char failure_fallback[256];
static char *failure_message = failure_fallback;

/* Where the statement that just failed is written, or NULL when the program
 * has no source to point into (a `Program` built by hand).
 *
 * Written by generated code only on a failure's way out (codegen.rs's
 * `unwind_block`), so a statement that works never pays for it, and read by
 * the two places every failure ends in: `code_top_failed` at the top
 * level, where it is the rendered `--> file:line:col` block of `span.rs`, and
 * `code_take_failure` in a handler, where it is `file:line:col` alone. */
const char *code_location = NULL;

/* First failure wins: with a check after every fallible call there is never a
 * second one to lose, but if that ever slips the original cause is the one
 * worth keeping. Copied into a fixed buffer rather than retained by pointer —
 * most callers build their message in a stack buffer. */
static void fail(const char *message) {
    if (!code_failed) {
        size_t n = strlen(message);
        char *copy = malloc(n + 1);
        if (failure_message != failure_fallback) {
            free(failure_message);
        }
        if (copy) {
            memcpy(copy, message, n + 1);
            failure_message = copy;
        } else {
            snprintf(failure_fallback, sizeof failure_fallback, "%s", message);
            failure_message = failure_fallback;
        }
        code_failed = 1;
    }
}

static void make_exception(CodeValue *out, const char *source, const char *message,
                           const CodeValue *inner, const char *at, const char *handler);

/* The `Exception` on its way up, when the failure is one that an emit was
 * answered and nobody there asked about (`code_goes_up`). */
static _Alignas(8) char going_up[CODE_VALUE_SLOT_SIZE];
static int is_going_up = 0;

static int is_failure(const CodeValue *v);
static const CodeValue *find_field(const CodeValue *obj, const char *key);

/* What a failure ends in where somebody takes it: `out` is it, as a value,
 * and the flag is cleared so that whoever that is carries on.
 *
 * `source` is "core" because that is the language's own name for what runs a
 * program's own statements; a module's exceptions name the module instead.
 * `handler` is the class of the handler whose frame this is, NULL at the top.
 * One that comes from further down stays as it is; a module's says no place
 * of its own, and gets this one's. Must agree with interpreter.rs's
 * `Environment::failure`. */
void code_take_failure(CodeValue *out, const char *handler) {
    const char *at = code_location;
    code_location = NULL;
    code_failed = 0;
    if (!is_going_up) {
        make_exception(out, "core", failure_message, NULL, at, handler);
        return;
    }
    CodeValue *failure = (CodeValue *)going_up;
    is_going_up = 0;
    if (find_field(failure, "handler")) {
        handler = NULL;
    }
    if (find_field(failure, "at") || (!at && !handler)) {
        code_copy(out, failure);
    } else {
        long long count = LEN(failure);
        const char **keys = malloc((size_t)(count + 2) * sizeof *keys);
        char *slots = calloc((size_t)(count + 2), CODE_VALUE_SLOT_SIZE);
        if (!keys || !slots) {
            code_runtime_error("out of memory");
        }
        for (long long i = 0; i < count; i++) {
            keys[i] = KEYS(failure)[i];
            code_copy(slot_at(slots, i), slot_at(ITEMS(failure), i));
        }
        if (at) {
            keys[count] = "at";
            code_str_owned(slot_at(slots, count++), at);
        }
        if (handler) {
            keys[count] = "handler";
            code_str_owned(slot_at(slots, count++), handler);
        }
        code_object(out, keys, slots, count);
        for (long long i = 0; i < count; i++) {
            code_release(slot_at(slots, i));
        }
        free(slots);
        free(keys);
    }
    code_release(failure);
    memset(going_up, 0, sizeof going_up);
}

/* An emit nobody asks about a failure under was answered `answer`: when that
 * is one, it is this statement's failure, as it is. */
void code_goes_up(const CodeValue *answer) {
    if (code_failed || !is_failure(answer)) {
        return;
    }
    code_copy((CodeValue *)going_up, answer);
    is_going_up = 1;
    code_failed = 1;
}

/* ---- A failure nobody took ----------------------------------------------
 *
 * It goes to the program's own `Exception … =>`, and without one it is lost:
 * the language writes nothing by itself and ends nothing. Whoever tests a
 * program wants to be told instead (`CODE_TEST`, in a page
 * `code_tell_failures`): then it ends the run. A test whose program has an
 * `Exception … =>` has to be able to fail too: there the run ends for an
 * `assert` that failed, and for whatever ended the top level, whose other
 * lines are not run. Must agree with interpreter.rs's `unowned`. */
#ifdef CODE_WASM
static int told = 0;
void code_tell_failures(void) { told = 1; }
static int tells_failures(void) { return told; }
#else
static int tells_failures(void) {
    static int told = -1;
    if (told < 0) {
        const char *set = getenv("CODE_TEST");
        told = set && *set;
    }
    return told;
}
#endif

/* Whether the program has an `Exception … =>` (`code_set_program_dispatch`). */
static int has_last_handler = 0;
static void (*code_program_dispatch)(CodeValue *out, const CodeValue *particle);

static const char *text_of(const CodeValue *v, const char *name) {
    const CodeValue *field = v->tag == CODE_OBJECT ? find_field(v, name) : NULL;
    return field && field->tag == CODE_STR ? field->str : NULL;
}

static int is_failed_assert(const CodeValue *failure) {
    const char *source = text_of(failure, "source"), *message = text_of(failure, "message");
    return source && message && strcmp(source, "core") == 0 &&
           strcmp(message, "assertion failed") == 0;
}

/* A failure in words, on the heap: what it says, where in which handler it
 * happened, and `block`, the top-level statement it came out of. */
static char *told_of(const CodeValue *failure, const char *block) {
    const char *message = text_of(failure, "message");
    const char *at = text_of(failure, "at"), *handler = text_of(failure, "handler");
    if (!message) message = "";
    if (block && !handler) at = NULL;
    size_t need = strlen(message) + (at ? strlen(at) : 0) + (handler ? strlen(handler) : 0) +
                  (block ? strlen(block) : 0) + 32;
    char *words = malloc(need);
    if (!words) {
        code_runtime_error(message);
    }
    int n = snprintf(words, need, "%s", message);
    if (at && handler) {
        n += snprintf(words + n, need - (size_t)n, "\n  at %s, in '%s'", at, handler);
    } else if (at) {
        n += snprintf(words + n, need - (size_t)n, "\n  at %s", at);
    }
    if (block) {
        snprintf(words + n, need - (size_t)n, "\n%s", block);
    }
    return words;
}

/* The run is over for a failure that was told, and hears what was emitted
 * before it; and one of those asked for the end. */
static int closing = 0, closed = 0;
static void last_heard(void);

static void unowned(const CodeValue *failure, const char *block, int tells) {
    if (closed) return;
    if (closing) tells = 0;
    CodeValue last = {0};
    code_copy(&last, failure);
    if (has_last_handler && !(tells && is_failed_assert(&last))) {
        CodeValue answer = {0};
        code_program_dispatch(&answer, &last);
        if (is_failure(&answer)) {
            code_copy(&last, &answer);
        } else if (!block) {
            tells = 0;
        }
        code_release(&answer);
    }
    if (tells) {
        const char *words = told_of(&last, block);
        last_heard();
        code_runtime_error(words);
    }
    code_release(&last);
}

/* An answer nobody waits for (`heard` is 0), when it is a failure. An
 * `Exception … =>` that fails is not sent its own failure. One that says no
 * place (`code_refuse_handler`) has no `send` to get it from either, and says
 * whose the particle was. */
void code_nobody_took(const CodeValue *particle, const CodeValue *answer, int heard) {
    if (heard || !is_failure(answer) || is_failure(particle)) {
        return;
    }
    const char *source = text_of(answer, "source"), *message = text_of(answer, "message");
    if (source && message && strcmp(source, "core") == 0 && !find_field(answer, "at") &&
        !find_field(answer, "handler")) {
        CodeValue named = {0};
        make_exception(&named, "core", message, NULL, NULL, text_of(particle, "_class"));
        unowned(&named, NULL, tells_failures());
        code_release(&named);
        return;
    }
    unowned(answer, NULL, tells_failures());
}

/* What a landing block ends in at the *top level*. Whoever takes the failure,
 * what is under it there does not run. In a program the handlers still do: a
 * module that serves keeps it up. A library's opener is told that it did not
 * start instead (`code_run_start`). */
void code_top_failed(void) {
    const char *block = code_location;
    char *at = NULL;
    /* `file:line:col` out of `span::render`'s `--> file:line:col`, as
     * `Source::position` spells it: a file somewhere else by its name. */
    const char *from = block ? strstr(block, "--> ") : NULL;
    const char *end = from ? strchr(from, '\n') : NULL;
    if (end) {
        from += 4;
        if (*from == '/' || (from[0] && from[1] == ':' && (from[2] == '\\' || from[2] == '/'))) {
            for (const char *c = from; c < end; c++) {
                if (*c == '/' || *c == '\\') from = c + 1;
            }
        }
        size_t n = (size_t)(end - from);
        at = malloc(n + 1);
        if (at) {
            memcpy(at, from, n);
            at[n] = 0;
        }
    }
    code_location = at;
    CodeValue failure = {0};
    code_take_failure(&failure, NULL);
    free(at);
#ifndef CODE_WASM
    if (start_guard) {
        char *words = told_of(&failure, block);
        snprintf(start_failure, sizeof start_failure, "%s", words);
        free(words);
        start_failed = 1;
        unowned(&failure, block, 0);
        code_release(&failure);
        longjmp(*start_guard, 1);
    }
#endif
    unowned(&failure, block, tells_failures());
    code_release(&failure);
}

/* ---- Reference counting -------------------------------------------------
 *
 * Compound values (non-empty arrays/objects, concatenated strings) live in
 * refcounted heap blocks; every `CodeValue` slot that names one owns exactly
 * one reference to it. Plain refcounting with NO cycle collector is enough
 * here, and always will be: a cycle can only be built by mutating an
 * already-constructed value to point back at something that reaches it, and
 * this language has no mutation at all — values are only ever built bottom
 * up and read afterwards (see memory `new-code-memory-management`).
 *
 * Every reference is created and destroyed inside this file, never by
 * codegen: each constructor below releases whatever its `out` slot held
 * before overwriting it, so a slot reused across loop iterations drops the
 * previous iteration's value automatically. That is what lets codegen.rs
 * hoist all of its allocas into the entry block and reuse them — see
 * `gen_loop`'s comment for why that in turn is what keeps a long loop's
 * memory bounded by program size rather than by iteration count.
 *
 * Codegen then releases every slot as the program's last act, so a finished
 * program owns nothing at all — not because the OS wouldn't reclaim it
 * anyway, but because "owns nothing" is a property `code_check_leaks` can
 * actually test. */

typedef struct {
    /* References. 32 bits: a block held by two billion slots would need
     * 32 GiB of slots first. Generated code reads it (codegen's in-place
     * list writes check it is 1) as the i32 at payload - 16. */
    int rc;
    /* Native: the block's size class in the small-block pool, under its
     * pool's number (POOL_ID_SHIFT); for a malloc'd block MALLOC_ROOM plus
     * its size in 16-byte units, or 0 when that does not fit (see "Small
     * blocks"). Unused in wasm. */
    unsigned int pool_class;
    /* A string block's byte length plus one in its low 58 bits, with a
     * capacity exponent in its high six bits (see `remember_text`), 0
     * until then (`text_length`). An object block's *shape*: the address of
     * the compiler's key list the object was built from, while its keys are
     * still exactly those (`code_object_literal`), 0
     * otherwise. Also what keeps the payload 16-byte aligned, like malloc's. */
    long long text_length;
} CodeHeader;

/* Large objects reuse the shape word for a tagged pointer. The compiler's
 * shape arrays are pointer-aligned, so their low bit is clear. Generated
 * shape checks simply take their generic path for an indexed object. The
 * last two header words and the module ABI remain exactly as before. */
typedef struct {
    long long shape;
    size_t mask;
    long long positions[]; /* position + 1; zero is an empty bucket */
} ObjectIndex;

static CodeHeader *header_of(const void *payload);

static ObjectIndex *object_index(const CodeValue *v) {
    if (!v->heap) return NULL;
    size_t word = (size_t)header_of(v->list)->text_length;
    return (word & 1) ? (ObjectIndex *)(word & ~(size_t)1) : NULL;
}

static long long object_shape(const CodeValue *v) {
    ObjectIndex *index = object_index(v);
    return index ? index->shape : header_of(v->list)->text_length;
}
#define SHAPE_OF(v) object_shape(v)

static void drop_object_index(const CodeValue *v);

/* Blocks currently allocated. Exists only so `code_check_leaks` can turn
 * "the refcounting is correct" into something a test can actually observe —
 * without it, a missing release and a correct release produce identical
 * program output.
 *
 * Bumped atomically because a module with a thread of its own allocates from
 * that thread — `code_emit_inbound` deep-copies the pushed particle on
 * whichever thread pushed it (see the "Inbound" section). A plain `++` there
 * is a data race, and a lost increment would make `CODE_CHECK_LEAKS` report
 * a leak that never happened, or miss one that did. Relaxed ordering is
 * enough: nothing is published through this counter, it is only read once at
 * exit, after every thread that could touch it has been shut out
 * (`code_native_close`). */
static long long live_blocks = 0;

/* Counted only when CODE_CHECK_LEAKS is set (the test harness sets it for
 * every fixture): an atomic add on every allocation and every free was a
 * tenth of binary_trees' time, for a number nothing else
 * reads. Decided on first use, before any block exists, and the same for the
 * whole run. */
static int blocks_counted_flag = -1;

static int blocks_counted(void) {
    int counted = __atomic_load_n(&blocks_counted_flag, __ATOMIC_RELAXED);
    if (__builtin_expect(counted < 0, 0)) {
        counted = getenv("CODE_CHECK_LEAKS") != NULL;
        __atomic_store_n(&blocks_counted_flag, counted, __ATOMIC_RELAXED);
    }
    return counted;
}

#define code_blocks_add(n) \
    (blocks_counted() ? (void)__atomic_add_fetch(&live_blocks, (n), __ATOMIC_RELAXED) : (void)0)
#define code_blocks_read() __atomic_load_n(&live_blocks, __ATOMIC_RELAXED)

/* ---- Small blocks ------------------------------------------------------
 *
 * Every list, object and text is a block, and most are small: a two-field
 * object was 92 bytes. Allocating and freeing each through malloc cost about
 * 370 instructions a block (binary_trees) — as much as C pays,
 * and the whole of what C's version of that benchmark costs. A block of up
 * to POOL_MAX bytes now comes from a free list per size, 16 bytes apart,
 * carved out of 16 KiB chunks kept for the program's life, one size to a
 * chunk and every chunk on a 64-byte line, so each 64-byte block is one
 * cache line (binary_trees: L1 misses −26%); a bigger one is malloc's as
 * before.
 *
 * A block's size class is in its header (`pool_class`; a malloc'd block's
 * size there instead, see MALLOC_ROOM), so a block is exactly its header
 * and payload: a two-field object is 64 bytes, one cache line (it was 80
 * with an 8-byte tag in front, and 112 with its keys copied in;
 * binary_trees). The module ABI is
 * unchanged: a module has its own copy of this runtime and frees only what
 * it allocated (code_abi.h), so no block crosses between two pools.
 *
 * The lists are per thread, so the common case takes no lock: a thread
 * allocates from its own lists and frees back to them. A pool block's
 * `pool_class` also names the pool it came from (`POOL_ID_SHIFT`, read from
 * the header the free already has in hand; codegen's `append_in_line`
 * masks it off), so a block freed on *another* thread goes home instead of
 * joining the freeing thread's lists: it is pushed, lock-free, on its pool's
 * `remote` stack, and the pool takes the whole stack back the next time one
 * of its lists runs dry (`pool_take_remote`). Without that, a
 * module thread that builds values the program frees — every inbound push,
 * every `later` request — carved fresh chunks forever while the program's
 * lists grew without end, 120 MB an hour in a busy server. Checking
 * where a block belongs costs binary_trees about 2%.
 *
 * A free block keeps its `pool_class`: every list is linked through its
 * `text_length` word, so taking one off a list writes nothing.
 *
 * A thread that ends leaves its pool behind (`thread_leaving`, run at thread
 * exit), lists and chunks and all; the next thread that needs a pool adopts
 * it instead of making one. A pool is never freed: there are only ever as
 * many as there were threads at once, and its chunks hold blocks that may
 * still be alive anywhere. So a server that starts a thread per request
 * keeps a bounded number of pools, not one per request.
 *
 * wasm has its own small-block allocator in `wasm_shim.h`, under `malloc`;
 * this is only for native builds. */
#ifndef CODE_WASM
#define POOL_CLASSES 32
#define POOL_MAX ((size_t)POOL_CLASSES * 16)
#define POOL_CHUNK ((size_t)16 * 1024)
/* A pool block's `pool_class`: its size class in the low bits, its pool's
 * number above them. More pools than numbers would take that many threads
 * alive at once. */
#define POOL_CLASS_MASK 63u
#define POOL_ID_SHIFT 6
#define POOL_IDS ((unsigned int)1 << 16)

typedef struct CodePool {
    /* Blocks other threads freed. Pushed by any thread, taken whole by
     * whichever thread owns the pool. */
    CodeHeader *remote;
    /* A pool whose thread ended: its lists, kept for the thread that adopts
     * it, and the next orphan. */
    void *free[POOL_CLASSES + 1];
    char *at[POOL_CLASSES + 1];
    char *end[POOL_CLASSES + 1];
    struct CodePool *next_orphan;
    /* This pool's number, shifted into place for `pool_class`. */
    unsigned int tag;
    /* Counted only under CODE_CHECK_LEAKS (`pool_check`), per size class:
     * blocks carved fresh from a chunk, blocks of this pool alive now
     * (any thread may free one, so atomic), and the most ever alive at once
     * (written only by the owning thread, the only one that allocates). */
    long long made[POOL_CLASSES + 1];
    long long live[POOL_CLASSES + 1];
    long long peak[POOL_CLASSES + 1];
} CodePool;

static __thread void *pool_free[POOL_CLASSES + 1];
static __thread char *pool_at[POOL_CLASSES + 1];
static __thread char *pool_end[POOL_CLASSES + 1];
/* This thread's pool, or NULL before its first small block (and again once
 * it has been left behind at exit), and that pool's `tag` (0 with none). */
static __thread CodePool *pool_self;
static __thread unsigned int pool_tag;

static pthread_mutex_t pool_orphans_lock = PTHREAD_MUTEX_INITIALIZER;
static CodePool *pool_orphans;
/* Every pool by number, so a free on any thread can find a block's home. */
static CodePool *pool_table[POOL_IDS];
static unsigned int pool_count;
/* Under CODE_CHECK_LEAKS (`pool_check`), with `pool_orphans_lock` held:
 * pools a thread holds now, and the most ever held at once. A new pool is
 * made only when no finished thread left one behind, so there are never more
 * pools than threads that once held one at the same time. */
static unsigned int pools_held;
static unsigned int pools_held_peak;
static int pool_key_made;
#ifdef _WIN32
static DWORD pool_key;
/* Set before the key is freed: see `pool_forget_key`. */
static int pool_key_gone;
#else
static pthread_key_t pool_key;
#endif

/* A malloc'd block's `pool_class`: this bit, and its size in 16-byte
 * units, so growing a long list need not ask malloc how big it is each
 * time (`malloc_usable_size` was a twentieth of binary_trees). */
#define MALLOC_ROOM 0x80000000u

static unsigned int block_class(const CodeHeader *h) {
    unsigned int cls = h->pool_class;
    return cls & MALLOC_ROOM ? 0 : cls & POOL_CLASS_MASK;
}

static unsigned int malloc_room_mark(size_t bytes) {
    size_t units = bytes >> 4;
    return units < MALLOC_ROOM ? MALLOC_ROOM | (unsigned int)units : 0;
}

/* Whether this thread has asked for `thread_leaving` at its exit. */
static __thread int thread_hooked;

static void release_stack_drop(void);

/* Run on a thread's way out: `code_release`'s work stack is freed, the
 * thread's lists go into its pool, and the pool onto the orphans for the
 * next thread. Anything this thread frees after this point is another
 * thread's free, and goes home through `remote`; anything it allocates
 * after it adopts a pool again, and asks again to be told. */
#ifdef _WIN32
static void NTAPI thread_leaving(void *arg) {
#else
static void thread_leaving(void *arg) {
#endif
    (void)arg;
#ifdef _WIN32
    if (__atomic_load_n(&pool_key_gone, __ATOMIC_ACQUIRE)) {
        return;
    }
#endif
    thread_hooked = 0;
    release_stack_drop();
    CodePool *pool = pool_self;
    if (!pool) {
        return;
    }
    memcpy(pool->free, pool_free, sizeof pool_free);
    memcpy(pool->at, pool_at, sizeof pool_at);
    memcpy(pool->end, pool_end, sizeof pool_end);
    memset(pool_free, 0, sizeof pool_free);
    memset(pool_at, 0, sizeof pool_at);
    memset(pool_end, 0, sizeof pool_end);
    pool_self = NULL;
    pool_tag = 0;
    pthread_mutex_lock(&pool_orphans_lock);
    pool->next_orphan = pool_orphans;
    pool_orphans = pool;
    if (pools_held) {
        pools_held--;
    }
    pthread_mutex_unlock(&pool_orphans_lock);
}

/* A module's copy of this runtime can be unloaded (`dlclose`) while
 * threads that used it live on; a thread-exit hook left pointing into it
 * would run unmapped code. Forgetting the key first means those pools are
 * simply never adopted — the module is gone, so nothing would. */
#ifdef _WIN32
/* Registered with `atexit` when the key is made: in a DLL that runs as the
 * DLL is unloaded. `FlsFree` itself calls the hook, here, once for every
 * thread that asked for it, so the hook is told to do nothing first: at
 * process exit a thread may have been ended while it held the lock. Without
 * this, a program that had unloaded a module crashed as it ended. */
static void pool_forget_key(void) {
    __atomic_store_n(&pool_key_gone, 1, __ATOMIC_RELEASE);
    FlsFree(pool_key);
}
#else
__attribute__((destructor)) static void pool_forget_key(void) {
    if (__atomic_load_n(&pool_key_made, __ATOMIC_ACQUIRE)) {
        pthread_key_delete(pool_key);
    }
}
#endif

/* Ask for `thread_leaving` when this thread ends: once per thread, the
 * first time it has something of its own to give back. */
static __attribute__((noinline)) void thread_hook_here(void) {
    if (thread_hooked) {
        return;
    }
    if (!__atomic_load_n(&pool_key_made, __ATOMIC_ACQUIRE)) {
        pthread_mutex_lock(&pool_orphans_lock);
        if (!pool_key_made) {
#ifdef _WIN32
            pool_key = FlsAlloc(thread_leaving);
            int made = pool_key != FLS_OUT_OF_INDEXES;
            if (made && atexit(pool_forget_key) != 0) {
                FlsFree(pool_key);
                made = 0;
            }
#else
            int made = pthread_key_create(&pool_key, thread_leaving) == 0;
#endif
            if (!made) {
                pthread_mutex_unlock(&pool_orphans_lock);
                code_runtime_error("out of thread-local slots");
            }
            __atomic_store_n(&pool_key_made, 1, __ATOMIC_RELEASE);
        }
        pthread_mutex_unlock(&pool_orphans_lock);
    }
    /* Any non-null value: the hook runs only for a thread that set one. */
#ifdef _WIN32
    FlsSetValue(pool_key, (void *)1);
#else
    pthread_setspecific(pool_key, (void *)1);
#endif
    thread_hooked = 1;
}

/* This thread's first small block: adopt a pool a finished thread left, or
 * make one, and ask to be told when this thread ends. */
static __attribute__((noinline)) CodePool *pool_attach(void) {
    thread_hook_here();
    pthread_mutex_lock(&pool_orphans_lock);
    CodePool *pool = pool_orphans;
    if (pool) {
        pool_orphans = pool->next_orphan;
    } else if (pool_count + 1 < POOL_IDS && (pool = calloc(1, sizeof(CodePool)))) {
        pool_count++;
        pool->tag = pool_count << POOL_ID_SHIFT;
        pool_table[pool_count] = pool;
    }
    if (pool && blocks_counted() && ++pools_held > pools_held_peak) {
        pools_held_peak = pools_held;
    }
    pthread_mutex_unlock(&pool_orphans_lock);
    if (!pool) {
        code_runtime_error("out of memory");
    }
    memcpy(pool_free, pool->free, sizeof pool_free);
    memcpy(pool_at, pool->at, sizeof pool_at);
    memcpy(pool_end, pool->end, sizeof pool_end);
    pool->next_orphan = NULL;
    pool_self = pool;
    pool_tag = pool->tag;
    return pool;
}

/* Everything other threads have freed back to this thread's pool, onto its
 * lists. 1 when there was anything. */
static int pool_take_remote(CodePool *pool) {
    if (!__atomic_load_n(&pool->remote, __ATOMIC_RELAXED)) {
        return 0;
    }
    CodeHeader *h = __atomic_exchange_n(&pool->remote, NULL, __ATOMIC_ACQUIRE);
    int any = h != NULL;
    while (h) {
        CodeHeader *next = (CodeHeader *)(uintptr_t)h->text_length;
        unsigned int cls = h->pool_class & POOL_CLASS_MASK;
        h->text_length = (long long)(uintptr_t)pool_free[cls];
        pool_free[cls] = h;
        h = next;
    }
    return any;
}

static CodeHeader *block_carve(size_t bytes);

/* CODE_CHECK_LEAKS' view of the pools. A pool carves a fresh block only when
 * its lists and its `remote` stack are both empty, so every block it made
 * before is alive, or on its way home from another thread's free: `made`
 * never passes `peak` by more than the blocks in flight, at most one per
 * thread. A pool that carves while its blocks wait somewhere it cannot reach
 * them — another thread's lists (2.38.0), a pool lost with its thread — makes
 * more than it ever used, and `pool_check` says so at exit. Off, this is one
 * load and a branch not taken on each allocation and free. */
static inline int pool_counted(void) {
    return __builtin_expect(__atomic_load_n(&blocks_counted_flag, __ATOMIC_RELAXED) > 0, 0);
}

static __attribute__((noinline)) void pool_note_new(CodeHeader *h) {
    unsigned int word = h->pool_class;
    unsigned int cls = word & POOL_CLASS_MASK;
    if ((word & MALLOC_ROOM) || !cls) {
        return;
    }
    CodePool *pool = pool_table[word >> POOL_ID_SHIFT];
    long long now = __atomic_add_fetch(&pool->live[cls], 1, __ATOMIC_RELAXED);
    if (now > pool->peak[cls]) {
        pool->peak[cls] = now;
    }
}

static __attribute__((noinline)) void pool_note_free(CodeHeader *h) {
    unsigned int word = h->pool_class;
    unsigned int cls = word & POOL_CLASS_MASK;
    if ((word & MALLOC_ROOM) || !cls) {
        return;
    }
    __atomic_sub_fetch(&pool_table[word >> POOL_ID_SHIFT]->live[cls], 1, __ATOMIC_RELAXED);
}

/* At exit, under CODE_CHECK_LEAKS: the first pool and size class that made
 * more blocks than it ever had alive at once (beyond one in flight per
 * pool), written into `msg`; 0 when every pool reused what it freed. */
static int pool_check(char *msg, size_t room) {
    pthread_mutex_lock(&pool_orphans_lock);
    unsigned int pools = pool_count;
    unsigned int held_peak = pools_held_peak;
    pthread_mutex_unlock(&pool_orphans_lock);
    if (pools > held_peak) {
        snprintf(msg, room,
                 "%u thread pool(s) made while finished threads' pools sat unused "
                 "(made %u, never more than %u threads holding one at once)",
                 pools - held_peak, pools, held_peak);
        return 1;
    }
    for (unsigned int id = 1; id <= pools; id++) {
        CodePool *pool = pool_table[id];
        if (!pool) {
            continue;
        }
        for (unsigned int cls = 1; cls <= POOL_CLASSES; cls++) {
            long long made = pool->made[cls];
            long long peak = pool->peak[cls];
            if (made > peak + (long long)pools) {
                snprintf(msg, room,
                         "%lld heap block(s) of %u bytes made while freed ones sat unused "
                         "(made %lld, never more than %lld alive at once)",
                         made - peak, cls * 16, made, peak);
                return 1;
            }
        }
    }
    return 0;
}

/* A block for a header and `bytes` after it (`bytes` counts the header),
 * its `pool_class` set (a free block kept its own). A freed block of the
 * size, when there is one, with no call; otherwise `block_carve`. */
static inline CodeHeader *block_new(size_t bytes) {
    CodeHeader *h = NULL;
    if (bytes <= POOL_MAX) {
        unsigned int cls = (unsigned int)((bytes + 15) >> 4);
        h = pool_free[cls];
        if (h) {
            pool_free[cls] = (void *)(uintptr_t)h->text_length;
        }
    }
    if (!h) {
        h = block_carve(bytes);
    }
    if (pool_counted() && h) {
        pool_note_new(h);
    }
    return h;
}

static __attribute__((noinline)) CodeHeader *block_carve(size_t bytes) {
    CodeHeader *h;
    if (bytes <= POOL_MAX) {
        unsigned int cls = (unsigned int)((bytes + 15) >> 4);
        size_t size = (size_t)cls << 4;
        CodePool *pool = pool_self ? pool_self : pool_attach();
        /* Blocks freed elsewhere first: an adopted pool's lists, or what
         * other threads sent home. */
        if (!pool_free[cls]) {
            pool_take_remote(pool);
        }
        if (pool_free[cls]) {
            h = pool_free[cls];
            pool_free[cls] = (void *)(uintptr_t)h->text_length;
            return h;
        }
        if ((size_t)(pool_end[cls] - pool_at[cls]) < size) {
            /* On a 64-byte line, so a 64-byte block is one line. Chunks
             * are never freed, so the start malloc gave is not kept. Not on
             * a 16 KiB boundary: chunks that all start alike crowd the same
             * cache sets (binary_trees 5% slower). */
            char *chunk = malloc(POOL_CHUNK + 64);
            if (!chunk) {
                return NULL;
            }
            chunk = (char *)(((uintptr_t)chunk + 63) & ~(uintptr_t)63);
            pool_at[cls] = chunk;
            pool_end[cls] = chunk + POOL_CHUNK;
        }
        h = (CodeHeader *)pool_at[cls];
        pool_at[cls] += size;
        h->pool_class = cls | pool->tag;
        if (pool_counted()) {
            pool->made[cls]++;
        }
        return h;
    }
    bytes = (bytes + 15) & ~(size_t)15;
    h = malloc(bytes);
    if (!h) {
        return NULL;
    }
    h->pool_class = malloc_room_mark(bytes);
    return h;
}

/* Another thread's block: onto its pool's `remote` stack. */
static __attribute__((noinline)) void block_send_home(CodeHeader *h, CodePool *owner) {
    CodeHeader *top = __atomic_load_n(&owner->remote, __ATOMIC_RELAXED);
    do {
        h->text_length = (long long)(uintptr_t)top;
    } while (!__atomic_compare_exchange_n(&owner->remote, &top, h, 1, __ATOMIC_RELEASE,
                                          __ATOMIC_RELAXED));
}

/* `mine` is this thread's `pool_tag`, read once by a caller that frees
 * many blocks in a row. */
static inline void block_free_as(CodeHeader *h, unsigned int mine) {
    if (pool_counted()) {
        pool_note_free(h);
    }
    unsigned int word = h->pool_class;
    unsigned int cls = word & POOL_CLASS_MASK;
    /* A pool block: no MALLOC_ROOM bit, and a class (a malloc'd block too
     * big to mark has a word of 0). */
    if (!(word & MALLOC_ROOM) && cls) {
        if (__builtin_expect((word & ~POOL_CLASS_MASK) != mine, 0)) {
            block_send_home(h, pool_table[word >> POOL_ID_SHIFT]);
            return;
        }
        h->text_length = (long long)(uintptr_t)pool_free[cls];
        pool_free[cls] = h;
        return;
    }
    free(h);
}

static void block_free(CodeHeader *h) {
    block_free_as(h, pool_tag);
}
#else
static CodeHeader *block_new(size_t bytes) {
    return malloc(bytes);
}
static void block_free(CodeHeader *h) {
    free(h);
}
#define block_free_as(h, mine) block_free(h)
#endif

static inline void *heap_alloc(size_t bytes) {
    /* Counted first: whether to count is decided on the first block, and
     * `block_new` counts by pool only once that is known. */
    code_blocks_add(1);
    CodeHeader *h = block_new(sizeof(CodeHeader) + bytes);
    if (!h) {
        code_runtime_error("out of memory");
    }
    h->rc = 1;
    h->text_length = 0;
    return (char *)h + sizeof(CodeHeader);
}

static CodeHeader *header_of(const void *payload) {
    return (CodeHeader *)((char *)payload - sizeof(CodeHeader));
}

static void drop_object_index(const CodeValue *v) {
    ObjectIndex *index = object_index(v);
    if (index) {
        header_of(v->list)->text_length = index->shape;
        free(index);
        code_blocks_add(-1);
    }
}

/* The single block a heap-owning value refers to. A list's or an object's
 * is its `CodeList`: the count, then the slots, then (an object's) its keys
 * — one allocation, so one refcount covers it all. */
static void *heap_block(const CodeValue *v) {
    switch (v->tag) {
    case CODE_STR:
        return (void *)v->str;
    case CODE_ARRAY:
    case CODE_OBJECT:
        return v->list;
    default:
        return NULL;
    }
}

/* A list block for `len` elements (left for the caller to fill), with
 * `extra` bytes after the slots: an object's key pointers and characters. */
static CodeList *list_alloc(long long len, size_t extra) {
    CodeList *list = heap_alloc(sizeof(CodeList) + (size_t)len * CODE_VALUE_SLOT_SIZE + extra);
    list->len = len;
    list->keys = NULL;
    return list;
}

void code_retain(const CodeValue *v) {
    if (v->heap) {
        header_of(heap_block(v))->rc++;
    }
}

/* ---- Iterative traversal --------------------------------------------------
 *
 * `code_release` and `code_values_equal` both walk a value's children, and
 * both used to recurse. Nesting depth is bounded only by a loop's iteration
 * count (`loop x over xs { a = [a] }`), not by how many brackets the source
 * contains, so one stack frame per level segfaults at around 131k deep — see
 * `tests/stress_deep_nesting.code`, and `value.rs` for the interpreter's
 * equivalents, which have the same shape for the same reason. Each keeps an
 * explicit work stack in heap memory instead.
 *
 * The stacks grow on demand and never shrink: neither can re-enter itself
 * now that they don't recurse, so one buffer each is enough — per thread.
 *
 * `code_release`'s is thread-local, because the release path is reachable
 * from a module's own thread: `code_emit_inbound` deep-copies onto a ring
 * that is full, and dropping the oldest entry releases it. A shared buffer
 * would then be walked by two threads at once, which is heap corruption
 * rather than a wrong answer. One buffer per thread costs a few KB for the
 * one or two threads a program has, and is never freed — the same bargain
 * the single shared one already made. `code_values_equal`'s stays plain
 * static: comparison is only ever reached from program code, which runs on
 * the program's own thread. */
#ifdef CODE_WASM
/* No threads in a wasm build, and the freestanding shim has no TLS. */
#define CODE_THREAD_LOCAL
#else
#define CODE_THREAD_LOCAL __thread
#endif

static void *grow(void *buf, size_t *cap, size_t needed, size_t item_size) {
    if (*cap >= needed) {
        return buf;
    }
    size_t next = *cap ? *cap * 2 : 64;
    while (next < needed) {
        next *= 2;
    }
    void *bigger = realloc(buf, next * item_size);
    if (!bigger) {
        code_runtime_error("out of memory");
    }
    *cap = next;
    return bigger;
}

static CODE_THREAD_LOCAL CodeValue *dead = NULL; /* values whose block is owed a free() */
static CODE_THREAD_LOCAL size_t dead_cap = 0;

#ifndef CODE_WASM
/* At thread exit (`thread_leaving`): a thread that ever released a value
 * holds this stack, and a thread per request would leave one each. */
static void release_stack_drop(void) {
    free(dead);
    dead = NULL;
    dead_cap = 0;
}
#endif

/* Does NOT clear `v->heap` afterwards: every caller overwrites the slot
 * immediately, and leaving the field alone is what makes `code_copy`'s
 * self-assignment case (`x = x`) work — see its comment. */
/* A value on the heap's block: a text's characters, a list's or an
 * object's `CodeList`, the one pointer the payload holds for all three
 * (`heap_block` with the switch left out, for the loop below). */
static void *held_block(const CodeValue *v) {
    return (void *)v->list;
}

void code_release(CodeValue *v) {
    if (!v->heap) {
        return;
    }
    if (--header_of(held_block(v))->rc != 0) {
        return;
    }

    /* The work stack lives in locals for the loop and goes back to the
     * thread's on the way out: nothing in the loop releases anything else. */
    CodeValue *stack = dead;
    size_t cap = dead_cap;
    if (cap == 0) {
#ifndef CODE_WASM
        thread_hook_here();
#endif
        stack = grow(stack, &cap, 1, sizeof(CodeValue));
    }
    size_t len = 0;
    stack[len++] = *v;
#ifndef CODE_WASM
    unsigned int mine = pool_tag;
#endif

    while (len > 0) {
        CodeValue current = stack[--len];
        /* Children are read out *before* the block is freed, and only the
         * ones whose own count reaches zero are queued. */
        if (current.tag == CODE_ARRAY || current.tag == CODE_OBJECT) {
            CodeValue *child = (CodeValue *)(current.list + 1);
            CodeValue *end = slot_at(child, current.list->len);
            for (; child < end; child = slot_at(child, 1)) {
                if (child->heap && --header_of(held_block(child))->rc == 0) {
                    if (len == cap) {
                        stack = grow(stack, &cap, len + 1, sizeof(CodeValue));
                    }
                    stack[len++] = *child;
                }
            }
            if (current.tag == CODE_OBJECT && (header_of(current.list)->text_length & 1)) {
                drop_object_index(&current);
            }
        }
#ifndef CODE_WASM
        block_free_as(header_of(held_block(&current)), mine);
#else
        block_free(header_of(held_block(&current)));
#endif
        code_blocks_add(-1);
    }
    dead = stack;
    dead_cap = cap;
}

/* `code_release`, plus blanking the slot afterwards.
 *
 * Every other release is immediately followed by a write to the same slot,
 * which is why `code_release` can leave `heap` alone (see its comment). One
 * caller is different: a compiled statement releases its temporaries the
 * moment the statement ends, and then leaves those slots sitting there —
 * for the next execution of the same statement to overwrite, or for the
 * exit sweep to release again. Either would be a second release of a block
 * already freed. Blanking closes both: an all-zero slot is a payload-less
 * number, exactly what a slot looks like before its first write, so
 * releasing it again is a no-op and writing to it is safe.
 *
 * Not in `code_abi.h`, unlike the constructors: no module ever calls this.
 * It exists for `gen_stmt` in `src/codegen.rs`. */
void code_clear(CodeValue *v) {
    code_release(v);
    memset(v, 0, sizeof *v);
}

/* The last thing a compiled program does, after codegen has released every
 * slot it allocated. Silent unless CODE_CHECK_LEAKS is set, so it costs a
 * normal run one getenv and never changes its behaviour — the test harness
 * sets it for every fixture, which is what makes a lost reference a *failing
 * test* rather than an invisible difference. */
void code_check_leaks(void) {
    if (!getenv("CODE_CHECK_LEAKS")) {
        return;
    }
    long long leaked = code_blocks_read();
    if (leaked != 0) {
        char msg[96];
        snprintf(msg, sizeof msg, "%lld heap block(s) leaked", leaked);
        code_runtime_error(msg);
    }
#ifndef CODE_WASM
    char pool_msg[160];
    if (pool_check(pool_msg, sizeof pool_msg)) {
        code_runtime_error(pool_msg);
    }
#endif
}

void code_number(CodeValue *out, double n) {
    code_release(out);
    out->tag = CODE_NUMBER;
    out->heap = 0;
    out->number = n;
}

/* `s` is a string literal in the program's read-only data, so the value
 * borrows it rather than owning a block — only `code_add`'s concatenation
 * produces an owned string. */
void code_str(CodeValue *out, const char *s) {
    code_release(out);
    out->tag = CODE_STR;
    out->heap = 0;
    out->str = s;
}

void code_bool(CodeValue *out, int b) {
    code_release(out);
    out->tag = CODE_BOOL;
    out->heap = 0;
    out->boolean = b;
}

void code_null(CodeValue *out) {
    code_release(out);
    out->tag = CODE_NULL;
    out->heap = 0;
}

/* `items` is codegen's scratch buffer, not the array's storage: the elements
 * are copied (and retained) into a fresh heap block here, so the scratch
 * slots are free to be rewritten by the next iteration. An empty array owns
 * no block at all. */
void code_array(CodeValue *out, void *items, long long len) {
    CodeList *list = NULL;
    if (len > 0) {
        list = list_alloc(len, 0);
        void *buf = list + 1;
        for (long long i = 0; i < len; i++) {
            const CodeValue *src = slot_at(items, i);
            code_retain(src);
            *slot_at(buf, i) = *src;
        }
    }
    code_release(out);
    out->tag = CODE_ARRAY;
    out->heap = len > 0;
    out->list = list;
}

/* ---- Finding a field by its fingerprint ----------------------
 *
 * Every key an object holds is stored with a 32-bit hash of its characters
 * just before them — `[hash][characters\0]`, `keys[i]` still pointing at the
 * characters, so anything reading keys as C strings (a module, `code-native`)
 * sees nothing different. Finding a field then compares hashes and calls
 * `strcmp` only on a match, instead of once per key; a literal field name's
 * hash is worked out by the compiler (`codegen.rs`'s `key_hash`, the same
 * FNV-1a), and each `.field` read in the program also remembers the position
 * it found the field at last (`code_field_ref`).
 *
 * Only for objects this program's own runtime built — which is every object
 * the compiled code meets: a module's results and pushes are rebuilt here by
 * `code_object` on the way in. `find_field` itself stays a plain scan,
 * because the functions a module can call reach it, and a module carries its
 * own copy of this runtime, possibly older, whose objects have no hashes. */
#define KEY_HASH_BYTES 4

static unsigned int key_hash(const char *key) {
    unsigned int hash = 2166136261u;
    for (const unsigned char *c = (const unsigned char *)key; *c; c++) {
        hash = (hash ^ *c) * 16777619u;
    }
    return hash;
}

static unsigned int stored_hash(const char *key) {
    unsigned int hash;
    memcpy(&hash, key - KEY_HASH_BYTES, sizeof hash);
    return hash;
}

/* Where `key` (whose hash is `hash`) is in `obj`, or -1. */
static long long scan_field_position(const CodeValue *obj, const char *key, unsigned int hash) {
    /* Read once: `strcmp` is a call, and the count and keys sit behind the
     * value's block pointer. */
    long long len = LEN(obj);
    const char **keys = KEYS(obj);
    for (long long i = 0; i < len; i++) {
        if (stored_hash(keys[i]) == hash && strcmp(keys[i], key) == 0) {
            return i;
        }
    }
    return -1;
}

/* Lookup runs on the program thread. Inbound workers only copy and release
 * values, so they never build an index or touch these settings. */
static long long object_index_threshold = 0;
static int object_index_check;

static long long field_position(const CodeValue *obj, const char *key, unsigned int hash) {
    if (LEN(obj) <= 8 || !obj->heap) return scan_field_position(obj, key, hash);
    if (!object_index_threshold) {
        const char *setting = getenv("CODE_OBJECT_INDEX_THRESHOLD");
        object_index_threshold = setting ? strtol(setting, NULL, 10) : 16;
        if (object_index_threshold < 1) object_index_threshold = 16;
        object_index_check = getenv("CODE_OBJECT_INDEX_CHECK") != NULL;
    }
    if (LEN(obj) <= object_index_threshold) return scan_field_position(obj, key, hash);
    ObjectIndex *index = object_index(obj);
    const char **keys = KEYS(obj);
    if (!index) {
        size_t buckets = 32;
        while (buckets < (size_t)LEN(obj) * 2) buckets *= 2;
        index = calloc(1, sizeof *index + buckets * sizeof(long long));
        if (!index) code_runtime_error("out of memory");
        code_blocks_add(1);
        index->shape = SHAPE_OF(obj);
        index->mask = buckets - 1;
        for (long long i = 0; i < LEN(obj); i++) {
            size_t bucket = stored_hash(keys[i]) & index->mask;
            while (index->positions[bucket]) {
                long long at = index->positions[bucket] - 1;
                /* Duplicate keys retain the scan's first-match semantics. */
                if (strcmp(keys[at], keys[i]) == 0) break;
                bucket = (bucket + 1) & index->mask;
            }
            if (!index->positions[bucket]) index->positions[bucket] = i + 1;
        }
        header_of(obj->list)->text_length = (long long)((size_t)index | 1);
    }
    size_t bucket = hash & index->mask;
    long long found = -1;
    while (index->positions[bucket]) {
        long long at = index->positions[bucket] - 1;
        if (stored_hash(keys[at]) == hash && strcmp(keys[at], key) == 0) {
            found = at;
            break;
        }
        bucket = (bucket + 1) & index->mask;
    }
    if (object_index_check && found != scan_field_position(obj, key, hash)) __builtin_trap();
    return found;
}

/* `find_field` for an object this runtime built. */
static const CodeValue *own_field(const CodeValue *obj, const char *key) {
    long long at = field_position(obj, key, key_hash(key));
    return at < 0 ? NULL : slot_at(ITEMS(obj), at);
}

/* `own_field` for a key that is itself one of an object's own keys, so its
 * hash is already stored. */
static const CodeValue *own_field_of_key(const CodeValue *obj, const char *key) {
    long long at = field_position(obj, key, stored_hash(key));
    return at < 0 ? NULL : slot_at(ITEMS(obj), at);
}

/* Appends `key`'s characters (a NULL key reads as empty, the same answer
 * `code_object` has always given it) to the block's own character run and
 * answers where they landed, advancing the cursor past them. Shared by the
 * two places that build an object: the constructor and `+`'s merge. */
static const char *copy_key(char **chars, const char *key) {
    const char *text = key ? key : "";
    size_t n = strlen(text) + 1;
    unsigned int hash = key_hash(text);
    memcpy(*chars, &hash, KEY_HASH_BYTES);
    memcpy(*chars + KEY_HASH_BYTES, text, n);
    const char *placed = *chars + KEY_HASH_BYTES;
    *chars += KEY_HASH_BYTES + n;
    return placed;
}

/* `copy_key` for a key that already has its hash in front — another
 * object's, or a literal the compiler wrote that way: hash and characters
 * copied as they are. */
static const char *copy_own_key(char **chars, const char *key) {
    size_t n = KEY_HASH_BYTES + strlen(key) + 1;
    memcpy(*chars, key - KEY_HASH_BYTES, n);
    const char *placed = *chars + KEY_HASH_BYTES;
    *chars += n;
    return placed;
}

/* One allocation for both arrays: `[keys...][values...]`. The key pointers
 * themselves are string literals in read-only data, so only the array of
 * pointers is copied, never the characters. */
/* Owns its key *characters*, not just the pointers.
 *
 * They used to be borrowed, which made every field name in a value something
 * that had to outlive it — fine while keys were only ever program literals,
 * and the reason `code-native`'s `object()` demanded `&'static CStr`. Two
 * things wanted otherwise at once: `{ "$name" = v }` builds a key at run
 * time, and a module that wants to hand back HTTP headers has names that
 * arrived over a socket. Copying is one path instead of two, costs a few
 * bytes and one `memcpy` per field, and deletes the restriction rather than
 * documenting an exception to it.
 *
 * The bytes live in the same allocation as the key pointers and the value
 * slots — [pointers][slots][characters] — so an object is still one block,
 * one refcount, one free. */
static void build_object(CodeValue *out, const char **keys, void *values, long long len,
                         int keys_hashed);
static void keep_each_field_once(CodeValue *obj);

void code_object(CodeValue *out, const char **keys, void *values, long long len) {
    build_object(out, keys, values, len, 0);
}

/* `code_object` for an object literal whose every key the compiler wrote
 * down with its hash in front (`[hash][characters\0]`, `keys[i]` at the
 * characters). `keys` is one constant per distinct key list in the program,
 * so its address is the object's shape: a `.field` read the compiler knows
 * the shape of checks the object still has it and reads the slot directly
 * (codegen's `gen_peek`). The object keeps that constant as its key list
 * rather than a copy in its own block: a `{ l, r }` is its two slots and
 * nothing else, 80 bytes where it was 112 (binary_trees spends its time
 * missing the cache). Anything that adds a key moves the object
 * to a block of its own first (`grow_object_in_place`); a module is handed
 * a copy with keys of its own (`code_native_copy_in`). */
void code_object_literal(CodeValue *out, const char **keys, void *values, long long len) {
    CodeList *list = NULL;
    if (len > 0) {
        list = list_alloc(len, 0);
        list->keys = keys;
        void *items = list + 1;
        for (long long i = 0; i < len; i++) {
            const CodeValue *src = slot_at(values, i);
            code_retain(src);
            *slot_at(items, i) = *src;
        }
        header_of(list)->text_length = (long long)(size_t)keys;
    }
    code_release(out);
    out->tag = CODE_OBJECT;
    out->heap = len > 0;
    out->list = list;
}

/* A hot literal: `code_object_literal`, keys shared the same way.
 *
 * The values are taken, not copied: `values` is the literal's own scratch,
 * which the compiler fills and does not clear afterwards, so each value's
 * reference moves into the object and its scratch slot is left zeroed
 * (a retain here and a release of the scratch per field). */
void code_object_template(CodeValue *out, const char **shape, void *values, long long len) {
    CodeList *list = NULL;
    if (len > 0) {
        list = list_alloc(len, 0);
        void *items = list + 1;
        list->keys = shape;
        for (long long i = 0; i < len; i++) {
            CodeValue *src = slot_at(values, i);
            *slot_at(items, i) = *src;
            memset(src, 0, sizeof *src);
        }
        header_of(list)->text_length = (long long)(size_t)shape;
    }
    code_release(out);
    out->tag = CODE_OBJECT;
    out->heap = len > 0;
    out->list = list;
}

static void build_object(CodeValue *out, const char **keys, void *values, long long len,
                         int keys_hashed) {
    CodeList *list = NULL;
    if (len > 0) {
        size_t keys_bytes = (size_t)len * sizeof(const char *);
        size_t chars_bytes = 0;
        for (long long i = 0; i < len; i++) {
            chars_bytes += KEY_HASH_BYTES + (keys[i] ? strlen(keys[i]) : 0) + 1;
        }
        list = list_alloc(len, keys_bytes + chars_bytes);
        void *value_buf = list + 1;
        const char **key_buf = (const char **)((char *)value_buf + (size_t)len * CODE_VALUE_SLOT_SIZE);
        list->keys = key_buf;
        char *chars = (char *)key_buf + keys_bytes;
        for (long long i = 0; i < len; i++) {
            key_buf[i] = keys_hashed ? copy_own_key(&chars, keys[i]) : copy_key(&chars, keys[i]);
            const CodeValue *src = slot_at(values, i);
            code_retain(src);
            *slot_at(value_buf, i) = *src;
        }
    }
    code_release(out);
    out->tag = CODE_OBJECT;
    out->heap = len > 0;
    out->list = list;
    /* Keys that come with their hash come from an object: once each. */
    if (len > 1 && !keys_hashed) {
        keep_each_field_once(out);
    }
}

/* An object has each field once. A literal's written names are told apart
 * by the parser, but a name built while running (`{ "$a" = 1, "$b" = 2 }`),
 * a JSON text or a module may give one twice: the later value takes the
 * earlier one's place, as `+` would put it, the interpreter's rule too
 * (`ObjectFields::put`). `field_position` answers a name's first place, so
 * a field found anywhere else is a repeat; with none, nothing more is done. */
static void keep_each_field_once(CodeValue *obj) {
    long long len = LEN(obj);
    const char **keys = KEYS(obj);
    long long i = 1;
    while (i < len && field_position(obj, keys[i], stored_hash(keys[i])) == i) i++;
    if (i == len) {
        /* As built: an index the look made is the reader's to make, and
         * a caller may still set the shape word it would sit in. */
        drop_object_index(obj);
        return;
    }
    long long *place = malloc((size_t)len * sizeof(long long));
    const char **kept = malloc((size_t)len * sizeof(const char *));
    void *values = malloc((size_t)len * CODE_VALUE_SLOT_SIZE);
    if (!place || !kept || !values) code_runtime_error("out of memory");
    long long n = 0;
    for (i = 0; i < len; i++) {
        long long first = field_position(obj, keys[i], stored_hash(keys[i]));
        if (first == i) {
            place[i] = n;
            kept[n] = keys[i];
            *slot_at(values, n) = *slot_at(ITEMS(obj), i);
            n++;
        } else {
            *slot_at(values, place[first]) = *slot_at(ITEMS(obj), i);
        }
    }
    CodeValue once;
    memset(&once, 0, sizeof once);
    build_object(&once, kept, values, n, 1); /* retains what it keeps */
    code_release(obj);
    *obj = once;
    free(place);
    free(kept);
    free(values);
}

/* The characters of a Str, for use as an object key by generated code.
 *
 * Infallible on purpose: the only thing that reaches it is a computed key
 * (`{ "$name" = v }`), which is an interpolation, and interpolation renders
 * every value — so it is always a Str. A non-Str would be a codegen bug
 * rather than a program error, and answering "" says so without inventing a
 * failure path for a case that cannot happen. */
const char *code_str_text(const CodeValue *v) {
    return v->tag == CODE_STR && v->str ? v->str : "";
}

/* Retain before release, never the other way round. The two can name the
 * same block — `x = x`, or overwriting a loop variable with the next element
 * of the very array the previous element came from — and releasing first
 * would drop the last reference and free the block this is about to read. */
void code_copy(CodeValue *out, const CodeValue *src) {
    /* Read before `out` is released: `src` may live inside `out`'s own
     * block (`o = o.inner`, read without a copy), and
     * releasing `out` can free that block. */
    CodeValue value = *src;
    code_retain(&value);
    code_release(out);
    *out = value;
}

/* `out` takes over `src`'s value, reference and all, and `src` is left
 * zeroed: what `code_copy` then `code_clear` of a temporary nothing else
 * holds did, in one call and without touching the count. */
void code_move(CodeValue *out, CodeValue *src) {
    if (out == src) {
        return;
    }
    code_release(out);
    *out = *src;
    memset(src, 0, sizeof *src);
}

/* The wrong *kind* of operand for `.`/`[]` is a runtime error; a member
 * that simply isn't there is still null. Must match interpreter.rs's
 * `Expr::Field`/`Expr::Index` eval rules — and their message text — exactly. */
/* Mirrors interpreter.rs's `type_name` exactly — the two backends' error
 * messages are meant to read identically, not merely to both fail. */
static const char *article_for(const CodeValue *v) {
    return (v->tag == CODE_ARRAY || v->tag == CODE_OBJECT) ? "an" : "a";
}

static const char *type_name(const CodeValue *v) {
    switch (v->tag) {
    case CODE_NUMBER: return "number";
    case CODE_STR:    return "string";
    case CODE_BOOL:   return "boolean";
    case CODE_NULL:   return "null";
    case CODE_ARRAY:  return "array";
    case CODE_OBJECT: return "object";
    }
    return "value";
}

/* The two shapes every operand-type message in this file is built from.
 *
 * They exist so the wording lives in one place per shape rather than at each
 * `fail` site, because it has to match `interpreter.rs` *exactly*:
 * `Exception.message` is a value a program can read, so two backends wording
 * the same failure differently is a difference in what a program computes,
 * not a cosmetic one. `tests/message_parity.rs` runs both backends over the
 * same failing programs and compares the text. */
static void operand_message(char *buf, size_t n, const char *requirement, const CodeValue *v) {
    snprintf(buf, n, "%s, found %s %s", requirement, article_for(v), type_name(v));
}

static void fail_operand(const char *requirement, const CodeValue *v) {
    char msg[192];
    operand_message(msg, sizeof msg, requirement, v);
    fail(msg);
}

static void fail_binary(const char *op, const CodeValue *a, const CodeValue *b) {
    char msg[192];
    /* `<`, `>`, `≤`, `≥` are for numbers, and the one who meant texts is told
     * what orders those; null and a text do not join, and the one who meant
     * to write it out is told how. Matches interpreter.rs's `instead`. */
    int orders = *op == '<' || *op == '>' || (unsigned char)*op == 0xE2;
    snprintf(msg, sizeof msg, "cannot apply '%s' to %s %s and %s %s%s", op, article_for(a),
             type_name(a), article_for(b), type_name(b),
             orders && a->tag == CODE_STR && b->tag == CODE_STR
                 ? " — to order two texts, use Compare of the strings module"
             : *op == '+' && ((a->tag == CODE_STR && b->tag == CODE_NULL)
                              || (a->tag == CODE_NULL && b->tag == CODE_STR))
                 ? " — ask whether it is null first, or write it inside the text: \"$name\""
                 : "");
    fail(msg);
}

void code_field(CodeValue *out, const CodeValue *obj, const char *field) {
    if (obj->tag != CODE_OBJECT) {
        char msg[128];
        snprintf(msg, sizeof msg,
                 "cannot read field '%s' of %s %s — '.' requires an object", field,
                 article_for(obj), type_name(obj));
        fail(msg);
        return;
    }
    for (long long i = 0; i < LEN(obj); i++) {
        if (strcmp(KEYS(obj)[i], field) == 0) {
            /* `code_copy`, not a bare struct assignment: the extracted
             * value now lives in a second slot and so needs its own
             * reference — otherwise `let inner = obj.k` would dangle the
             * moment `obj` was overwritten. */
            code_copy(out, slot_at(ITEMS(obj), i));
            return;
        }
    }
    /* A *missing* field is still null: only the wrong operand kind errors
     * (see interpreter.rs's `Expr::Field`). */
    code_null(out);
}

/* `obj[key]` — a *computed* field read, the thing `code_field` can never
 * offer since its `field` argument is always a literal baked in at the call
 * site. Same absent-is-null rule as `code_field`; a non-`CODE_STR` key is
 * also just null, not an error, matching the array branch's non-`CODE_NUMBER`
 * case below. See interpreter.rs's `Expr::Index` — this must match it
 * exactly. */
/* The byte offset of character `n` in a UTF-8 string, or the offset of the
 * terminator when the string is shorter. Characters, not bytes, everywhere a
 * string is measured or cut — `strlen` reported 6 for "héllo", and text Length
 * has counted codepoints since it shipped. */
static size_t char_offset(const char *s, long long n) {
    size_t i = 0;
    long long seen = 0;
    while (s[i] && seen < n) {
        i++;
        while ((s[i] & 0xC0) == 0x80) {
            i++;
        }
        seen++;
    }
    return i;
}

/* `n` bytes of `s` as a fresh owned string. `code_str_owned` cannot serve:
 * it takes a NUL-terminated whole, and a slice's end is in the middle. */
static void str_owned_n(CodeValue *out, const char *s, size_t n) {
    char *buf = heap_alloc(n + 1);
    memcpy(buf, s, n);
    buf[n] = '\0';
    code_release(out);
    out->tag = CODE_STR;
    out->heap = 1;
    out->str = buf;
}

/* How many elements a value has — the `length` an index may name. Must match
 * interpreter.rs's `Expr::LengthOf` arm, kinds and message alike. */
static size_t text_length(const CodeValue *v);

/* Continuation bytes (10xxxxxx) among the eight bytes at `p`: bit 7 set and
 * bit 6 clear, moved to each byte's low bit and summed into the high byte by
 * the multiply, whatever the byte order. memcpy: no alignment assumed. */
static unsigned continuation_bytes(const unsigned char *p) {
    unsigned long long word;
    memcpy(&word, p, 8);
    unsigned long long continuation = (word & ~(word << 1) & 0x8080808080808080ULL) >> 7;
    return (unsigned)((continuation * 0x0101010101010101ULL) >> 56);
}

/* From `offset`, a character boundary `*seen` characters into the `n` bytes
 * at `s`, to the boundary `target` characters in, or `n` if the text is
 * shorter; `*seen` follows. The same boundaries as stepping one character
 * at a time (one byte, then its continuation bytes), so a text that starts
 * with a stray continuation byte still counts it as a character; whole
 * words of eight bytes are skipped while the target is past them. */
static size_t seek_char(const unsigned char *s, size_t n, size_t offset,
                        size_t *seen, size_t target) {
    if (*seen >= target || offset >= n) {
        return offset;
    }
    /* Every character is at least a byte: if the bytes left cannot hold
     * the characters asked for, the answer is the end, with nothing read. */
    if (target - *seen >= n - offset) {
        return n;
    }
    if (offset == 0 && (s[0] & 0xC0) == 0x80) {
        offset = 1;
        while (offset < n && (s[offset] & 0xC0) == 0x80) offset++;
        if (++*seen >= target) return offset;
    }
    while (n - offset >= 8) {
        size_t starts = 8 - continuation_bytes(s + offset);
        if (*seen + starts > target) break;
        *seen += starts;
        offset += 8;
    }
    for (; offset < n; offset++) {
        if ((s[offset] & 0xC0) != 0x80) {
            if (*seen == target) return offset;
            ++*seen;
        }
    }
    return n;
}

void code_length_of(CodeValue *out, const CodeValue *value) {
    if (value->tag == CODE_ARRAY || value->tag == CODE_OBJECT) {
        code_number(out, (double)LEN(value));
        return;
    }
    if (value->tag == CODE_STR) {
        /* Characters, not bytes. Count continuation bytes eight at a time:
         * a byte starts with 10 exactly when bit 7 is set and bit 6 is clear.
         * Moving those bits to each byte's low bit and multiplying sums them
         * into the high byte, independently of byte order. All arithmetic is
         * unsigned. memcpy avoids alignment/aliasing assumptions, and the
         * strlen bound means no word load reaches the NUL or reads past it.
         * Keep NUL-terminated behavior without adding cache/header state. */
        size_t remaining = text_length(value);
        size_t chars = remaining;
        const unsigned char *p = (const unsigned char *)value->str;
        while (remaining >= 8) {
            chars -= continuation_bytes(p);
            p += 8;
            remaining -= 8;
        }
        while (remaining) {
            chars -= (*p++ & 0xC0) == 0x80;
            remaining--;
        }
        code_number(out, (double)chars);
        return;
    }
    char msg[160];
    snprintf(msg, sizeof msg,
             "cannot take the length of %s %s — 'length' needs an array, an object or a string",
             article_for(value), type_name(value));
    fail(msg);
}

/* Where a text's characters [from, to) begin and end, in bytes, for finite
 * bounds: both character boundaries found in one forward walk, so a prefix
 * does not scan the whole input just to clamp its bounds. Saturated before
 * converting: a finite double may exceed size_t's range, and reaching the
 * terminator supplies the upper clamp instead. `from` at or after `to` is
 * the empty range at 0. */
static void text_range(const CodeValue *value, double from, double to, size_t *begin,
                       size_t *end) {
    size_t limit = (size_t)-1;
    size_t lo = from <= 0 ? 0 : (from >= (double)limit ? limit : (size_t)from);
    size_t hi = to <= 0 ? 0 : (to >= (double)limit ? limit : (size_t)to);
    if (lo >= hi) {
        *begin = *end = 0;
        return;
    }
    const unsigned char *text = (const unsigned char *)value->str;
    size_t n = text_length(value), seen = 0;
    *begin = seek_char(text, n, 0, &seen, lo);
    *end = seek_char(text, n, *begin, &seen, hi);
}

/* Whether no part of `n` is lost as an index. Past 2^53 every double is
 * whole; NaN and the infinities are not. */
static int is_whole(double n) {
    return n - n == 0 && (n <= -9007199254740992.0 || n >= 9007199254740992.0
                          || (double)(long long)n == n);
}

/* A bound a range can be cut at: a whole number, or an infinity, which clamps
 * as any number past the end does. */
static int is_bound(const CodeValue *v) {
    return v->tag == CODE_NUMBER
           && (is_whole(v->number) || __builtin_isinf(v->number));
}

/* `is_bound`, failing with what is wrong when it is not. NaN orders with
 * nothing, so no clamp gives it one answer; a fraction is not a place between
 * two elements. Must match interpreter.rs's `range_bound`. */
static int range_bound(const CodeValue *v, const char *which) {
    if (is_bound(v)) {
        return 1;
    }
    char msg[160];
    if (v->tag != CODE_NUMBER) {
        snprintf(msg, sizeof msg, "a range's %s must be a number, found %s %s", which,
                 article_for(v), type_name(v));
    } else if (v->number != v->number) {
        snprintf(msg, sizeof msg, "a range's %s must be a number, found NaN (not a number)",
                 which);
    } else {
        snprintf(msg, sizeof msg,
                 "a range's %s must be a whole number, not a fraction (round it with Floor, "
                 "Ceil or Round of the math module)",
                 which);
    }
    fail(msg);
    return 0;
}

/* `value[from, to]` — half-open, both bounds clamped. A single index past the
 * end already answers null, so a range past the end answers the part that is
 * there; `from` at or after `to` is the empty array. Must match
 * interpreter.rs's `Expr::Slice` arm. */
void code_slice(CodeValue *out, const CodeValue *value, const CodeValue *from,
                const CodeValue *to) {
    if (!range_bound(from, "start") || !range_bound(to, "end")) {
        return;
    }
    if (value->tag == CODE_STR) {
        if (__builtin_isfinite(from->number) && __builtin_isfinite(to->number)) {
            /* The original path below retains non-finite-bound behavior. */
            size_t begin, end;
            text_range(value, from->number, to->number, &begin, &end);
            if (begin == end) {
                code_str(out, "");
                return;
            }
            str_owned_n(out, value->str + begin, end - begin);
            return;
        }
        /* Characters, not bytes, and the same clamping an array gets. */
        double chars = 0;
        for (const char *p = value->str; *p; p++) {
            if (((unsigned char)*p & 0xC0) != 0x80) {
                chars++;
            }
        }
        double slo = from->number < 0 ? 0 : (from->number > chars ? chars : from->number);
        double shi = to->number < 0 ? 0 : (to->number > chars ? chars : to->number);
        if (slo >= shi) {
            code_str(out, "");
            return;
        }
        size_t begin = char_offset(value->str, (long long)slo);
        size_t end = char_offset(value->str, (long long)shi);
        str_owned_n(out, value->str + begin, end - begin);
        return;
    }
    if (value->tag != CODE_ARRAY) {
        char msg[160];
        snprintf(msg, sizeof msg,
                 "cannot take a range of %s %s — '[from, to]' requires an array or a string",
                 article_for(value), type_name(value));
        fail(msg);
        return;
    }
    double len = (double)LEN(value);
    double lo = from->number < 0 ? 0 : (from->number > len ? len : from->number);
    double hi = to->number < 0 ? 0 : (to->number > len ? len : to->number);
    long long start = (long long)lo;
    long long stop = (long long)hi;
    if (start >= stop) {
        code_array(out, NULL, 0);
        return;
    }
    /* `code_array` copies out of a strided buffer, and the array's own
     * `items` is one, so the run starts at `start` with nothing to build. */
    code_array(out, (char *)ITEMS(value) + (size_t)start * CODE_VALUE_SLOT_SIZE, stop - start);
}

/* `value[from, length)`, which is `code_slice` with `length` as its end.
 * A list's length is at hand; a text's would be a walk over all of it, so
 * its byte count stands in for it: never fewer than its characters, and a
 * range past the end answers the part that is there, so the part is the
 * same. Anything else measures its length as before, failing (or not) the
 * same way. */
void code_slice_to_end(CodeValue *out, const CodeValue *value, const CodeValue *from) {
    CodeValue to;
    memset(&to, 0, sizeof to);
    if (value->tag == CODE_STR) {
        code_number(&to, (double)text_length(value));
    } else {
        code_length_of(&to, value);
        if (code_failed) {
            return;
        }
    }
    code_slice(out, value, from, &to);
    code_release(&to);
}

/* A list or a text has nothing at `n`: null when it could have had (past the
 * end, below zero), an error when no element is ever there. Asked only once
 * the read has missed, so a read that finds its element pays nothing. Must
 * match interpreter.rs's `index_operand`, message included. */
static void missed_index(CodeValue *out, double n);

/* Read at an index of another kind, which no element and no field is ever at:
 * an error, as writing there is. */
static void wrong_index(CodeValue *out, const CodeValue *of, const CodeValue *index) {
    char msg[144];
    code_null(out);
    if (of->tag == CODE_OBJECT) {
        snprintf(msg, sizeof msg, "cannot read an object field by %s %s — a field is named by a string",
                 article_for(index), type_name(index));
    } else {
        snprintf(msg, sizeof msg, "cannot read an element of %s %s by %s %s — an index is a number",
                 article_for(of), type_name(of), article_for(index), type_name(index));
    }
    fail(msg);
}

void code_index(CodeValue *out, const CodeValue *arr, const CodeValue *index) {
    if (arr->tag == CODE_ARRAY) {
        if (index->tag == CODE_NUMBER) {
            double n = index->number;
            long long i = (long long)n;
            if ((double)i == n && i >= 0 && i < LEN(arr)) {
                code_copy(out, slot_at(ITEMS(arr), i));
                return;
            }
            missed_index(out, n);
            return;
        }
        wrong_index(out, arr, index);
        return;
    }
    if (arr->tag == CODE_OBJECT) {
        if (index->tag != CODE_STR) {
            wrong_index(out, arr, index);
            return;
        }
        const CodeValue *found = own_field(arr, index->str);
        if (found) {
            code_copy(out, found);
        } else {
            code_null(out);
        }
        return;
    }
    if (arr->tag == CODE_STR) {
        /* One character, as a one-character string — there is no character
         * kind here, and there are only six. Out of range is null, like an
         * array's. */
        if (index->tag == CODE_NUMBER) {
            double n = index->number;
            long long i = (long long)n;
            if ((double)i == n && i >= 0) {
                /* The same forward walk a range takes, eight bytes at a
                 * time, rather than one character at a time from the start. */
                const unsigned char *text = (const unsigned char *)arr->str;
                size_t bytes = text_length(arr), seen = 0;
                size_t begin = seek_char(text, bytes, 0, &seen, (size_t)i);
                if (begin < bytes) {
                    size_t end = seek_char(text, bytes, begin, &seen, (size_t)i + 1);
                    str_owned_n(out, arr->str + begin, end - begin);
                    return;
                }
            }
            missed_index(out, n);
            return;
        }
        wrong_index(out, arr, index);
        return;
    }
    char msg[112];
    snprintf(msg, sizeof msg,
             "cannot index %s %s — '[]' requires an array, an object or a string",
             article_for(arr), type_name(arr));
    fail(msg);
}

/* `send <particle> to core [get <name>]`. `class_name` is read from the
 * particle's own "_class" field at runtime, never resolved to a fixed call
 * at compile time — even when the particle is a literal `ClassName { ... }`
 * right at the call site, because it can just as easily be a value that was
 * built earlier, stored, and passed around (see memory `new-code-particle`
 * for why particles carry `_class` with them at all). Must match
 * interpreter.rs's `dispatch_core` exactly — same handler set, same
 * operand-type rules.
 *
 * A future handler that returns *part of* its input (rather than a fresh
 * Number/Str/Array/Object, as index-context length does) would need to
 * `code_retain` that piece before it can safely end up in `out` — nothing
 * here does that today, so this is a note for whoever adds the next one,
 * not a currently-exercised path. */
static const CodeValue *find_field(const CodeValue *obj, const char *key) {
    long long len = LEN(obj);
    const char **keys = KEYS(obj);
    for (long long i = 0; i < len; i++) {
        if (strcmp(keys[i], key) == 0) {
            return slot_at(ITEMS(obj), i);
        }
    }
    return NULL;
}

/* ---- Reading without copying ---------------------------------
 *
 * `fish.x + 1` used to copy `fish.x` into a temporary (a retain), use it once
 * and release it at the end of the statement. These answer a pointer to the
 * value where it already is instead. Codegen uses them only where the value
 * is looked at and let go within the expression — arithmetic, comparison, a
 * condition, the right side of an assignment (`code_copy` reads before it
 * releases) — never where it is stored or handed on, because nothing
 * guarantees the container outlives a later statement. Same rules and
 * messages as `code_field` and `code_index`, which they fall back on. */
static const CodeValue no_value = { CODE_NULL, 0, { 0 } };

/* `hash` is `field`'s, worked out by the compiler; `*guess` is this read's
 * own memory of where it found the field last, tried first — the objects one
 * `.x` in a program meets are almost always built the same way. */
const CodeValue *code_field_ref(const CodeValue *obj, const char *field, unsigned int hash,
                                long long *guess) {
    if (obj->tag != CODE_OBJECT) {
        CodeValue unused;
        memset(&unused, 0, sizeof unused);
        code_field(&unused, obj, field); /* the error */
        return &no_value;
    }
    long long at = *guess;
    if (at < LEN(obj) && stored_hash(KEYS(obj)[at]) == hash && strcmp(KEYS(obj)[at], field) == 0) {
        return slot_at(ITEMS(obj), at);
    }
    at = field_position(obj, field, hash);
    if (at < 0) {
        return &no_value;
    }
    *guess = at;
    return slot_at(ITEMS(obj), at);
}

/* `scratch` is a temporary of the statement, for the one read that has to
 * build its answer: a string's character. */
const CodeValue *code_index_ref(CodeValue *scratch, const CodeValue *arr, const CodeValue *index) {
    if (arr->tag == CODE_ARRAY) {
        if (index->tag == CODE_NUMBER) {
            double n = index->number;
            long long i = (long long)n;
            if ((double)i == n && i >= 0 && i < LEN(arr)) {
                return slot_at(ITEMS(arr), i);
            }
            missed_index(scratch, n);
        } else {
            wrong_index(scratch, arr, index);
        }
        return &no_value;
    }
    if (arr->tag == CODE_OBJECT) {
        if (index->tag != CODE_STR) {
            wrong_index(scratch, arr, index);
            return &no_value;
        }
        const CodeValue *found = own_field(arr, index->str);
        return found ? found : &no_value;
    }
    code_index(scratch, arr, index); /* a character, or the error */
    return scratch;
}

/* Builds `{ "_class": class_name, "value": *value }` — the shape every core
 * handler's result takes, the `<Name>Result` convention:
 * what goes into `send` is a particle, so what comes back out
 * is one too, not a bare scalar.
 *
 * `slots` is a scratch buffer shaped exactly like the ones codegen.rs builds
 * for an object literal (`CODE_VALUE_SLOT_SIZE`-strided, addressed only via
 * `slot_at`) — zero-initialized before anything writes into it, which
 * matters here specifically: `code_str`/`code_copy` both call
 * `code_release` on their `out` first, and `code_release` reads `out->heap`
 * — on an *uninitialized* local that's garbage, not a real flag, so it has
 * to start at all-zero (reading as a payload-less number, `heap = 0`) for
 * that first release to be the no-op it's supposed to be. `code_copy`
 * rather than a raw struct copy for `value` for the same reason the doc
 * comment above `find_field` flags: a future handler whose result owns a
 * heap block needs it retained, and `code_copy` does that for free even
 * though the clock queries here never do. */
static void code_make_result(CodeValue *out, const char *class_name, const CodeValue *value) {
    const char *keys[2] = {"_class", "value"};
    _Alignas(8) char slots[2 * CODE_VALUE_SLOT_SIZE] = {0};
    code_str(slot_at(slots, 0), class_name);
    code_copy(slot_at(slots, 1), value);
    code_object(out, keys, slots, 2);
    /* `code_object` retained its own copy of each slot; these scratch ones
     * are done being needed the moment it returns. Harmless no-ops for
     * the clock queries (`slots[0]` is a literal, `slots[1]` a Number — neither is ever
     * `heap`), but load-bearing the moment a handler's `value` argument (see
     * this function's doc comment above `code_core_dispatch`) is itself
     * heap-owned: without this, that caller's own reference to `value`
     * would double-count against the fresh copy `code_object` just made. */
    code_release(slot_at(slots, 0));
    code_release(slot_at(slots, 1));
}

/* Builds `Exception { source, message, innerException }` — how a module (and,
 * once the C runtime has an error channel, the language itself) reports that
 * it could not do the work. `inner` may be NULL for the common case of a
 * failure with nothing beneath it.
 *
 * `message` is copied, not borrowed: callers build it into a stack buffer. */
void code_make_exception(CodeValue *out, const char *source, const char *message,
                         const CodeValue *inner) {
    make_exception(out, source, message, inner, NULL, NULL);
}

/* What a send is answered that reaches no handler, or one that may not start.
 * It says no place of its own: it gets the place, and the handler, of the
 * send it goes up from. */
void code_refuse_handler(CodeValue *out, const char *message) {
    make_exception(out, "core", message, NULL, NULL, NULL);
}

/* The same, saying where, when the program's own code is what failed: the
 * statement as `file:line:col` in `at`, and the class of the handler it is in
 * in `handler`. Last, and each only there when it is known. Must match
 * interpreter.rs's `exception`. */
static void make_exception(CodeValue *out, const char *source, const char *message,
                           const CodeValue *inner, const char *at, const char *handler) {
    const char *keys[6] = {"_class", "source", "message", "innerException"};
    _Alignas(8) char slots[6 * CODE_VALUE_SLOT_SIZE] = {0};
    int count = 4;
    code_str(slot_at(slots, 0), "Exception");
    code_str_owned(slot_at(slots, 1), source);
    code_str_owned(slot_at(slots, 2), message);
    if (inner) {
        code_copy(slot_at(slots, 3), inner);
    } else {
        code_null(slot_at(slots, 3));
    }
    if (at) {
        keys[count] = "at";
        code_str_owned(slot_at(slots, count++), at);
    }
    if (handler) {
        keys[count] = "handler";
        code_str_owned(slot_at(slots, count++), handler);
    }
    code_object(out, keys, slots, count);
    for (int i = 0; i < count; i++) {
        code_release(slot_at(slots, i));
    }
}

/* Whether this run is a linked module rather than a program of its own —
 * what `Linked` answers, just above.
 *
 * Set once, from the generated start-up of a `--target shared` build, before
 * a single statement of it runs (see codegen.rs's `lazy_init_fn`). Nothing
 * else writes it, and nothing ever clears it: what a build *is* does not
 * change while it runs. Zero for a program and for the interpreter, which is
 * the right answer for both. */
static int code_linked = 0;

void code_set_linked(void) { code_linked = 1; }

void code_core_dispatch(CodeValue *out, const CodeValue *particle) {
    /* `code_check_emittable` ran at the emit site, so a `_class` is here. A
     * non-Str one is not a class core knows, and core answers null like any
     * other recipient. */
    if (particle->tag != CODE_OBJECT) {
        code_null(out);
        return;
    }
    const CodeValue *class_val = find_field(particle, "_class");
    if (!class_val || class_val->tag != CODE_STR) {
        code_null(out);
        return;
    }

    if (strcmp(class_val->str, "Linked") == 0) {
        /* Whether this run is a module another program linked, rather than a
         * program of its own.
         *
         * Answered from the build, not from anything at runtime: `--target
         * shared` produces something to be linked and says so in its own
         * start-up, and no other target does. Nobody has to install
         * anything, tell it anything, or be present for it to be right.
         *
         * What it is for: the same source can be built both ways, and a few
         * things are only correct in one of them. Opening a listening socket
         * of your own is the usual one — a module that leaves a thread
         * running past its release point can never be unloaded, so a module
         * that may be linked reaches for a door its linker stands behind
         * instead. Reading command-line arguments and ending the process are
         * the same kind of thing: correct for a program, wrong for a part of
         * one.
         *
         * What it deliberately does *not* say is whether anyone is standing
         * behind you. That is not this layer's question, and a module asks
         * it of the thing that would need an answer.
         *
         * `code run` always says no: an interpreted run is a program.
         *
         * Must match interpreter.rs's `dispatch_core`. */
        CodeValue answer = {0};
        code_bool(&answer, code_linked != 0);
        code_make_result(out, "LinkedResult", &answer);
        code_release(&answer);
        return;
    }

    if (strcmp(class_val->str, "Timestamp") == 0) {
        /* Whole seconds since the Unix epoch — must match
         * interpreter.rs's `dispatch_core` exactly. Takes no operands,
         * so there is nothing to validate beyond the particle shape.
         * Zero-initialized for the same reason `code_make_result`'s
         * `slots` is: `code_number` releases `out` before setting it. */
        CodeValue ts = {0};
    #ifdef CODE_WASM
        code_number(&ts, code_host_now());
    #else
        code_number(&ts, (double)time(NULL));
    #endif
        code_make_result(out, "TimestampResult", &ts);
        return;
    }

    if (strcmp(class_val->str, "TimezoneOffset") == 0) {
        /* Minutes to add to UTC to get the reader's own clock — must match
         * interpreter.rs's `dispatch_core` exactly, sign included. JavaScript
         * counts it the other way round, which is where the negation in the
         * wasm host lives rather than here. */
        CodeValue off = {0};
    #ifdef CODE_WASM
        code_number(&off, code_host_tz_offset());
    #else
        time_t now = time(NULL);
    #ifdef _WIN32
        /* No `tm_gmtoff`: UTC's fields read back as local time, and the
         * difference is the offset. */
        struct tm utc;
        time_t as_local = (time_t)-1;
        if (gmtime_s(&utc, &now) == 0) {
            utc.tm_isdst = -1;
            as_local = mktime(&utc);
        }
        code_number(&off, as_local == (time_t)-1 ? 0.0 : difftime(now, as_local) / 60.0);
    #else
        struct tm local;
        if (localtime_r(&now, &local) == NULL) {
            code_number(&off, 0.0);
        } else {
            code_number(&off, (double)local.tm_gmtoff / 60.0);
        }
    #endif
    #endif
        code_make_result(out, "TimezoneOffsetResult", &off);
        code_release(&off);
        return;
    }

    if (strcmp(class_val->str, "Exit") == 0) {
        /* The end of the program, with the status it gives itself. Nothing
         * linked is closed first: this may be deep in a call one of those
         * modules made, and its threads may be running. The system takes back
         * what they hold, as it does when the program is stopped from
         * outside. Must match interpreter.rs's `exit`. */
        const CodeValue *code = find_field(particle, "code");
        if (!code || code->tag != CODE_NUMBER || !is_whole(code->number) ||
            code->number < 0 || code->number > 255) {
            code_refuse_handler(out, "'Exit' expects 'code', a whole number from 0 to 255");
            return;
        }
        if (closing) {
            /* It ends with the failure it is ending with. */
            closed = 1;
            code_refuse_handler(out, "the program is ending with a failure");
            return;
        }
    #ifndef CODE_WASM
        if (!code_linked) {
            exit((int)code->number);
        }
    #endif
        code_refuse_handler(out,
                            "'Exit' ends a program that runs by itself, and this one is held "
                            "by another");
        return;
    }

    /* Not a core class. Null rather than an error: sending a particle is not
     * a demand, and whether to act on one is the recipient's business — the
     * same answer `to this` and a native module give. */
    code_null(out);
}

/* ---- Native modules (`link "x.so" as x`, `send ... to x [get n]`) --------
 *
 * See code_abi.h for the contract every module implements. Loading is
 * dlopen/dlsym-based here, exactly as in the interpreter (native.rs) — never
 * cc-time static linking, so multiple linked modules that all export the
 * identically-named `code_module_dispatch` never collide: dlsym resolves
 * within one module's own handle, never the whole process.
 *
 * A module's result is never adopted directly — `code_native_dispatch`
 * always deep-copies it into a fresh, host-allocated value
 * (`code_native_copy_in`), then calls the module's *own* copy of
 * `code_release` (looked up from the same handle) to free whatever it
 * allocated. That is what keeps `CODE_CHECK_LEAKS` meaningful on both sides
 * of a dlopen boundary: two separate copies of this runtime, two separate
 * static `live_blocks` counters, each only ever freeing blocks it itself
 * allocated.
 *
 * A `.a` static module (`link "x.a" as x`, `code build` only) is a different story, handled
 * entirely by codegen.rs rather than by a `NativeHandle` here: it is linked
 * straight into the same binary as this very runtime, so it calls
 * `code_number`/`code_array`/... directly rather than bringing its own copy,
 * and its result needs no deep copy — it was built with the host's own
 * allocator to begin with. `code_static_module_check` and
 * `code_static_vars_object` below are the two bits of that path still
 * shared here rather than duplicated in generated IR. */

/* The ring below is touched from two threads once a module has one of its
 * own, so it is locked. Under CODE_WASM there are no native modules at all
 * (`code_native_open` refuses one) and the freestanding shim has no pthreads,
 * so the lock compiles away to nothing there. */
#ifdef CODE_WASM
typedef int CodeMutex;
#define code_mutex_init(m) ((void)(m))
#define code_mutex_lock(m) ((void)(m))
#define code_mutex_unlock(m) ((void)(m))
#else
typedef pthread_mutex_t CodeMutex;
#define code_mutex_init(m) pthread_mutex_init((m), NULL)
#define code_mutex_lock(m) pthread_mutex_lock(m)
#define code_mutex_unlock(m) pthread_mutex_unlock(m)
#endif

/* A module's queue as the module is handed it: a push through it is for the
 * file that was asking when it was, by its number, or -1 for none. */
typedef struct NativeAsker {
    struct NativeHandle *handle;
    int file;
    struct NativeAsker *next;
} NativeAsker;

typedef struct NativeHandle {
    /* The queue for nobody in particular. First, so that the handle is one. */
    NativeAsker nobody;
    /* The one the module has now, and those for the files that asked it. */
    NativeAsker *asker;
    NativeAsker *askers;
    /* How a `.so` is handed it, each NULL where it has no such export. */
    void (*set_inbound)(void *queue, CodeEmitFn emit);
    void (*instance_set_inbound)(void *instance, void *queue, CodeEmitFn emit);
    void (*set_inbound_to)(void *queue, CodeEmitToFn emit);
    void (*dispatch)(CodeValue *out, const CodeValue *particle);
    void (*release)(CodeValue *v);
    /* Optional: what the module wants told about the answer to a particle
     * it pushed — the program's handler's return value. NULL when the module
     * does not export `code_module_inbound_reply`, which is most of them: a
     * module that only announces things has no use for the answer. */
    CodeInboundReplyFn reply;
    /* The same with the number the module pushed it under (item 15). A
     * module that has this one is told through it, never through `reply`. */
    CodeInboundReplyToFn reply_to;
    /* Optional: the module's exported variables (constants). NULL when the
     * module doesn't export `code_module_vars` (a handlers-only
     * module) — in which case `code_native_vars_object` binds an empty
     * object. Unlike the two required symbols above, a missing one is not an
     * error. */
    const CodeVarList *(*vars)(void);
    /* Particles this module has pushed and the program hasn't handled yet —
     * see `code_emit_inbound`. A bounded ring: a module that runs away must
     * not grow the host's memory without bound, so the oldest entry is
     * dropped rather than the allocation growing. */
    CodeValue inbound[CODE_INBOUND_CAPACITY];
    /* The number each was pushed under, 0 for none, and the one of the
     * particle polled last: the answer given next is the answer to it, since
     * a drain answers each particle before it takes another. */
    uint64_t inbound_to[CODE_INBOUND_CAPACITY];
    uint64_t answering;
    /* The file each is for (`NativeAsker`). */
    int inbound_for[CODE_INBOUND_CAPACITY];
    int inbound_head;
    int inbound_count;
    /* Guards the three fields above and the deep copy that fills a slot.
     * Held for the whole of a push so a poll can never see a half-built
     * value. */
    CodeMutex lock;
    /* Optional `code_module_serving`: non-zero while this module still
     * expects to speak, which is what holds the program open after its last
     * statement (see `code_host_park`). NULL for a module that exports none,
     * and for every `.a` — a static module's exports are called by their
     * prefixed names from generated code, so there is no pointer to keep. */
    int (*serving)(void);
    /* Whether the module took the inbound channel — i.e. whether anything
     * but this thread can ever reach the ring. Decides what
     * `code_native_close` may do with the handle. */
    int has_inbound;
    /* The in-memory image this instance was loaded from, or -1. Held open
     * for the module's whole life: the loader identifies an object by the
     * file behind it, so closing this early would let a later instance be
     * handed the same identity and deduplicated into this one. */
    int image_fd;
    /* The `dlopen` result, kept only so a runtime-linked module can be
     * unloaded again (`code_runtime_unlink`). NULL for a `.a`, which was
     * never opened. A top-level `link` never reads it: that module stays
     * mapped for the life of the process, which is what lets an exported
     * value's key strings be borrowed rather than copied (see
     * `code_native_vars_object`). */
    void *lib;
    /* Set when this module was supplied by a host rather than opened from
     * a file (`code_abi.h` item 10). Every crossing below — dispatch,
     * exported values, whether it is still serving — goes through `host`
     * instead of the `dlsym`'d pointers above, which are all NULL then. */
    int from_host;
    CodeHostModule host;
    /* `code_abi.h` item 13: a module opened once and instantiated per link.
     * Set, every call goes to `instance_dispatch` with this link's
     * `instance` instead of to `dispatch`. NULL for every other module. */
    void *instance;
    void (*instance_dispatch)(void *instance, CodeValue *out, const CodeValue *particle);
    /* Optional `code_module_release` — `code_abi.h` item 9, the point at
     * which the module gives up the top-level values it otherwise owns for
     * its whole lifetime. NULL for every module that has none, which is all
     * of them except a `.code` library. */
    void (*module_release)(void);
    /* Optional `code_module_set_base_hears` and `code_module_use`, items 17
     * and 18, and who of this program hears what it emits to its base. */
    void (*set_base_hears)(void *ctx, CodeBaseHearsFn hears);
    void (*use)(const char *its, const CodeHostModule *mine);
    struct Ear *ear;
    /* Optional `code_module_drain` — runs this module's own inbound drain
     * once. A library has queues but no loop of its own to empty them, so a
     * host calls this when the guest's modules have pushed something. */
    void (*module_drain)(void);
    /* Set at cleanup: the program is done, and a push arriving after it is
     * dropped rather than queued. Without it a module thread still running
     * at exit would allocate into a ring nobody will drain, and
     * `code_check_leaks` would report those blocks as a leak — a race
     * between two threads showing up as a flaky failure in an unrelated
     * test. */
    int closed;
} NativeHandle;

/* The interpreter's words for it, `src/native.rs`. */
#define CODE_OTHER_RELEASE \
    "native module '%s' is of another release of Code (ABI version %u, this one's is %u) — " \
    "`code upgrade` brings a project's modules to the release it is run with"

/* Shared by both native-module paths (`.so` here, `.a` in codegen's direct
 * calls — see `code_static_vars_object` below): aborts with a consistent
 * message if `version` (whatever a module's `code_module_abi_version`
 * reported) doesn't match this runtime's `CODE_ABI_VERSION`. `what` names
 * the module in the error (a path for `.so`, the module's chosen prefix for
 * `.a`). */
void code_static_module_check(uint32_t version, const char *what) {
    if (version != CODE_ABI_VERSION) {
        char msg[512];
        snprintf(msg, sizeof msg, CODE_OTHER_RELEASE, what, (unsigned)version,
                 (unsigned)CODE_ABI_VERSION);
        code_runtime_error(msg);
    }
}

/* Defined below, next to `code_poll_inbound` — forward-declared so
 * `code_native_open` can hand its address to a module. */
void code_emit_inbound(void *queue, const CodeValue *value);
void code_emit_inbound_to(void *queue, const CodeValue *value, uint64_t to);
static int code_hearing;

/* ---- Being hosted -------------------------------------------------------
 *
 * `code_abi.h` item 10, from the guest's side. Installed by whoever opened
 * this module while their program was running; NULL in a program running on
 * its own, which is what keeps every existing application working unchanged.
 *
 * One pair per loaded module, not per link: a `.so` carries its own copy of
 * this runtime, so these statics are private to it and there is exactly one
 * host for it. */
static const CodeHostVtable *code_host = NULL;
static void *code_host_ctx = NULL;

void code_module_set_host(const CodeHostVtable *host, void *host_ctx) {
    code_host = host;
    code_host_ctx = host_ctx;
}

/* Builds a handle around a module the host supplied. No `dlopen`, no
 * symbols, no mapping of its own: everything this handle can do, it does by
 * calling back through the host. */
static NativeHandle *host_native(const CodeHostModule *supplied, char *err, size_t errlen) {
    if (!supplied->dispatch || !supplied->release) {
        snprintf(err, errlen, "the host offered a module with no dispatch");
        return NULL;
    }
    NativeHandle *nh = malloc(sizeof(NativeHandle));
    if (!nh) {
        code_runtime_error("out of memory");
    }
    memset(nh, 0, sizeof *nh);
    nh->from_host = 1;
    nh->host = *supplied;
    /* A host-supplied module never pushes. It cannot: the queue and its
     * drain belong to *this* module's runtime, while the thing actually
     * doing the work lives in the host's. Anything that has to speak first
     * is the host's own module, spoken for on the host's side. */
    nh->has_inbound = 0;
    code_mutex_init(&nh->lock);
    return nh;
}

/* ---- What is used for a library's links: item 18 ---------------------------
 *
 * `use mine for its` under a link of a library: the one who links it says what
 * the link it calls `its` is of. Kept here by that name; the library's code
 * asks for it each time it sends something there. */
typedef struct Used {
    char *its;
    NativeHandle *mine;
    struct Used *next;
} Used;

static Used *used = NULL;

#ifndef CODE_WASM
void code_module_use(const char *its, const CodeHostModule *mine) {
    char err[256];
    NativeHandle *nh = host_native(mine, err, sizeof err);
    if (!nh) code_runtime_error(err);
    Used *one = used;
    while (one && strcmp(one->its, its) != 0) one = one->next;
    if (!one) {
        one = malloc(sizeof *one);
        if (!one) code_runtime_error("out of memory");
        one->its = strcpy(malloc(strlen(its) + 1), its);
        one->next = used;
        used = one;
    }
    one->mine = nh;
}
#endif

void *code_used(const char *its) {
    for (Used *one = used; one; one = one->next) {
        if (strcmp(one->its, its) == 0) return one->mine;
    }
    return NULL;
}

/* The file of this program that is about to send a module something, or -1.
 * Generated code says so where a class is handled in several files: what the
 * module says to it later is for that one. Taken by the dispatch it is for. */
static int code_asker = -1;

void code_asks(long long file) { code_asker = (int)file; }

/* Who asks for a library, of what it is given: this and the library's number.
 * No program has as many files. */
#define LIBRARY_ASKS (1 << 24)

int code_web_asker(void) { return code_asker; }

/* The queue of a module for whoever is asking it now. Made once for each, and
 * as little freed as a handle that has one is (`code_native_close`). */
static NativeAsker *native_queue(NativeHandle *nh) {
    int file = code_asker;
    code_asker = -1;
    nh->nobody.handle = nh;
    nh->nobody.file = -1;
    if (file < 0) return &nh->nobody;
    NativeAsker *one = nh->askers;
    while (one && one->file != file) one = one->next;
    if (!one) {
        one = malloc(sizeof *one);
        if (!one) code_runtime_error("out of memory");
        one->handle = nh;
        one->file = file;
        one->next = nh->askers;
        nh->askers = one;
    }
    return one;
}

/* Hands a `.so` that speaks that queue, unless it has it. */
static void native_asked(NativeHandle *nh) {
    NativeAsker *queue = native_queue(nh);
    if (!nh->has_inbound || queue == nh->asker) return;
    nh->asker = queue;
    if (nh->instance_set_inbound) {
        nh->instance_set_inbound(nh->instance, queue, code_emit_inbound);
    } else {
        nh->set_inbound(queue, code_emit_inbound);
    }
    if (nh->set_inbound_to) nh->set_inbound_to(queue, code_emit_inbound_to);
}

/* The same for a `.a`, whose exports generated code calls by their names. */
void *code_static_asked(void *handle) { return native_queue((NativeHandle *)handle); }

/* ---- Where a module is ---------------------------------------------------
 *
 * A build writes down which file each `link` was of, and that file is where
 * the build was made. A library goes elsewhere: it is looked for beside the
 * library, then in the modules of the program that links it, then in those
 * installed for everyone, and where it was built last. A program looks where
 * it was built first. */
#define PATH_ROOM 4096

/* What the opener of this library said: where the library is, and the folder
 * of the program that links it (`code_abi.h` item 16). */
static char *opened_from = NULL;
static char *program_folder = NULL;

#ifndef CODE_WASM
static char *kept_text(const char *text) {
    char *kept = malloc(strlen(text) + 1);
    if (!kept) code_runtime_error("out of memory");
    return strcpy(kept, text);
}

void code_module_opened_from(const char *path, const char *program) {
    free(opened_from);
    free(program_folder);
    opened_from = kept_text(path);
    program_folder = program ? kept_text(program) : NULL;
}

/* `path` as the one file it is, or NULL where there is none. */
static char *one_file(const char *path) {
#ifdef _WIN32
    struct _stat64 found;
    if (_stat64(path, &found) != 0) return NULL;
    return _fullpath(NULL, path, 0);
#else
    return realpath(path, NULL);
#endif
}

static int is_separator(char c) {
#ifdef _WIN32
    return c == '/' || c == '\\';
#else
    return c == '/';
#endif
}

/* Cuts the last name off `path`. Answers whether there was more than it. */
static int cut_name(char *path) {
    size_t n = strlen(path);
    while (n > 0 && !is_separator(path[n - 1])) n--;
    while (n > 1 && is_separator(path[n - 1])) n--;
    if (n == 0 || n == strlen(path)) return 0;
    path[n] = '\0';
    return 1;
}

static int at(char *found, const char *folder, const char *name) {
    int n = snprintf(found, PATH_ROOM, "%s/%s", folder, name);
    if (n < 0 || n >= PATH_ROOM) return 0;
    FILE *file = fopen(found, "rb");
    if (file) fclose(file);
    return file != NULL;
}

/* Whether version `a` comes after `b`: by its numbers, and then as text. */
static int later_version(const char *a, const char *b) {
    while (*a && *b) {
        if (*a >= '0' && *a <= '9' && *b >= '0' && *b <= '9') {
            char *after_a, *after_b;
            unsigned long long x = strtoull(a, &after_a, 10), y = strtoull(b, &after_b, 10);
            if (x != y) return x > y;
            a = after_a;
            b = after_b;
        } else if (*a != *b) {
            return *a > *b;
        } else {
            a++;
            b++;
        }
    }
    return *a != '\0';
}

/* The latest version of the module that `tail` (`<name>/<version>/<file>`) is
 * of, in `modules`. */
static int at_any_version(char *found, const char *modules, const char *tail) {
    const char *version = strchr(tail, '/');
    const char *file = version ? strchr(version + 1, '/') : NULL;
    if (!file) return 0;
    char folder[PATH_ROOM], best[256] = "", one[PATH_ROOM], inside[PATH_ROOM];
    int n = snprintf(folder, sizeof folder, "%s/%.*s", modules, (int)(version - tail), tail);
    if (n < 0 || n >= (int)sizeof folder) return 0;
#ifdef _WIN32
    snprintf(one, sizeof one, "%s/*", folder);
    WIN32_FIND_DATAA entry;
    HANDLE each = FindFirstFileA(one, &entry);
    if (each == INVALID_HANDLE_VALUE) return 0;
    do {
        const char *name = entry.cFileName;
#else
    DIR *each = opendir(folder);
    if (!each) return 0;
    for (struct dirent *entry; (entry = readdir(each));) {
        const char *name = entry->d_name;
#endif
        snprintf(inside, sizeof inside, "%.200s/%s", name, file + 1);
        if (name[0] != '.' && strlen(name) < sizeof best && at(one, folder, inside)
            && (!best[0] || later_version(name, best))) {
            strcpy(best, name);
        }
#ifdef _WIN32
    } while (FindNextFileA(each, &entry));
    FindClose(each);
#else
    }
    closedir(each);
#endif
    if (!best[0]) return 0;
    snprintf(inside, sizeof inside, "%s/%s", best, file + 1);
    return at(found, folder, inside);
}

/* The `.code/modules` of the nearest folder from `from` up that has one. */
static int project_modules(char *modules, const char *from) {
    char folder[PATH_ROOM];
    if (!from || snprintf(folder, sizeof folder, "%s", from) >= (int)sizeof folder) return 0;
    do {
        if (snprintf(modules, PATH_ROOM, "%s/.code/modules", folder) >= PATH_ROOM) return 0;
#ifdef _WIN32
        DWORD known = GetFileAttributesA(modules);
        if (known != INVALID_FILE_ATTRIBUTES && (known & FILE_ATTRIBUTE_DIRECTORY)) return 1;
#else
        DIR *there = opendir(modules);
        if (there) {
            closedir(there);
            return 1;
        }
#endif
    } while (cut_name(folder));
    return 0;
}

/* The folder this library or program is in. */
static int own_folder(char *folder) {
    if (opened_from) {
        snprintf(folder, PATH_ROOM, "%s", opened_from);
        return cut_name(folder);
    }
#if defined(_WIN32)
    DWORD n = GetModuleFileNameA(NULL, folder, PATH_ROOM);
    if (n == 0 || n >= PATH_ROOM) return 0;
#elif defined(__APPLE__)
    uint32_t room = PATH_ROOM;
    if (_NSGetExecutablePath(folder, &room) != 0) return 0;
#else
    ssize_t n = readlink("/proc/self/exe", folder, PATH_ROOM - 1);
    if (n <= 0) return 0;
    folder[n] = '\0';
#endif
    return cut_name(folder);
}

/* Where the module `tail` is that was `built` into this, written to `found`.
 * `tail` is its place in `.code/modules` if it came from there, and else in
 * the folder of the file that links it. */
static const char *find_module(const char *built, const char *tail, char *found) {
    if (!opened_from) {
        FILE *there = fopen(built, "rb");
        if (there) {
            fclose(there);
            return built;
        }
    }
    const char *file = strrchr(tail, '/');
    file = file ? file + 1 : tail;
    char own[PATH_ROOM], modules[3][PATH_ROOM];
    int known[3] = {0, 0, 0};
    if (own_folder(own)) {
        if (at(found, own, tail) || at(found, own, file)) return found;
        known[0] = project_modules(modules[0], own);
    }
    known[1] = project_modules(modules[1], program_folder);
    // As `paths.rs` has it: Windows seldom sets HOME.
    const char *home = getenv("HOME");
#ifdef _WIN32
    if (!home || !*home) home = getenv("USERPROFILE");
    const char between = ';';
#else
    const char between = ':';
#endif
    if (home && *home) {
        known[2] = snprintf(modules[2], PATH_ROOM, "%s/.code/modules", home) < PATH_ROOM;
    }
    for (int i = 0; i < 2; i++) {
        if (known[i] && at(found, modules[i], tail)) return found;
    }
    for (const char *each = getenv("CODE_MODULE_PATH"); each && *each;) {
        const char *end = strchr(each, between);
        size_t n = end ? (size_t)(end - each) : strlen(each);
        char folder[PATH_ROOM];
        if (n > 0 && n < sizeof folder) {
            memcpy(folder, each, n);
            folder[n] = '\0';
            if (at(found, folder, tail) || at(found, folder, file)) return found;
        }
        each = end ? end + 1 : NULL;
    }
    if (known[2] && at(found, modules[2], tail)) return found;
    FILE *there = fopen(built, "rb");
    if (there) {
        fclose(there);
        return built;
    }
    /* Not the one it was built with, then: another version of it. */
    for (int i = 0; i < 3; i++) {
        if (known[i] && (at_any_version(found, modules[i], tail) || at(found, modules[i], file))) {
            return found;
        }
    }
    return NULL;
}
#endif

/* Opens `path` and builds the handle around it, or returns NULL with the
 * reason written into `err`.
 *
 * Split out of `code_native_open` because the two ways a link can fail have
 * to differ. A top-level `link` names a module in the source and the program
 * cannot run without it, so failing there ends the process. A `link` that
 * runs inside a handler is opening something the program worked out at run
 * time — a host loading a guest — and there the failure has to be a value
 * the program can answer, not the end of the host. Same opening, two
 * reporting rules, one implementation. */
/* Opens `path` as an object of its own, distinct from every other load of
 * the same file.
 *
 * **Who wants one of two opens it twice.** Links of one module share it,
 * which is settled before this is called; a `link new`, or a second program in
 * this process, wants one with a state of its own — its settings, its
 * connection. The loader does not see it that way: asked for a file it
 * already has, it hands back what it already loaded, and both end up sharing
 * one set of statics. Measured, and it is not a subtlety — configuring the
 * second silently changed what the first one signs with.
 *
 * So each load gets its own image of the same file, in memory, which the
 * loader has no reason to associate with any other. Nothing is written
 * anywhere: the file on disk stays the single copy, and there is no limit
 * beyond ordinary memory. (The loader's own namespaces would also work and
 * cost no copy, but glibc allows fifteen of them in a process — measured —
 * which is few enough to run out of while holding a handful of
 * applications.)
 *
 * Where there is no `memfd_create` (macOS), the image is a private
 * temporary file instead, which the caller removes as soon as it is loaded:
 * the loader keys what it has loaded by path, so a fresh name is a fresh
 * image all the same. `image_path` is set to what to `dlopen` either way.
 *
 * Returns -1 where this is not available, and the caller falls back to an
 * ordinary open — one instance, shared, as before.
 *
 * While copying it looks for the names `code_module_stateless` (`code_abi.h`
 * item 12) and `code_module_instance_new` (item 13)
 * in the file and says which it found in `*marked`: such a module can be
 * opened once and shared by every link — as it is, or with an instance of
 * its own per link — which `open_native` then checks properly. Looked for
 * in the bytes rather than by opening the file first, because opening a
 * `.code` library runs its top level. */
/* A temporary image file's name, gone once it is loaded or not needed
 * (macOS); a memfd's `/proc` path has nothing to remove. */
#if defined(_WIN32) && !defined(CODE_WASM)
/* Windows keeps a loaded library's file, so an image cannot be removed while
 * its program runs: each program's first image removes those of programs
 * that have ended, once. One still loaded refuses, and stays. */
static void sweep_images(void) {
    static volatile LONG swept = 0;
    if (InterlockedExchange(&swept, 1)) return;
    char dir[MAX_PATH], pattern[MAX_PATH + 32], old[MAX_PATH + 300];
    DWORD dir_len = GetTempPathA(sizeof dir, dir);
    if (dir_len == 0 || dir_len >= sizeof dir) return;
    snprintf(pattern, sizeof pattern, "%scode-module-*.dll", dir);
    WIN32_FIND_DATAA found;
    HANDLE each = FindFirstFileA(pattern, &found);
    if (each == INVALID_HANDLE_VALUE) return;
    do {
        snprintf(old, sizeof old, "%s%s", dir, found.cFileName);
        DeleteFileA(old);
    } while (FindNextFileA(each, &found));
    FindClose(each);
}
#endif

static void forget_image(char *image_path) {
#if !defined(CODE_WASM) && !defined(__linux__)
    if (image_path[0]) {
        unlink(image_path);
    }
#endif
    image_path[0] = '\0';
}

#define STATELESS_EXPORT "code_module_stateless"
#define INSTANCE_EXPORT "code_module_instance_new"
enum { MARKED_STATELESS = 1, MARKED_INSTANCES = 2 };
static int module_image(const char *path, int *marked, char *image_path, size_t image_len) {
    *marked = 0;
    image_path[0] = '\0';
#if !defined(CODE_WASM)
    int src = open(path, O_RDONLY | O_CLOEXEC);
    if (src < 0) {
        return -1;
    }
#if defined(__linux__)
    int image = memfd_create("code-module", MFD_CLOEXEC);
    if (image >= 0) {
        snprintf(image_path, image_len, "/proc/self/fd/%d", image);
    }
#elif defined(_WIN32)
    sweep_images();
    static volatile LONG next_image = 0;
    char dir[MAX_PATH];
    DWORD dir_len = GetTempPathA(sizeof dir, dir);
    int image = -1;
    if (dir_len > 0 && dir_len < sizeof dir) {
        /* `.dll`, or the loader adds it to the name. */
        snprintf(image_path, image_len, "%scode-module-%lu-%ld.dll", dir,
                 (unsigned long)GetCurrentProcessId(), (long)InterlockedIncrement(&next_image));
        image = _open(image_path, _O_CREAT | _O_EXCL | _O_WRONLY | O_CLOEXEC,
                      _S_IREAD | _S_IWRITE);
    }
    if (image < 0) {
        image_path[0] = '\0';
    }
#else
    const char *tmp = getenv("TMPDIR");
    snprintf(image_path, image_len, "%s/code-module-XXXXXX",
             tmp && *tmp ? tmp : "/tmp");
    int image = mkstemp(image_path);
    if (image >= 0) {
        fcntl(image, F_SETFD, FD_CLOEXEC);
    } else {
        image_path[0] = '\0';
    }
#endif
    if (image < 0) {
        close(src);
        return -1;
    }
    /* The tail of the previous read goes in front of the next, so a name
     * that straddles two reads is still found. */
    enum {
        CARRY = sizeof INSTANCE_EXPORT > sizeof STATELESS_EXPORT ? sizeof INSTANCE_EXPORT - 1
                                                                 : sizeof STATELESS_EXPORT - 1
    };
    char buf[CARRY + 65536];
    size_t carried = 0;
    for (;;) {
        ssize_t n = read(src, buf + carried, sizeof buf - carried);
        if (n == 0) {
            break;
        }
        if (n < 0 || write(image, buf + carried, (size_t)n) != n) {
            close(src);
            close(image);
            forget_image(image_path);
            return -1;
        }
        size_t have = carried + (size_t)n;
        if (memmem(buf, have, STATELESS_EXPORT, sizeof STATELESS_EXPORT - 1)) {
            *marked |= MARKED_STATELESS;
        }
        if (memmem(buf, have, INSTANCE_EXPORT, sizeof INSTANCE_EXPORT - 1)) {
            *marked |= MARKED_INSTANCES;
        }
        carried = have < CARRY ? have : CARRY;
        memmove(buf, buf + have - carried, carried);
    }
    close(src);
#ifdef _WIN32
    /* Held read-only: the loader will not open a file someone may still
     * write to. */
    close(image);
    image = open(image_path, O_RDONLY | O_CLOEXEC);
    if (image < 0) {
        forget_image(image_path);
    }
#endif
    return image;
#else
    (void)path;
    (void)image_len;
    return -1;
#endif
}

#ifndef CODE_WASM
/* Whether the library `lib` declares that it keeps no state and has nothing
 * that would make one instance per link matter: no queue it pushes into,
 * nothing holding the program open, no top-level values to give up. Only
 * then is one instance shared (`code_abi.h` item 12). */
static int has_no_life_of_its_own(void *lib) {
    return !dlsym(lib, "code_module_set_inbound") && !dlsym(lib, "code_module_serving")
           && !dlsym(lib, "code_module_release") && !dlsym(lib, "code_module_drain");
}

static int shares_one_instance(void *lib) {
    int (*stateless)(void) = (int (*)(void))dlsym(lib, STATELESS_EXPORT);
    return stateless && stateless() && has_no_life_of_its_own(lib);
}

/* Whether `lib` offers an instance per link (`code_abi.h` item 13), with
 * nothing that would tie it to one: no serving, release or drain, and a
 * module that pushes takes its queue per instance
 * (`code_module_instance_set_inbound`). */
static int offers_instances(void *lib) {
    int pushes = dlsym(lib, "code_module_set_inbound") != NULL;
    return dlsym(lib, INSTANCE_EXPORT) && dlsym(lib, "code_module_instance_dispatch")
           && (!pushes || dlsym(lib, "code_module_instance_set_inbound"))
           && !dlsym(lib, "code_module_serving") && !dlsym(lib, "code_module_release")
           && !dlsym(lib, "code_module_drain");
}
#endif

#ifndef CODE_WASM
/* What a module linked by this program is handed as its base (item 14),
 * defined with the program's dispatch chain further down. */
static void base_answer(CodeValue *out, const CodeValue *particle);
#endif

static NativeHandle *open_native(const char *path, char *err, size_t errlen) {
    /* A host, once installed, is the only way out. Not a fallback to opening
     * the file: a guest that could quietly reach past its host is a guest
     * whose memory cannot be reclaimed and whose reach cannot be bounded —
     * see `code_abi.h` item 10. */
    if (code_host && code_host->resolve) {
        CodeHostModule supplied = {0};
        if (code_host->resolve(code_host_ctx, path, &supplied)) {
            return host_native(&supplied, err, errlen);
        }
        /* The host did not furnish this one, so this module opens it itself
         * — its own file, its own settings. A host that wants a say answers;
         * one that does not, does not, and the guest is none the wiser. */
    }
#ifdef CODE_WASM
    (void)path;
    snprintf(err, errlen, "native modules are not available in a wasm build");
    return NULL;
#else
    /* Its own image, so this instance is nobody else's — see
     * `module_image`. A failure there is not fatal: the ordinary open still
     * works, it just shares with any other link of the same file. */
    int marked = 0;
    char image_path[4096];
    int image = module_image(path, &marked, image_path, sizeof image_path);
    void *handle = NULL;
    if (marked) {
        /* The ordinary open, which the loader shares between every link of
         * the file — what a module that keeps no state wants. */
        void *shared = dlopen(path, RTLD_NOW);
        int fits = shared && (((marked & MARKED_INSTANCES) && offers_instances(shared))
                              || ((marked & MARKED_STATELESS) && shares_one_instance(shared)));
        if (fits) {
            handle = shared;
            if (image >= 0) {
                close(image);
                image = -1;
            }
            forget_image(image_path);
        } else if (shared) {
            dlclose(shared);
        }
    }
    if (!handle && image >= 0) {
        handle = dlopen(image_path, RTLD_NOW);
        forget_image(image_path);
        if (!handle) {
            close(image);
            image = -1;
        }
    }
    if (!handle) {
        handle = dlopen(path, RTLD_NOW);
    }
    if (!handle) {
        snprintf(err, errlen, "cannot load native module '%s': %s", path, dlerror());
        return NULL;
    }

    uint32_t (*version_fn)(void) = (uint32_t (*)(void))dlsym(handle, "code_module_abi_version");
    if (!version_fn) {
        snprintf(err, errlen, "native module '%s' missing 'code_module_abi_version'", path);
        dlclose(handle);
        return NULL;
    }
    uint32_t version = version_fn();
    if (version != CODE_ABI_VERSION) {
        snprintf(err, errlen, CODE_OTHER_RELEASE, path, (unsigned)version,
                 (unsigned)CODE_ABI_VERSION);
        dlclose(handle);
        return NULL;
    }

    /* Before anything in it runs: its own modules are looked for from there. */
    void (*from)(const char *, const char *) =
        (void (*)(const char *, const char *))dlsym(handle, "code_module_opened_from");
    if (from) {
        char *whole = one_file(path);
        from(whole ? whole : path, program_folder);
        free(whole);
    }

    NativeHandle *nh = malloc(sizeof(NativeHandle));
    if (!nh) {
        code_runtime_error("out of memory");
    }
    /* Zeroed whole, not field by field. Every field below is assigned, but
     * that is exactly the promise that broke: a field added to this struct
     * later was set on the other two construction paths and missed here, so
     * a freshly opened module inherited whatever the last freed handle had
     * left in that byte. It read as "this module was supplied by a host",
     * and the module was never called at all — the program dispatched into
     * the wrong thing entirely, only when the allocator happened to hand
     * back a dirty block, which made it look like a layout-sensitive
     * corruption for a long time. Starting from zero costs nothing and
     * cannot be forgotten. */
    memset(nh, 0, sizeof *nh);
    nh->image_fd = image;
    nh->lib = handle;
    nh->dispatch = (void (*)(CodeValue *, const CodeValue *))dlsym(handle, "code_module_dispatch");
    nh->release = (void (*)(CodeValue *))dlsym(handle, "code_release");
    if (!nh->dispatch || !nh->release) {
        snprintf(err, errlen, "native module '%s' missing 'code_module_dispatch' or 'code_release'",
                 path);
        free(nh);
        dlclose(handle);
        if (image >= 0) {
            close(image);
        }
        return NULL;
    }
    /* Optional — a module without it simply has no exported variables. */
    nh->vars = (const CodeVarList *(*)(void))dlsym(handle, "code_module_vars");
    /* Also optional: only a module that wants an answer to what it pushed. */
    nh->reply = (CodeInboundReplyFn)dlsym(handle, "code_module_inbound_reply");
    nh->reply_to = (CodeInboundReplyToFn)dlsym(handle, "code_module_inbound_reply_to");
    /* Optional too: a module that holds the program open while it works. */
    nh->serving = (int (*)(void))dlsym(handle, "code_module_serving");
    /* Optional as well, and only a `.code` library has one: the point at
     * which this module may let go of its top-level values (item 9). */
    nh->module_release = (void (*)(void))dlsym(handle, "code_module_release");
    /* And the point at which it hands out what its own modules pushed.
     * Only a `.code` library has one, and only a host ever calls it. */
    nh->module_drain = (void (*)(void))dlsym(handle, "code_module_drain");
    nh->set_base_hears = (void (*)(void *, CodeBaseHearsFn))dlsym(
        handle, "code_module_set_base_hears");
    nh->use = (void (*)(const char *, const CodeHostModule *))dlsym(handle, "code_module_use");

    /* Opened once for every link (above), so this link gets an instance of
     * its own: its own settings, its own connection (`code_abi.h` item 13).
     * Never freed, like the handle: a module is not unloaded. */
    if (image < 0 && offers_instances(handle)) {
        void *(*make)(void) = (void *(*)(void))dlsym(handle, INSTANCE_EXPORT);
        nh->instance = make();
        nh->instance_dispatch = (void (*)(void *, CodeValue *, const CodeValue *))dlsym(
            handle, "code_module_instance_dispatch");
        if (!nh->instance) {
            snprintf(err, errlen, "native module '%s' could not make an instance", path);
            free(nh);
            return NULL;
        }
    }

    /* Also optional: a module that never speaks first doesn't export it.
     * The pusher handed across is *this* runtime's, not the module's own
     * copy — see code_abi.h for why that distinction matters. */
    memset(nh->inbound, 0, sizeof nh->inbound);
    nh->inbound_head = 0;
    nh->inbound_count = 0;
    nh->closed = 0;
    code_mutex_init(&nh->lock);
    /* Its base is this program (item 14): a module that asks its base gets
     * this program's handlers, nested, the way a guest's `send` reaches its
     * host. Every compiled `.so` carries `code_module_set_base` in its copy
     * of this runtime; one built before it does not, and asks nobody. */
    void (*set_base)(void (*)(CodeValue *, const CodeValue *), void (*)(CodeValue *)) =
        (void (*)(void (*)(CodeValue *, const CodeValue *), void (*)(CodeValue *)))dlsym(
            handle, "code_module_set_base");
    if (set_base) set_base(base_answer, code_release);
    void (*set_inbound)(void *, CodeEmitFn) =
        (void (*)(void *, CodeEmitFn))dlsym(handle, "code_module_set_inbound");
    nh->has_inbound = set_inbound != NULL;
    nh->set_inbound = set_inbound;
    /* A link with an instance of its own gets a queue of its own: handed to
     * that instance, never to the module-wide export another link's queue
     * would replace. */
    void (*instance_set_inbound)(void *, void *, CodeEmitFn) =
        nh->instance ? (void (*)(void *, void *, CodeEmitFn))dlsym(
                           handle, "code_module_instance_set_inbound")
                     : NULL;
    nh->instance_set_inbound = instance_set_inbound;
    nh->set_inbound_to =
        (void (*)(void *, CodeEmitToFn))dlsym(handle, "code_module_set_inbound_to");
    native_asked(nh);
    return nh;
#endif
}

/* A module linked at the top level: `path` is the file it was built with,
 * `tail` what it is looked for as, and `program` the folder of the program's
 * own file, which a library does not know: NULL. `its` is the link's name in
 * a library whose links may be given (item 18), and else NULL. */
void *code_native_open(const char *path, const char *tail, const char *program,
                       const char *its) {
    void *mine = its ? code_used(its) : NULL;
    if (mine) return mine;
    char err[2 * 4096 + 512];
#ifdef CODE_WASM
    (void)tail;
    (void)program;
#else
    if (program && !program_folder) program_folder = kept_text(program);
    char found[PATH_ROOM];
    const char *there = find_module(path, tail, found);
    if (!there && opened_from && !code_host) {
        snprintf(err, sizeof err,
                 "cannot find the module '%s' that '%s' links: it is not beside it, not in the "
                 "program's modules and not installed",
                 tail, opened_from);
        code_runtime_error(err);
    }
    if (there) path = there;
#endif
    NativeHandle *nh = open_native(path, err, sizeof err);
    if (!nh) {
        code_runtime_error(err);
    }
    return nh;
}

static void code_native_copy_in(CodeValue *out, const CodeValue *from);

/* ---- What a library emits to its base: item 17 ----------------------------
 *
 * The library's side keeps whom to tell in a slot of its own, two pointers:
 * an archive shares this runtime with the program and with other archives.
 * The program's side is an ear for each library: the files that link it, as
 * its `_code_hear` numbers them, which hear it once the job is done. */
typedef void (*CodeHearFn)(long long who, const CodeValue *particle, const CodeValue *address);

typedef struct Ear {
    CodeHearFn hear;
    long long *who;
    long long count;
} Ear;

void code_emitted_put(CodeHearFn hear, long long who, const CodeValue *particle,
                      const CodeValue *address);

void code_emit_to_base(void **slot, const CodeValue *particle) {
    if (slot[1]) ((CodeBaseHearsFn)slot[1])(slot[0], particle);
}

/* The particle is in the library's heap. */
void code_ear_hears(void *ctx, const CodeValue *particle) {
    Ear *ear = ctx;
    CodeValue mine = {0};
    code_native_copy_in(&mine, particle);
    for (long long i = 0; i < ear->count; i++) {
        code_emitted_put(ear->hear, ear->who[i], &mine, NULL);
    }
    code_release(&mine);
}

/* One more file that hears, in the ear kept in `*slot`. */
void *code_ear(void **slot, CodeHearFn hear, long long who) {
    Ear *ear = *slot;
    if (!ear) {
        ear = calloc(1, sizeof *ear);
        if (!ear) code_runtime_error("out of memory");
        ear->hear = hear;
        *slot = ear;
    }
    for (long long i = 0; i < ear->count; i++) {
        if (ear->who[i] == who) return ear;
    }
    long long *more = realloc(ear->who, (size_t)(ear->count + 1) * sizeof *more);
    if (!more) code_runtime_error("out of memory");
    ear->who = more;
    ear->who[ear->count++] = who;
    return ear;
}

void code_native_heard_by(void *handle, CodeHearFn hear, long long who) {
    NativeHandle *nh = handle;
    if (!nh->set_base_hears) return;
    nh->set_base_hears(code_ear((void **)&nh->ear, hear, who), code_ear_hears);
}

/* `use mine for its`, under this program's link of a library: `mine` is a
 * function of the program, which takes what the library sends to `its`. */
typedef void (*CodeMineFn)(CodeValue *out, const CodeValue *particle);

static void mine_dispatch(void *ctx, CodeValue *out, const CodeValue *particle) {
    CodeValue sent = {0};
    code_native_copy_in(&sent, particle);
    (*(CodeMineFn *)ctx)(out, &sent);
    code_release(&sent);
}

static void mine_release(void *ctx, CodeValue *value) {
    (void)ctx;
    code_release(value);
}

void code_native_use(void *handle, const char *its, CodeMineFn mine) {
    NativeHandle *nh = handle;
    if (!nh->use) {
        char msg[256];
        snprintf(msg, sizeof msg, "nothing can be used for '%s' of this module", its);
        code_runtime_error(msg);
    }
    CodeMineFn *kept = malloc(sizeof *kept);
    if (!kept) code_runtime_error("out of memory");
    *kept = mine;
    CodeHostModule given = {0};
    given.dispatch = mine_dispatch;
    given.release = mine_release;
    given.ctx = kept;
    nh->use(its, &given);
}

/* A queue for a `.a` static module, and nothing else.
 *
 * A `.so` gets its ring as part of the `NativeHandle` that `code_native_open`
 * builds around a `dlopen` result. A `.a` has no such thing — it is linked
 * straight into this binary, so codegen calls its `<prefix>_code_module_*`
 * functions directly and never needed a handle at all. Which is why static
 * modules could not speak first: there was nowhere to queue *into*, not a
 * decision that they shouldn't.
 *
 * So this allocates the same struct with only the ring live. The three
 * function pointers stay NULL and are never read: dispatch goes direct, there
 * is no per-module `code_release` (one runtime, the host's), and exported
 * variables come through `code_static_vars_object`. `code_native_close` frees
 * it and drains whatever is still queued, exactly as for a `.so`. */
void *code_static_open(void) {
    NativeHandle *nh = malloc(sizeof(NativeHandle));
    if (!nh) {
        code_runtime_error("out of memory");
    }
    /* See `open_native` for why this is a whole-struct zero. */
    memset(nh, 0, sizeof *nh);
    nh->image_fd = -1;
    nh->dispatch = NULL;
    nh->release = NULL;
    nh->vars = NULL;
    /* A `.a`'s reply export is called directly by generated code, by its
     * prefixed name, exactly as its dispatch is — there is no pointer to
     * keep here. */
    nh->reply = NULL;
    nh->serving = NULL;
    /* A `.a` was linked into this binary, not opened, so there is nothing to
     * unload and no separate release point — its cleanup is the program's. */
    nh->lib = NULL;
    nh->module_release = NULL;
    nh->from_host = 0;
    memset(&nh->host, 0, sizeof nh->host);
    memset(nh->inbound, 0, sizeof nh->inbound);
    nh->inbound_head = 0;
    nh->inbound_count = 0;
    nh->closed = 0;
    /* A `.a` is only given a handle at all because it declared an inbound
     * export — that is what `loader.rs` looks for before emitting the call. */
    nh->has_inbound = 1;
    code_mutex_init(&nh->lock);
    native_queue(nh);
    return nh;
}

/* Builds a fresh heap-owned string value by copying `s`'s bytes — unlike
 * `code_str`, whose caller always passes a program literal it doesn't own.
 * Needed here because a module's own string may become dangling the moment
 * its `code_release` runs.
 *
 * Part of the module-facing ABI, when modules started
 * returning `Exception` particles: an exception message is built at runtime,
 * usually into a stack buffer, and handing that to `code_str` — which only
 * borrows the pointer — leaves a dangling read the moment the handler
 * returns. See code_abi.h. */
void code_str_owned(CodeValue *out, const char *s) {
    size_t n = strlen(s);
    char *buf = heap_alloc(n + 1);
    memcpy(buf, s, n + 1);
    code_release(out);
    out->tag = CODE_STR;
    out->heap = 1;
    out->str = buf;
}

/* Deep-copies a value produced by a *different* copy of this runtime (a
 * dlopen'd module) into a fresh, host-owned value — see the section comment
 * above for why this can never be a plain assignment or retain. */
static void code_native_copy_in(CodeValue *out, const CodeValue *from) {
    switch (from->tag) {
    case CODE_NUMBER:
        code_number(out, from->number);
        return;
    case CODE_STR:
        code_str_owned(out, from->str);
        return;
    case CODE_BOOL:
        code_bool(out, from->boolean);
        return;
    case CODE_NULL:
        code_null(out);
        return;
    case CODE_ARRAY: {
        // Zero-initialized (calloc, not malloc): each recursive
        // code_native_copy_in call below may write a CODE_STR/CODE_ARRAY/
        // CODE_OBJECT result via a constructor that calls code_release(out)
        // *first* (see code_str_owned) — that reads out->heap, which has to
        // start real rather than garbage, same hazard code_make_result's
        // doc comment already flags.
        void *slots = LEN(from) > 0 ? calloc((size_t)LEN(from), CODE_VALUE_SLOT_SIZE) : NULL;
        for (long long i = 0; i < LEN(from); i++) {
            code_native_copy_in(slot_at(slots, i), slot_at(ITEMS(from), i));
        }
        code_array(out, slots, LEN(from));
        for (long long i = 0; i < LEN(from); i++) {
            code_release(slot_at(slots, i));
        }
        free(slots);
        return;
    }
    case CODE_OBJECT: {
        const char **keys = LEN(from) > 0 ? malloc((size_t)LEN(from) * sizeof(const char *)) : NULL;
        // Zero-initialized for the same reason the CODE_ARRAY case above is.
        void *slots = LEN(from) > 0 ? calloc((size_t)LEN(from), CODE_VALUE_SLOT_SIZE) : NULL;
        for (long long i = 0; i < LEN(from); i++) {
            keys[i] = KEYS(from)[i];
            code_native_copy_in(slot_at(slots, i), slot_at(ITEMS(from), i));
        }
        code_object(out, keys, slots, LEN(from));
        for (long long i = 0; i < LEN(from); i++) {
            code_release(slot_at(slots, i));
        }
        free(keys);
        free(slots);
        return;
    }
    }
}

/* ---- Inbound: a module speaking first --------------------------------------
 *
 * The other direction across the boundary. `code_module_dispatch` answers a
 * question; this lets a module raise one — a `terminal` pushing `Key`
 * particles as they arrive, say — which is what an event loop is made of.
 *
 * Deep-copied on the way in, exactly like a dispatch result: the value
 * belongs to the module's allocator until this returns, so nothing may be
 * retained. See `code_native_copy_in`.
 *
 * Callable from a thread the program knows nothing about: a module that
 * spawns one (a timer, a socket accept loop) pushes from there, which is what
 * makes an event loop more than polling. Everything that costs is inside the
 * lock — the ring's three fields *and* the deep copy that fills a slot, so a
 * poll never sees a half-built value. The copy allocates, which is why
 * `live_blocks` is atomic and `code_release`'s work stack is thread-local;
 * see both.
 *
 * The rest of the runtime stays single-threaded and unlocked. That holds
 * because a pushed value is only ever reachable from one thread at a time:
 * the pusher builds it alone, the ring holds it under this lock, and the
 * program owns it alone once `code_poll_inbound` hands it over. */

/* How long `code_host_park` sleeps before re-asking whether anything is still
 * serving. **Not a poll interval** — delivery is exact, since every push
 * signals below. This only bounds how long it takes to notice a module that
 * *stopped* serving without pushing on its way out. `interpreter.rs`'s
 * `SERVING_RECHECK` is the same number, because the two output modes have to
 * idle the same way. */
#define CODE_SERVING_RECHECK_SECONDS 1

#ifndef CODE_WASM
/* Raised by every push, waited on by `code_host_park`.
 *
 * One signal for every module rather than one per ring: the program waits for
 * *something* to arrive, not for a particular module to speak, and a condvar
 * per ring would mean choosing which one to sleep on. `interpreter.rs` keeps a
 * single pair for exactly the same reason.
 *
 * A count, not a bare signal, because the two sides race by design: a push can
 * land between the drain that emptied the rings and the park that follows it.
 * A signal sent in that window would be sent to nobody. A count survives the
 * gap — the parker sees it is already non-zero and returns without sleeping. */
static pthread_mutex_t code_wakeup_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t code_wakeup_cond = PTHREAD_COND_INITIALIZER;
static unsigned long code_wakeups = 0;
#endif

/* The file that what came by itself is for, or -1: of the particle polled
 * last, or that the page just told. Who hears it asks, once. */
static int code_hearing = -1;

long long code_hearing_for(void) {
    int file = code_hearing;
    code_hearing = -1;
    return file;
}

/* The module of this program that it is for instead, by its number, or -1: one
 * that asked for it through what it is given (`code_native_use`). */
long long code_hearing_library(void) {
    if (code_hearing < LIBRARY_ASKS) return -1;
    return code_hearing_for() - LIBRARY_ASKS;
}

void code_emit_inbound(void *queue, const CodeValue *value) {
    code_emit_inbound_to(queue, value, 0);
}

/* The same, with a number of the module's own beside the particle
 * (`code_abi.h` item 15). */
void code_emit_inbound_to(void *queue, const CodeValue *value, uint64_t to) {
    if (!queue || !value) {
        return;
    }
    NativeHandle *nh = ((NativeAsker *)queue)->handle;
    code_mutex_lock(&nh->lock);
    if (nh->closed) {
        /* The program has finished and drained. Nothing would ever read this,
         * and allocating it would read as a leak. */
        code_mutex_unlock(&nh->lock);
        return;
    }
    int slot;
    if (nh->inbound_count == CODE_INBOUND_CAPACITY) {
        /* Full: drop the oldest so a runaway module costs bounded memory
         * rather than unbounded. */
        slot = nh->inbound_head;
        code_release(&nh->inbound[slot]);
        memset(&nh->inbound[slot], 0, sizeof(CodeValue));
        nh->inbound_head = (nh->inbound_head + 1) % CODE_INBOUND_CAPACITY;
    } else {
        slot = (nh->inbound_head + nh->inbound_count) % CODE_INBOUND_CAPACITY;
        nh->inbound_count++;
    }
    code_native_copy_in(&nh->inbound[slot], value);
    nh->inbound_to[slot] = to;
    nh->inbound_for[slot] = ((NativeAsker *)queue)->file;
    code_mutex_unlock(&nh->lock);
#ifndef CODE_WASM
    /* After the ring's own lock is released, never while holding it: the
     * parker wakes into a drain, and waking it inside that critical section
     * only means it blocks again on the way out. */
    pthread_mutex_lock(&code_wakeup_lock);
    code_wakeups++;
    pthread_cond_broadcast(&code_wakeup_cond);
    pthread_mutex_unlock(&code_wakeup_lock);
#endif
    /* And the host's, when this program is a guest. Its own wakeup above is
     * signalled either way but nobody waits on it: a library's stream ran
     * once and returned, so the loop that would drain this queue belongs to
     * whoever opened it. */
    if (code_host && code_host->wake) {
        code_host->wake(code_host_ctx);
    }
}

/* Whether one linked module still expects to speak. Generated code asks this
 * of every `.so` handle it holds; the answer decides whether the program stays
 * up past its last statement. A module exporting no `code_module_serving`
 * holds nothing open, which is what keeps every program that ever worked
 * ending exactly when it used to. */
int code_native_serving(void *handle) {
    if (!handle) {
        return 0;
    }
    NativeHandle *nh = (NativeHandle *)handle;
    return nh->serving ? nh->serving() : 0;
}

/* Memory a long-running program is done with goes back to the system.
 *
 * glibc keeps what is freed, per arena, and it makes an arena for nearly
 * every thread (8 per core). Once one big block has been freed it also raises
 * its own limits, and each arena may then sit on up to 64 MB of nothing. A
 * host with many module threads held 1.4 GB that way with 91 MB in use.
 * Two halves, and neither is enough alone:
 *
 *  - `code_program_start`: few arenas. `malloc_trim` cannot give back the free
 *    end of a thread's arena, so what is left there is bounded by their number:
 *    64 MB for each arena but the main one.
 *  - `code_give_memory_back`: `malloc_trim`, when the program is about to wait.
 *
 * Fixed low limits (M_TRIM_THRESHOLD / M_MMAP_THRESHOLD) would also bound it,
 * and were measured: a 1 MB document took twice as long, because every large
 * block was fetched from the system anew. Here a program at work pays nothing. */
#if defined(__GLIBC__) && !defined(CODE_WASM)
#define CODE_MOST_ARENAS 4
#define CODE_TRIM_STEP ((size_t)64 << 20)
#define CODE_TRIM_LOOK_SECONDS 5
#define CODE_TRIM_AGAIN_SECONDS 20

/* First in an executable's `main`, before any module can start a thread. A
 * choice made through glibc's own environment variables stands. */
void code_program_start(void) {
    const char *tunables = getenv("GLIBC_TUNABLES");
    if (getenv("MALLOC_ARENA_MAX") || (tunables && strstr(tunables, "arena_max"))) {
        return;
    }
    mallopt(M_ARENA_MAX, CODE_MOST_ARENAS);
}

static double code_seconds(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (double)now.tv_sec + (double)now.tv_nsec / 1e9;
}

/* What this process holds that no file backs; 0 when it cannot be told. */
static size_t code_own_memory(void) {
    char text[128];
    int fd = open("/proc/self/statm", O_RDONLY | O_CLOEXEC);
    if (fd < 0) {
        return 0;
    }
    ssize_t n = read(fd, text, sizeof text - 1);
    close(fd);
    if (n <= 0) {
        return 0;
    }
    text[n] = '\0';
    unsigned long resident = 0, shared = 0;
    if (sscanf(text, "%*u %lu %lu", &resident, &shared) != 2 || shared > resident) {
        return 0;
    }
    return (size_t)(resident - shared) * (size_t)sysconf(_SC_PAGESIZE);
}

/* Only the program's own thread comes here, so the state is plain. Looks at
 * most every few seconds, and gives back when the program has grown by a step
 * since the last time, or, while it is large, every 20 s: what was in use
 * then may be free by now. The next look waits a hundred times as long as this
 * one took, so it is never more than a hundredth of the time. */
static void code_give_memory_back(void) {
    static double next_look = 0, last_trim = 0;
    static size_t left = 0;
    double now = code_seconds();
    if (now < next_look) {
        return;
    }
    next_look = now + CODE_TRIM_LOOK_SECONDS;
    size_t own = code_own_memory();
    if (own < left) {
        left = own;
    }
    if (own < CODE_TRIM_STEP
        || (own < left + CODE_TRIM_STEP && now < last_trim + CODE_TRIM_AGAIN_SECONDS)) {
        return;
    }
    malloc_trim(0);
    last_trim = code_seconds();
    left = code_own_memory();
    double rest = (last_trim - now) * 100;
    if (rest > CODE_TRIM_LOOK_SECONDS) {
        next_look = last_trim + rest;
    }
}
#else
void code_program_start(void) {}
#endif

/* Sleep until something is pushed, or until it is time to re-ask who is still
 * serving. Called once per iteration of the keep-alive loop generated at the
 * end of `main` (see codegen.rs's `gen_keep_alive`).
 *
 * This is why an application writes no keep-alive loop of its own, and why
 * that loop could never have been a plain `join`: a pushed particle is
 * dispatched to the program's own handlers, which run on *this* thread
 * between statements. A thread blocked in `join` is not between statements,
 * and every request would time out one frame below the handler that should
 * have answered it. So: park, wake on a push, drain, park again. */
void code_host_park(void) {
#ifndef CODE_WASM
#ifdef __GLIBC__
    /* Only with nothing waiting: whoever pushed is served first. */
    pthread_mutex_lock(&code_wakeup_lock);
    int idle = code_wakeups == 0;
    pthread_mutex_unlock(&code_wakeup_lock);
    if (idle) {
        code_give_memory_back();
    }
#endif
    struct timespec deadline;
    clock_gettime(CLOCK_REALTIME, &deadline);
    deadline.tv_sec += CODE_SERVING_RECHECK_SECONDS;

    pthread_mutex_lock(&code_wakeup_lock);
    while (code_wakeups == 0) {
        /* Non-zero is a timeout (or an error we treat as one): stop waiting
         * and let the caller re-ask whether anything is still serving. */
        if (pthread_cond_timedwait(&code_wakeup_cond, &code_wakeup_lock, &deadline) != 0) {
            break;
        }
    }
    /* Consumed whole: the drain that follows hands over everything queued in
     * one pass, so one park answers every push that led to it. */
    code_wakeups = 0;
    pthread_mutex_unlock(&code_wakeup_lock);
#endif
}

/* Pops the oldest queued particle into `out`, or returns 0 when the queue is
 * empty (including for a module that never pushes at all, and for a handle
 * that hasn't been linked yet — the generated drain loop runs over every
 * module global, some of which may still be null). */
int code_poll_inbound(void *queue, CodeValue *out) {
    if (!queue) {
        return 0;
    }
    NativeHandle *nh = (NativeHandle *)queue;
    code_mutex_lock(&nh->lock);
    if (nh->inbound_count == 0) {
        code_mutex_unlock(&nh->lock);
        return 0;
    }
    int slot = nh->inbound_head;
    code_copy(out, &nh->inbound[slot]);
    nh->answering = nh->inbound_to[slot];
    code_hearing = nh->inbound_for[slot];
    code_release(&nh->inbound[slot]);
    memset(&nh->inbound[slot], 0, sizeof(CodeValue));
    nh->inbound_head = (nh->inbound_head + 1) % CODE_INBOUND_CAPACITY;
    nh->inbound_count--;
    code_mutex_unlock(&nh->lock);
    return 1;
}

/* Hands a module the answer to a particle it pushed: whatever the program's
 * handler returned, or null when nothing handled it. Called by the generated
 * drain after each dispatch (see codegen.rs's `gen_drain_body`), and a no-op
 * for the modules — most of them — that export no
 * `code_module_inbound_reply`.
 *
 * `particle` and `result` stay the host's. The module reads what it needs
 * during the call and copies it out; nothing is retained across the return,
 * which is the same boundary rule every other crossing here follows. */
int code_native_reply(void *handle, const CodeValue *particle, const CodeValue *result) {
    if (!handle) {
        return 0;
    }
    NativeHandle *nh = (NativeHandle *)handle;
    if (nh->reply_to) {
        nh->reply_to(nh->answering, particle, result);
        return nh->answering != 0;
    }
    if (nh->reply) {
        nh->reply(particle, result);
        return 1;
    }
    return 0;
}

/* The number the particle polled last from this queue was pushed under. A
 * `.a` hears its answers by a direct call, so generated code asks for it. */
uint64_t code_inbound_answering(void *handle) {
    return handle ? ((NativeHandle *)handle)->answering : 0;
}

/* Frees the small `NativeHandle` `code_native_open` allocated — called once
 * per linked module as part of the program's end-of-run cleanup (see
 * codegen.rs's `emit_cleanup`), the same "owns nothing when it exits" rule
 * `code_check_leaks` already holds every `CodeValue` slot to. Does not
 * `dlclose` the module itself: nothing depends on unloading it before the
 * process exits anyway, and dlclose has its own sharp edges (a module with
 * `__attribute__((destructor))` running at an unexpected time, symbols still
 * live on a stack frame mid-unwind) that aren't worth taking on for no
 * actual benefit here. */
void code_native_close(void *handle) {
    if (!handle) {
        return;
    }
    NativeHandle *nh = (NativeHandle *)handle;
    /* Anything still queued at exit is this runtime's to free — the
     * "owns nothing when it exits" rule `code_check_leaks` enforces. */
    code_mutex_lock(&nh->lock);
    for (int i = 0; i < nh->inbound_count; i++) {
        code_release(&nh->inbound[(nh->inbound_head + i) % CODE_INBOUND_CAPACITY]);
    }
    nh->inbound_count = 0;
    nh->closed = 1;
    int has_inbound = nh->has_inbound;
    code_mutex_unlock(&nh->lock);
    if (has_inbound) {
        /* Deliberately not freed. A module that took the inbound channel may
         * still have a thread holding this pointer, and there is no way to
         * ask it to stop — the ABI has no shutdown call, on purpose (a module
         * that must be asked politely before the program may exit is a module
         * that can hang it). Leaving the struct mapped, with `closed` set,
         * turns a late push into a no-op instead of a use-after-free. It is
         * one small malloc per linked module, and `code_check_leaks` doesn't
         * see it: this is not a refcounted block. */
        return;
    }
    if (nh->ear) {
        free(nh->ear->who);
        free(nh->ear);
    }
    free(nh);
}

/* `send <particle> to <alias> [get <name>]` for a linked native module.
 * `handle` is whatever `code_native_open` returned for that alias. */
void code_native_dispatch(void *handle, CodeValue *out, const CodeValue *particle) {
    code_null(out);
    if (handle && ((NativeHandle *)handle)->from_host) {
        /* Answered through the host, and the deep copy still happens: the
         * answer was built by the host's copy of this runtime, so it is no
         * more ours to keep than a `.so`'s would be. */
        NativeHandle *nh = (NativeHandle *)handle;
        CodeValue result = {0};
        nh->host.dispatch(nh->host.ctx, &result, particle);
        code_native_copy_in(out, &result);
        nh->host.release(nh->host.ctx, &result);
        return;
    }
    if (!handle) {
        /* Only reachable through a stale alias: a library that was released
         * and then dispatched to without being initialised again. Saying so
         * beats dereferencing the closed handle. */
        fail("this module was released");
        return;
    }
    NativeHandle *nh = (NativeHandle *)handle;
    CodeValue result = {0};
    native_asked(nh);
    if (nh->instance_dispatch) {
        nh->instance_dispatch(nh->instance, &result, particle);
    } else {
        nh->dispatch(&result, particle);
    }
    code_native_copy_in(out, &result);
    nh->release(&result);
}

/* ---- How deep one handler may go -------------------------------------
 *
 * A handler may be on the call stack more than once — a base module asks a
 * linked module, which asks its base back, which asks on — but not without
 * bound: past this many live invocations of one handler the emit answers
 * an `Exception`, which is a loop being caught rather than the stack being
 * overflowed. The compiled prologue (`codegen.rs`) counts against this; the
 * interpreter's `MOST_LIVE` is the same number, on purpose. */
int code_most_live(void) { return CODE_MOST_LIVE; }

/* The other side of the same rule, for a module written in `code`. Its
 * exported `code_module_dispatch` (generated — see `define_library_exports`
 * in codegen.rs) is handed a particle built by *another* copy of this
 * runtime: the program that linked it. That particle is the caller's, and
 * the caller frees it when the call returns. A handler that kept a piece
 * of it — `last = particle._class` — kept a pointer into memory that was
 * never counted in this module's bookkeeping, and read noise, or worse,
 * on the next call.
 *
 * So a particle is copied in before a single handler sees it, exactly as
 * the module's answer is copied out by `code_native_dispatch` on the way
 * back. Values never cross this boundary by shared ownership, in either
 * direction. `chain` is the module's own `_code_dispatch_this`; the copy is
 * released once it has answered, having by then retained whatever a
 * handler chose to keep. */
#ifndef CODE_WASM
static int flows_hosted;
long long code_flow_begin(const char *target, const CodeValue *particle, const char *root_from);
void code_flow_finish(long long id, const CodeValue *answer);
#endif
void code_dispatch_copied(void (*chain)(CodeValue *out, const CodeValue *particle), CodeValue *out,
                          const CodeValue *particle) {
    CodeValue own = {0};
    code_native_copy_in(&own, particle);
#ifndef CODE_WASM
    /* A call from whoever holds this library is where an interaction of its
     * starts, seen from inside: a root from `host`, which the host splices
     * under the step that called. Only once the host asked for it
     * (`code_module_flows`), and against this library's own copy of the
     * particle — the host's belongs to the host's allocator. */
    long long flow = flows_hosted ? code_flow_begin("this", &own, "host") : -1;
#endif
    chain(out, &own);
#ifndef CODE_WASM
    code_flow_finish(flow, out);
#endif
    code_release(&own);
}

/* ---- Modules linked while the program is running ---------------------
 *
 * `link <expr> as <name>` inside a handler (see `ast::Stmt::LinkRuntime`).
 * Everything below exists because such a module has no alias to be found
 * by: the program holds it as an ordinary value and may pass it around, so
 * this table is the only thing that outlives the binding.
 *
 * Rows are appended and never reused, even after `unlink` empties one. Reuse
 * would turn a stale address into a *live* one naming an unrelated
 * module — the exact failure this table exists to prevent — and an
 * ever-growing array of NULLs is much the cheaper problem.
 *
 * Not locked. Every one of these runs on the thread executing the program's
 * statements, the same thread that drains the inbound ring, and a module
 * that could speak from a thread of its own is refused at link time. */
typedef struct HostedGuest HostedGuest;
typedef struct {
    NativeHandle *handle;
    /* The path this row was opened from, owned here. NULL once the row is
     * empty. */
    char *path;
    /* The file that is, for the next `link` of it to find — NULL for one a
     * `link new` opened, which is that link's alone — and how many links it
     * has: the last `unlink` closes it. */
    char *file;
    long long links;

    /* Which guest row this program keeps for it, or -1 for a module that
     * cannot be hosted. A row, not a pointer — see the hosting tables. */
    long long guest;

    /* The name it was linked as — a codegen literal, never freed. Where a
     * trace says a particle this module pushed came from. */
    const char *name;

    /* Its `code_module_flows_take`, when this program defines `Trace` and the
     * library can record — NULL otherwise. */
    void (*flows_take)(CodeValue *out);
    /* And its `code_module_flows_quiet`. */
    void (*flows_quiet)(int on);
} RuntimeModule;

static RuntimeModule *runtime_modules = NULL;
static long long runtime_module_count = 0;
static long long runtime_module_cap = 0;

/* The field an address value carries, kept in step with
 * `interpreter::MODULE_FIELD` — the two backends mint the same value. */
#define CODE_MODULE_FIELD "_module"

/* The row an address names, or -1 with the reason failed. Strict about the
 * shape on purpose: an address is something the runtime minted, so anything
 * else is a program mistake worth naming precisely rather than a lookup that
 * quietly finds nothing. */
static long long module_row(const CodeValue *address) {
    if (address->tag != CODE_OBJECT) {
        char msg[112];
        snprintf(msg, sizeof msg, "expected a module address (from a 'link' inside a handler), found %s %s",
                 article_for(address), type_name(address));
        fail(msg);
        return -1;
    }
    if (code_list_len(address) == 0) {
        /* What `link "file" as name` binds (`interpreter.rs` says the same). */
        fail("expected a module address (from a 'link' inside a handler), found an empty object "
             "— a linked .code file's handlers are this program's own: send to `this`");
        return -1;
    }
    const CodeValue *row = find_field(address, CODE_MODULE_FIELD);
    if (!row || row->tag != CODE_NUMBER || row->number < 0) {
        fail("expected a module address (from a 'link' inside a handler), found an ordinary object");
        return -1;
    }
    return (long long)row->number;
}

/* The module a valid address names, or NULL with the reason failed. Both
 * readings of "nothing here" — a row past the end and a row `unlink` emptied
 * — are the same mistake seen from the program's side, so they read alike. */
static NativeHandle *module_at(const CodeValue *address) {
    long long row = module_row(address);
    if (row < 0) {
        return NULL;
    }
    if (row >= runtime_module_count || !runtime_modules[row].handle) {
        fail("this module has been unlinked");
        return NULL;
    }
    return runtime_modules[row].handle;
}

/* Writes the address value for `row` into `out`. */
static void module_address(CodeValue *out, long long row) {
    const char *keys[1] = {CODE_MODULE_FIELD};
    _Alignas(8) char slots[CODE_VALUE_SLOT_SIZE] = {0};
    code_number(slot_at(slots, 0), (double)row);
    code_object(out, keys, slots, 1);
    code_release(slot_at(slots, 0));
}

/* ---- Hosting (debug build) ---------------------------------------------- */
struct HostedGuest {
    char *app;
};

typedef struct {
    long long guest;
    char *name;
    int offered;
} HostedModule;

static HostedGuest *hosted_guests = NULL;
static long long hosted_guest_count = 0;
static long long hosted_guest_cap = 0;
static HostedModule *hosted_modules = NULL;
static long long hosted_module_count = 0;
static long long hosted_module_cap = 0;

static void *row_handle(long long row) { return (void *)(uintptr_t)(row + 1); }
static long long handle_row(void *handle) { return (long long)(uintptr_t)handle - 1; }

/* The program's own dispatch chain — what `send ... to this` calls. Filled
 * in at startup by generated code, because only codegen knows the chain's
 * name; NULL in a program with no handlers at all, which then offers
 * nothing. */
static void (*code_program_dispatch)(CodeValue *out, const CodeValue *particle) = NULL;
/* Where a class has several handlers, the one that has all of them hear what
 * came by itself; `code_program_dispatch` asks one. */
static void (*code_program_hears)(CodeValue *out, const CodeValue *particle) = NULL;

void code_set_program_hears(void (*fn)(CodeValue *out, const CodeValue *particle)) {
    code_program_hears = fn;
}

static void code_program_hear(CodeValue *out, const CodeValue *particle) {
    (code_program_hears ? code_program_hears : code_program_dispatch)(out, particle);
}

/* `takes_failures`: whether one of the handlers is `Exception … =>`. */
void code_set_program_dispatch(void (*fn)(CodeValue *out, const CodeValue *particle),
                               int takes_failures) {
    code_program_dispatch = fn;
    has_last_handler = takes_failures;
}

/* ---- Asking the base: item 14 ---------------------------------------------
 *
 * A module may ask the program that linked it a question, and get the
 * program's handler's answer back. Only one written in another language:
 * a `.code` file tells its base and does not ask it. `code_base_ask` is what such a module calls.
 *
 * Which program is "the base" depends on where this copy of the runtime
 * sits, and the order below is what keeps that right in every layout:
 *
 *  - This runtime *is* a program with handlers (a compiled program, or a
 *    compiled application built `--target shared`). Then a `.a` module
 *    linked into it shares this runtime, and its base is this program: its
 *    own dispatch chain answers. Asked first, so an application that is
 *    itself hosted still answers its own modules rather than its host.
 *  - This runtime belongs to a `.so` module with no handlers of its own (a
 *    module written in Rust or C carries a copy). Then whoever opened it
 *    handed over a base with `code_module_set_base`, and that answers.
 *  - Neither: nobody to ask, and the answer is null.
 *
 * The answer lands in this runtime's heap either way: a base in another
 * copy of the runtime builds it in its own, so it is copied in and handed
 * back to the base's own release. */
static void (*code_base_ask_fn)(CodeValue *out, const CodeValue *particle) = NULL;
static void (*code_base_release_fn)(CodeValue *v) = NULL;

void code_module_set_base(void (*ask)(CodeValue *out, const CodeValue *particle),
                          void (*release)(CodeValue *v)) {
    code_base_ask_fn = ask;
    code_base_release_fn = release;
}

void code_base_ask(CodeValue *out, const CodeValue *particle) {
    code_null(out);
    if (code_program_dispatch) {
        code_program_dispatch(out, particle);
        return;
    }
    if (!code_base_ask_fn) return;
    CodeValue foreign = {0};
    code_base_ask_fn(&foreign, particle);
    code_native_copy_in(out, &foreign);
    if (code_base_release_fn) code_base_release_fn(&foreign);
}

/* The other side: a module this program opened asks, and the program's
 * handlers answer, nested, on this thread. The particle was built by the
 * module's own runtime, so it is copied into this one first. */
#ifndef CODE_WASM
static void base_answer(CodeValue *out, const CodeValue *particle) {
    code_null(out);
    if (!code_program_dispatch) return;
    CodeValue mine = {0};
    code_native_copy_in(&mine, particle);
    code_program_dispatch(out, &mine);
    code_release(&mine);
}
#endif

/* What a step that answered the Exception `answer` says went wrong. Must agree
 * with `flows.rs`'s `failure_of`. Codegen reaches it only through
 * `code_flow_finish`, in a program that defines `Trace`. */
static void flow_failure(CodeValue *out, const CodeValue *answer) {
    static const char *keys[2] = {"message", "at"};
    char fields[2 * CODE_VALUE_SLOT_SIZE] = {0};
    for (int f = 0; f < 2; f++) {
        const CodeValue *v = find_field(answer, keys[f]);
        if (v) code_copy(slot_at(fields, f), v);
        else code_null(slot_at(fields, f));
    }
    code_object(out, keys, fields, 2);
    for (int f = 0; f < 2; f++) code_release(slot_at(fields, f));
}

/* Whether nothing is recorded just now, because `Trace` runs or what it emitted
 * is heard: asked with -1, set with 0 or 1. Null in a program without `Trace`,
 * which then links none of this: not `static`, or the C compiler sees the one
 * thing it is ever set to and links that into every program. */
int (*code_flow_quiet)(int) = NULL;

#ifndef CODE_WASM
/* ---- Flows — what one interaction did, for the program's `Trace` --------
 *
 * The compiled half of `src/flows.rs`, which this must match field for field
 * and rule for rule. Only a
 * program that defines `Trace` calls any of this — codegen emits the calls
 * for no one else — and it is switched on by `code_flow_on` at the start of
 * `main`.
 *
 * Nothing here is `heap_alloc`ed: a step's class name is `malloc`ed and freed
 * again when the trace is delivered, so the leak check sees only the Trace
 * value itself, which the program owns once it is handed over. The root's
 * particle and a step's failure are retained, not copied, and released on
 * delivery. */
#define FLOW_MOST_STEPS 500
typedef struct {
    long long parent;
    char *target, *class_name;
    /* Which held program it ran in, or NULL for this program's own step. */
    char *program;
    double at, ms;
    int ok;
    /* `{ message, at }` of the Exception it answered, null when it went well. */
    CodeValue failure;
} FlowStep;
static int flows_on, flows_delivering, flow_running;
static FlowStep flow_steps[FLOW_MOST_STEPS];
static long long flow_open[FLOW_MOST_STEPS];
static long long flow_len, flow_depth, flow_dropped;
static double flow_started, flow_clock;
static char *flow_from;
static CodeValue flow_particle;
static const char **flow_handled;
static size_t flow_handled_len, flow_handled_cap;
/* Held by a host that asked for this library's steps (`code_module_flows`),
 * `flows_hosted` (declared above `code_dispatch_copied`) sends a finished
 * interaction to the outbox for the host to collect, rather than to a
 * `Trace` handler of its own. */
static CodeValue *flow_outbox;
static size_t flow_outbox_len, flow_outbox_cap;
/* Whole interactions a held program had on its own, waiting to be handed
 * to `Trace` the moment nothing of this program's is running. */
static CodeValue *flow_pending;
static size_t flow_pending_len, flow_pending_cap;

static double flow_mono_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec * 1000.0 + (double)t.tv_nsec / 1e6;
}
static double flow_unix_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    return (double)t.tv_sec * 1000.0 + (double)t.tv_nsec / 1e6;
}
static const char *flow_class(const CodeValue *particle) {
    if (particle->tag != CODE_OBJECT) return "";
    const CodeValue *c = find_field(particle, "_class");
    return c && c->tag == CODE_STR && c->str ? c->str : "";
}
static double flow_round(double ms) { return floor(ms * 1000.0 + 0.5) / 1000.0; }

/* What this program holds keeps quiet with it: what the held one emits would
 * otherwise be an interaction of its own, traced, written to it again, and on. */
static int flow_quiet_here(int on) {
    if (on >= 0 && on != flows_delivering) {
        flows_delivering = on;
        for (long long i = 0; i < runtime_module_count; i++) {
            if (runtime_modules[i].handle && runtime_modules[i].flows_quiet) {
                runtime_modules[i].flows_quiet(on);
            }
        }
    }
    return flows_delivering;
}
void code_flow_on(void) {
    flows_on = 1;
    code_flow_quiet = flow_quiet_here;
}

/* A class the program answers. A pushed particle nobody answers is dropped
 * rather than handled, so it is no interaction — the interpreter asks its
 * handler table the same question. */
void code_flow_handles(const char *class_name) {
    flow_handled = grow(flow_handled, &flow_handled_cap, flow_handled_len + 1, sizeof(const char *));
    flow_handled[flow_handled_len++] = class_name;
}
static int flow_is_handled(const CodeValue *particle) {
    const char *class_name = flow_class(particle);
    for (size_t i = 0; i < flow_handled_len; i++) {
        if (strcmp(flow_handled[i], class_name) == 0) return 1;
    }
    return 0;
}

/* Opens a boundary; answers the step to close, or a negative number when
 * nothing was opened (-1: not recording, -2: past the cap, only counted).
 * `root_from` is where a root came from, NULL when something is already
 * running. The root is always step 0 — that is how `code_flow_finish` knows
 * the interaction is over. */
long long code_flow_begin(const char *target, const CodeValue *particle, const char *root_from) {
    if (!flows_on || flows_delivering) return -1;
    if (!flow_running) {
        if (!root_from) return -1;
        flow_running = 1;
        flow_started = flow_unix_ms();
        flow_clock = flow_mono_ms();
        flow_from = strdup(root_from);
        memset(&flow_particle, 0, sizeof flow_particle);
        code_copy(&flow_particle, particle);
        flow_len = flow_depth = flow_dropped = 0;
    }
    if (flow_len >= FLOW_MOST_STEPS) {
        flow_dropped++;
        return -2;
    }
    long long id = flow_len++;
    flow_steps[id] = (FlowStep){
        flow_depth ? flow_open[flow_depth - 1] : -1,
        strdup(target),
        strdup(flow_class(particle)),
        NULL,
        flow_mono_ms() - flow_clock,
        0.0,
        1,
        { CODE_NULL, 0, { 0 } },
    };
    flow_open[flow_depth++] = id;
    return id;
}

/* The same, for a particle a module pushed: a root from `from`, but only
 * when the program answers its class. */
long long code_flow_begin_push(const char *from, const CodeValue *particle) {
    if (!flows_on || flow_running || !flow_is_handled(particle)) return -1;
    return code_flow_begin("this", particle, from);
}

/* Where a finished trace goes: to the host that asked for it, when this is a
 * held library, otherwise to this program's own `Trace` — run with nothing
 * recording, so the handler's own work is never another trace. Takes the
 * value over either way. */
static void flow_hand_over(CodeValue trace) {
    if (flows_hosted) {
        flow_outbox = grow(flow_outbox, &flow_outbox_cap, flow_outbox_len + 1, sizeof(CodeValue));
        flow_outbox[flow_outbox_len++] = trace;
        return;
    }
    if (code_program_dispatch) {
        CodeValue answer = {0};
        flow_quiet_here(1);
        code_program_dispatch(&answer, &trace);
        code_nobody_took(&trace, &answer, 0);
        flow_quiet_here(0);
        code_release(&answer);
    }
    code_release(&trace);
}

static void flow_deliver_pending(void) {
    size_t next = 0;
    while (!flow_running && next < flow_pending_len) {
        flow_hand_over(flow_pending[next++]);
    }
    if (next == flow_pending_len) {
        flow_pending_len = 0;
    } else {
        memmove(flow_pending, flow_pending + next, (flow_pending_len - next) * sizeof(CodeValue));
        flow_pending_len -= next;
    }
}

static const CodeValue *flow_field(const CodeValue *v, const char *name) {
    return v && v->tag == CODE_OBJECT ? find_field(v, name) : NULL;
}
static double flow_number(const CodeValue *v) { return v && v->tag == CODE_NUMBER ? v->number : 0.0; }
static const char *flow_text(const CodeValue *v) {
    return v && v->tag == CODE_STR && v->str ? v->str : "";
}

/* `obj` with a null `program` field filled in — how a held program's own
 * interaction says which one it was. */
static void flow_stamped(CodeValue *out, const CodeValue *obj, const char *program) {
    if (obj->tag != CODE_OBJECT) {
        code_copy(out, obj);
        return;
    }
    char *values = calloc((size_t)(LEN(obj) ? LEN(obj) : 1), CODE_VALUE_SLOT_SIZE);
    if (!values) code_runtime_error("out of memory");
    for (long long i = 0; i < LEN(obj); i++) {
        const CodeValue *v = slot_at(ITEMS(obj), i);
        if (strcmp(KEYS(obj)[i], "program") == 0 && v->tag == CODE_NULL)
            code_str_owned(slot_at(values, i), program);
        else
            code_copy(slot_at(values, i), v);
    }
    code_object(out, KEYS(obj), values, LEN(obj));
    for (long long i = 0; i < LEN(obj); i++) code_release(slot_at(values, i));
    free(values);
}

/* Adds a held program's steps under `parent`, renumbered into this
 * interaction and placed from the step that made the call — the `started`
 * times are whole milliseconds, and a guest's steps are often a fraction of
 * one. Past the cap they are counted. Must match `flows.rs`'s `splice`. */
static void flow_splice(long long parent, const CodeValue *trace, const char *program) {
    const CodeValue *steps = flow_field(trace, "steps");
    double offset = flow_steps[parent].at;
    long long base = flow_len;
    for (long long i = 0; steps && steps->tag == CODE_ARRAY && i < LEN(steps); i++) {
        const CodeValue *step = slot_at(ITEMS(steps), i);
        if (flow_len >= FLOW_MOST_STEPS) {
            flow_dropped++;
            continue;
        }
        const CodeValue *own_parent = flow_field(step, "parent");
        const CodeValue *own_program = flow_field(step, "program");
        const CodeValue *ok = flow_field(step, "ok");
        const CodeValue *failure = flow_field(step, "failure");
        FlowStep *mine = &flow_steps[flow_len++];
        *mine = (FlowStep){
            own_parent && own_parent->tag == CODE_NUMBER ? base + (long long)own_parent->number : parent,
            strdup(flow_text(flow_field(step, "target"))),
            strdup(flow_text(flow_field(step, "class"))),
            strdup(own_program && own_program->tag == CODE_STR ? flow_text(own_program) : program),
            offset + flow_number(flow_field(step, "at")),
            flow_number(flow_field(step, "ms")),
            ok && ok->tag == CODE_BOOL && ok->boolean,
            { CODE_NULL, 0, { 0 } },
        };
        if (failure) code_copy(&mine->failure, failure);
    }
    flow_dropped += (long long)flow_number(flow_field(trace, "dropped"));
}

/* What a held program reported: the one whose root came from `host` is this
 * program's own call seen from inside, spliced under the innermost step
 * still open — the emit that made the call, which closes only after this.
 * Anything else it did on its own, and waits in `flow_pending`. Must match
 * `flows.rs`'s `absorb`. */
static void flow_absorb(const CodeValue *traces, const char *program, int called) {
    for (long long i = 0; traces->tag == CODE_ARRAY && i < LEN(traces); i++) {
        const CodeValue *trace = slot_at(ITEMS(traces), i);
        int from_host = strcmp(flow_text(flow_field(flow_field(trace, "root"), "from")), "host") == 0;
        if (from_host && called && flow_running && flow_depth > 0) {
            flow_splice(flow_open[flow_depth - 1], trace, program);
            continue;
        }
        /* A call this program made while it was not recording — the `Trace`
         * handler itself, shipping a trace to a held library — is dropped.
         * Queued, it would come back as a trace, be shipped, and make
         * another, forever. */
        if (from_host) continue;
        /* Stamped: the root, and every step that does not already say. */
        const char *keys[7];
        char *fields = calloc((size_t)(LEN(trace) ? LEN(trace) : 1), CODE_VALUE_SLOT_SIZE);
        if (!fields) code_runtime_error("out of memory");
        for (long long f = 0; f < LEN(trace) && f < 7; f++) {
            const CodeValue *v = slot_at(ITEMS(trace), f);
            keys[f] = KEYS(trace)[f];
            if (strcmp(KEYS(trace)[f], "root") == 0) {
                flow_stamped(slot_at(fields, f), v, program);
            } else if (strcmp(KEYS(trace)[f], "steps") == 0 && v->tag == CODE_ARRAY) {
                char *items = calloc((size_t)(LEN(v) ? LEN(v) : 1), CODE_VALUE_SLOT_SIZE);
                if (!items) code_runtime_error("out of memory");
                for (long long s = 0; s < LEN(v); s++)
                    flow_stamped(slot_at(items, s), slot_at(ITEMS(v), s), program);
                code_array(slot_at(fields, f), items, LEN(v));
                for (long long s = 0; s < LEN(v); s++) code_release(slot_at(items, s));
                free(items);
            } else {
                code_copy(slot_at(fields, f), v);
            }
        }
        CodeValue stamped = {0};
        long long n = LEN(trace) < 7 ? LEN(trace) : 7;
        code_object(&stamped, keys, fields, n);
        for (long long f = 0; f < n; f++) code_release(slot_at(fields, f));
        free(fields);
        flow_pending = grow(flow_pending, &flow_pending_cap, flow_pending_len + 1, sizeof(CodeValue));
        flow_pending[flow_pending_len++] = stamped;
    }
}

/* Asks one held library for what it recorded, copied into this runtime's
 * heap and released in its own. `take` is its `code_module_flows_take`. */
static void flow_collect(void (*take)(CodeValue *), void (*release)(CodeValue *),
                         const char *program, int called) {
    if (!flows_on || !take) return;
    CodeValue theirs = {0};
    take(&theirs);
    CodeValue ours = {0};
    code_native_copy_in(&ours, &theirs);
    release(&theirs);
    if (ours.tag == CODE_ARRAY && LEN(&ours) > 0) flow_absorb(&ours, program, called);
    code_release(&ours);
}

static void flow_deliver(void) {
    long long n = flow_len;
    char *items = calloc((size_t)(n ? n : 1), CODE_VALUE_SLOT_SIZE);
    if (!items) code_runtime_error("out of memory");
    for (long long i = 0; i < n; i++) {
        FlowStep *step = &flow_steps[i];
        const char *keys[9] = {"id", "parent", "target", "class", "at", "ms", "ok", "failure", "program"};
        char fields[9 * CODE_VALUE_SLOT_SIZE] = {0};
        code_number(slot_at(fields, 0), (double)i);
        if (step->parent < 0) code_null(slot_at(fields, 1));
        else code_number(slot_at(fields, 1), (double)step->parent);
        code_str_owned(slot_at(fields, 2), step->target);
        code_str_owned(slot_at(fields, 3), step->class_name);
        code_number(slot_at(fields, 4), flow_round(step->at));
        code_number(slot_at(fields, 5), flow_round(step->ms));
        code_bool(slot_at(fields, 6), step->ok);
        code_copy(slot_at(fields, 7), &step->failure);
        if (step->program) code_str_owned(slot_at(fields, 8), step->program);
        else code_null(slot_at(fields, 8));
        code_object(slot_at(items, i), keys, fields, 9);
        for (int f = 0; f < 9; f++) code_release(slot_at(fields, f));
        code_release(&step->failure);
        free(step->target);
        free(step->class_name);
        free(step->program);
    }
    char root_fields[4 * CODE_VALUE_SLOT_SIZE] = {0};
    const char *root_keys[4] = {"from", "class", "particle", "program"};
    code_str_owned(slot_at(root_fields, 0), flow_from);
    code_str_owned(slot_at(root_fields, 1), flow_class(&flow_particle));
    code_copy(slot_at(root_fields, 2), &flow_particle);
    code_null(slot_at(root_fields, 3));

    const char *keys[7] = {"_class", "root", "started", "ms", "ok", "steps", "dropped"};
    char fields[7 * CODE_VALUE_SLOT_SIZE] = {0};
    code_str(slot_at(fields, 0), "Trace");
    code_object(slot_at(fields, 1), root_keys, root_fields, 4);
    code_number(slot_at(fields, 2), floor(flow_started));
    code_number(slot_at(fields, 3), n ? flow_round(flow_steps[0].ms) : 0.0);
    code_bool(slot_at(fields, 4), n ? flow_steps[0].ok : 1);
    code_array(slot_at(fields, 5), items, n);
    code_number(slot_at(fields, 6), (double)flow_dropped);
    CodeValue trace = {0};
    code_object(&trace, keys, fields, 7);
    for (int f = 0; f < 7; f++) code_release(slot_at(fields, f));
    for (int f = 0; f < 4; f++) code_release(slot_at(root_fields, f));
    for (long long i = 0; i < n; i++) code_release(slot_at(items, i));
    free(items);

    /* Handed over with nothing recording, so the handler's own work is never
     * another trace; what it answers is nobody's business. */
    free(flow_from);
    flow_from = NULL;
    code_release(&flow_particle);
    memset(&flow_particle, 0, sizeof flow_particle);
    flow_running = 0;
    flow_len = flow_depth = flow_dropped = 0;
    flow_hand_over(trace);
    flow_deliver_pending();
}

/* A host that wants this library's steps in its own traces says so, once,
 * right after linking it. Optional, like every hosting export: a host that
 * never asks leaves recording off, and a library built before this existed
 * simply has no such symbol. */
void code_module_flows(void) {
    flows_on = 1;
    flows_hosted = 1;
    code_flow_quiet = flow_quiet_here;
}

/* While the host's `Trace` runs, and what that emitted is heard, this library
 * records nothing either. Optional as well. */
void code_module_flows_quiet(int on) { flow_quiet_here(on); }

/* Every interaction finished since the last call, as an array of `Trace`
 * particles, oldest first. The host calls it right after each call into
 * this library and after each drain of it, so nothing waits here long. */
void code_module_flows_take(CodeValue *out) {
    char *items = calloc(flow_outbox_len ? flow_outbox_len : 1, CODE_VALUE_SLOT_SIZE);
    if (!items) code_runtime_error("out of memory");
    for (size_t i = 0; i < flow_outbox_len; i++) *slot_at(items, (long long)i) = flow_outbox[i];
    memset(out, 0, sizeof *out);
    code_array(out, items, (long long)flow_outbox_len);
    for (size_t i = 0; i < flow_outbox_len; i++) code_release(slot_at(items, (long long)i));
    free(items);
    flow_outbox_len = 0;
}

/* Closes a boundary opened by `code_flow_begin`. A step a failure jumped past
 * (its frame ended before it could close) is closed here too, as not ok —
 * whatever is still open above `id` ended when this did. Closing the root
 * ends the interaction and hands its `Trace` to the program. */
void code_flow_finish(long long id, const CodeValue *answer) {
    if (id < 0 || !flow_running) return;
    double now = flow_mono_ms() - flow_clock;
    while (flow_depth > 0) {
        long long top = flow_open[--flow_depth];
        FlowStep *step = &flow_steps[top];
        step->ms = now - step->at;
        if (top == id) {
            step->ok = strcmp(flow_class(answer), "Exception") != 0;
            if (!step->ok) flow_failure(&step->failure, answer);
            break;
        }
        step->ok = 0;
        if (strcmp(flow_class(answer), "Exception") == 0) flow_failure(&step->failure, answer);
    }
    if (id == 0) flow_deliver();
}
#endif

#ifdef CODE_WASM
/* The browser owns the live call tree across wasm instances. These wrappers
 * are linked only when codegen emits flow calls (a program defining Trace).
 * Only a root crosses with its contents; ordinary steps carry names only. */
extern void code_host_flow_on(void);
extern void code_host_flow_handles(const char *, unsigned int);
extern long long code_host_flow_begin(const char *, unsigned int,
    const char *, unsigned int, const char *, unsigned int,
    const char *, unsigned int);
extern void code_host_flow_finish(long long, int, const char *, unsigned int);
void code_to_text(CodeValue *out, const CodeValue *v);
extern int code_host_flow_quiet(int);
static int flow_quiet_here(int on) { return code_host_flow_quiet(on); }
void code_flow_on(void) {
    code_host_flow_on();
    code_flow_quiet = flow_quiet_here;
}
void code_flow_handles(const char *name) {
    code_host_flow_handles(name, (unsigned int)strlen(name));
}
long long code_flow_begin(const char *target, const CodeValue *particle, const char *from) {
    const CodeValue *c = particle->tag == CODE_OBJECT ? find_field(particle, "_class") : NULL;
    const char *name = c && c->tag == CODE_STR && c->str ? c->str : "";
    CodeValue text = {0};
    if (from) code_to_text(&text, particle);
    long long id = code_host_flow_begin(target, (unsigned int)strlen(target),
        name, (unsigned int)strlen(name), from, from ? (unsigned int)strlen(from) : 0,
        text.str, text.tag == CODE_STR ? (unsigned int)strlen(text.str) : 0);
    code_release(&text);
    return id;
}
long long code_flow_begin_push(const char *from, const CodeValue *particle) {
    return code_flow_begin("this", particle, from);
}
void code_flow_finish(long long id, const CodeValue *answer) {
    const CodeValue *c = answer->tag == CODE_OBJECT ? find_field(answer, "_class") : NULL;
    int ok = !(c && c->tag == CODE_STR && c->str && strcmp(c->str, "Exception") == 0);
    CodeValue failure = {0}, text = {0};
    if (!ok && id >= 0) {
        flow_failure(&failure, answer);
        code_to_text(&text, &failure);
    }
    code_host_flow_finish(id, ok, text.str,
        text.tag == CODE_STR ? (unsigned int)strlen(text.str) : 0);
    code_release(&text);
    code_release(&failure);
}
#endif

/* ---- Events — a whole particle, built where the event happens ------------
 *
 * What a browser needs and a socket does not: the page fires back. While it
 * is drawing, the program says what an event should *mean* — a click on this
 * button is a `Remove { id = 7 }`, a keystroke in this box is a `Typed`. When
 * it happens the host sends that back, with whatever it learned in the
 * meantime, and the program's own handlers answer it. Nothing is kept
 * between the drawing and the firing: there is no table of live listeners to
 * grow, go stale, or be swept.
 *
 * It arrives as JSON, because the host is a page and that is the page's own
 * way of writing a value down. A whole particle, not a class and one string:
 * an event is an event *about* something, and `Remove { id = 7, confirmed =
 * true }` is what the program wants to receive, not two fields it has to
 * reassemble.
 *
 * The text is read out of a buffer of ours, and the host is told how much
 * room it has, so that nothing here ever trusts an address or a length that
 * came from outside: the read stays inside this program's own array, bounded
 * by a capacity this program set.
 *
 * That is containment, not protection, and the difference is worth being
 * exact about. A page and the module it loaded share one linear memory, and
 * the page can read and write all of it whenever it likes — there is no
 * boundary between them and there cannot be one. What this buys is that an
 * honest host's mistake stops here instead of becoming a corrupt value the
 * program then works with. Whatever protects a program from the page it runs
 * in lives somewhere else entirely: on the other side of the network, where
 * the two really are separate.
 *
 * One buffer, refilled per event, because events are handled one at a time —
 * `code_event_fire` has returned before the next can be sent.
 *
 * It grows to what an event needs and never shrinks. A fixed 64 KB was
 * enough for a click and not for a recording: a page that wrote more than
 * fit was cut off mid-JSON, the reader refused it, and the program heard
 * nothing — a microphone's answer lost on the doorstep, with nothing to say
 * so. So a host asks for the room first (`code_event_text_reserve`), and the
 * buffer may move when it grows, which is why the host takes the pointer
 * back from that call each time rather than holding one.
 *
 * Not the inbound queue (`code_module_set_inbound`), on purpose. That is for
 * a module speaking on its own initiative into a program that is running a
 * loop. This is the host calling *in*, already inside a call. */

#define CODE_EVENT_MIN 65536
static char *code_event_buf = NULL;
static long long code_event_cap = 0;

/* Room for `n` bytes, and the buffer's address — which may have changed.
 * A host that cannot get the room it asked for is told through the
 * capacity, which is why it reads that after reserving. */
char *code_event_text_reserve(long long n) {
    if (n < CODE_EVENT_MIN) {
        n = CODE_EVENT_MIN;
    }
    if (n > code_event_cap) {
        char *grown = realloc(code_event_buf, (size_t)n + 1);
        if (grown) {
            code_event_buf = grown;
            code_event_cap = n;
        }
    }
    return code_event_buf;
}

char *code_event_text(void) { return code_event_text_reserve(0); }

long long code_event_text_capacity(void) {
    code_event_text_reserve(0);
    return code_event_cap;
}

/* ---- A JSON reader, for that one job -------------------------------------
 *
 * Small on purpose, and strict: JSON's grammar and nothing more — no comments,
 * no trailing commas, no NaN, no leading zeros, no raw control characters in
 * a string, nothing after the value. What it does not understand it refuses,
 * and a refused event is one the program never hears about — better than a
 * particle assembled out of a guess. The `json` module's `Parse` is this
 * reader too (`code_json_parse`), on a machine and in a page alike.
 *
 * Nesting deeper than CODE_JSON_DEPTH is refused rather than followed: the
 * reader recurses, and a document of ten thousand `[` would otherwise run the
 * stack out — in a page, ending the program. A text holding `\u0000` is refused
 * too, since a text here ends at its first zero byte; half a surrogate pair
 * reads as U+FFFD, the character for one that cannot be spelled.
 *
 * Numbers go through the same `number_parse` the language itself uses — which
 * on a freestanding build is a question asked of the host — so a number
 * spelled by a page and one spelled by the language agree. */

static double number_parse(const char *text, size_t len);

#define CODE_JSON_DEPTH 512

typedef struct {
    const char *at;
    const char *end;
    int failed;
    int depth;
    /* What a whole number no Number holds is: one of the three below. */
    int wide;
    const char *refused; /* where the one refused starts */
} JsonReader;

enum {
    WIDE_ROUNDED, /* the nearest Number: events and answers, all Numbers once */
    WIDE_REFUSED,
    WIDE_TEXT, /* a text of its digits */
};

static int json_value(JsonReader *r, CodeValue *out);
static long long json_parse(const char *text, long long len, CodeValue *out, int wide);

static void json_space(JsonReader *r) {
    while (r->at < r->end && (*r->at == ' ' || *r->at == '\t' || *r->at == '\n' || *r->at == '\r')) {
        r->at++;
    }
}

static int json_char(JsonReader *r, char c) {
    json_space(r);
    if (r->at < r->end && *r->at == c) {
        r->at++;
        return 1;
    }
    return 0;
}

/* Writes one code point out as UTF-8. The only place this reader builds
 * bytes the input did not already contain — `\uXXXX` is how JSON spells
 * anything above ASCII, and a page will produce it for a name with an accent
 * in it. */
static void json_utf8(char **w, unsigned int cp) {
    if (cp < 0x80) {
        *(*w)++ = (char)cp;
    } else if (cp < 0x800) {
        *(*w)++ = (char)(0xC0 | (cp >> 6));
        *(*w)++ = (char)(0x80 | (cp & 0x3F));
    } else {
        *(*w)++ = (char)(0xE0 | (cp >> 12));
        *(*w)++ = (char)(0x80 | ((cp >> 6) & 0x3F));
        *(*w)++ = (char)(0x80 | (cp & 0x3F));
    }
}

static unsigned int json_hex4(JsonReader *r) {
    unsigned int n = 0;
    for (int i = 0; i < 4; i++) {
        if (r->at >= r->end) {
            r->failed = 1;
            return 0;
        }
        char c = *r->at++;
        n <<= 4;
        if (c >= '0' && c <= '9') {
            n |= (unsigned int)(c - '0');
        } else if (c >= 'a' && c <= 'f') {
            n |= (unsigned int)(c - 'a' + 10);
        } else if (c >= 'A' && c <= 'F') {
            n |= (unsigned int)(c - 'A' + 10);
        } else {
            r->failed = 1;
            return 0;
        }
    }
    return n;
}

/* Reads a string into freshly allocated bytes. The caller owns them and
 * frees them; every escape shrinks the text or leaves it the same length, so
 * the input's own length is always enough room. */
static char *json_string(JsonReader *r) {
    if (!json_char(r, '"')) {
        r->failed = 1;
        return NULL;
    }
    char *text = malloc((size_t)(r->end - r->at) + 1);
    if (!text) {
        r->failed = 1;
        return NULL;
    }
    char *w = text;
    while (r->at < r->end) {
        char c = *r->at++;
        if (c == '"') {
            *w = 0;
            return text;
        }
        if ((unsigned char)c < 0x20) {
            break;
        }
        if (c != '\\') {
            *w++ = c;
            continue;
        }
        if (r->at >= r->end) {
            break;
        }
        char esc = *r->at++;
        switch (esc) {
        case '"': *w++ = '"'; break;
        case '\\': *w++ = '\\'; break;
        case '/': *w++ = '/'; break;
        case 'b': *w++ = '\b'; break;
        case 'f': *w++ = '\f'; break;
        case 'n': *w++ = '\n'; break;
        case 'r': *w++ = '\r'; break;
        case 't': *w++ = '\t'; break;
        case 'u': {
            unsigned int cp = json_hex4(r);
            if (r->failed) {
                free(text);
                return NULL;
            }
            /* A surrogate pair is two escapes for one character; anything
             * else that looks like half a pair is passed through as itself
             * rather than refused, since it is text either way. */
            if (cp >= 0xD800 && cp <= 0xDBFF && r->end - r->at >= 6 && r->at[0] == '\\' &&
                r->at[1] == 'u') {
                const char *save = r->at;
                r->at += 2;
                unsigned int low = json_hex4(r);
                if (!r->failed && low >= 0xDC00 && low <= 0xDFFF) {
                    cp = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
                    *w++ = (char)(0xF0 | (cp >> 18));
                    *w++ = (char)(0x80 | ((cp >> 12) & 0x3F));
                    *w++ = (char)(0x80 | ((cp >> 6) & 0x3F));
                    *w++ = (char)(0x80 | (cp & 0x3F));
                    break;
                }
                r->failed = 0;
                r->at = save;
            }
            if (cp == 0) {
                free(text);
                r->failed = 1;
                return NULL;
            }
            json_utf8(&w, cp >= 0xD800 && cp <= 0xDFFF ? 0xFFFD : cp);
            break;
        }
        default:
            free(text);
            r->failed = 1;
            return NULL;
        }
    }
    free(text);
    r->failed = 1;
    return NULL;
}

/* Compared byte by byte rather than with `memcmp`, which the freestanding
 * build does not have — and for three words of four or five letters, a loop
 * is the whole of it. */
static int json_literal(JsonReader *r, const char *word) {
    size_t n = strlen(word);
    if ((size_t)(r->end - r->at) < n) {
        return 0;
    }
    for (size_t i = 0; i < n; i++) {
        if (r->at[i] != word[i]) {
            return 0;
        }
    }
    r->at += n;
    return 1;
}

/* An array or an object, both of which are a list of values with the same
 * bookkeeping — grown by doubling, released as one on failure. */
typedef struct {
    void *values;
    const char **keys;
    long long len;
    long long cap;
} JsonList;

static int json_list_room(JsonList *list, int with_keys) {
    if (list->len < list->cap) {
        return 1;
    }
    long long cap = list->cap ? list->cap * 2 : 8;
    void *values = realloc(list->values, (size_t)cap * CODE_VALUE_SLOT_SIZE);
    if (!values) {
        return 0;
    }
    list->values = values;
    memset((char *)list->values + (size_t)list->len * CODE_VALUE_SLOT_SIZE, 0,
           (size_t)(cap - list->len) * CODE_VALUE_SLOT_SIZE);
    if (with_keys) {
        const char **keys = realloc(list->keys, (size_t)cap * sizeof(const char *));
        if (!keys) {
            return 0;
        }
        list->keys = keys;
    }
    list->cap = cap;
    return 1;
}

static void json_list_free(JsonList *list, int with_keys) {
    for (long long i = 0; i < list->len; i++) {
        code_release(slot_at(list->values, i));
        if (with_keys) {
            free((void *)list->keys[i]);
        }
    }
    free(list->values);
    free(list->keys);
}

static int json_array(JsonReader *r, CodeValue *out) {
    JsonList list = {0};
    if (json_char(r, ']')) {
        code_array(out, NULL, 0);
        return 1;
    }
    for (;;) {
        if (!json_list_room(&list, 0)) {
            r->failed = 1;
            break;
        }
        if (!json_value(r, slot_at(list.values, list.len))) {
            break;
        }
        list.len++;
        if (json_char(r, ',')) {
            continue;
        }
        if (json_char(r, ']')) {
            code_array(out, list.values, list.len);
            json_list_free(&list, 0);
            return 1;
        }
        r->failed = 1;
        break;
    }
    json_list_free(&list, 0);
    return 0;
}

static int json_object(JsonReader *r, CodeValue *out) {
    JsonList list = {0};
    if (json_char(r, '}')) {
        code_object(out, NULL, NULL, 0);
        return 1;
    }
    for (;;) {
        if (!json_list_room(&list, 1)) {
            r->failed = 1;
            break;
        }
        json_space(r);
        char *key = json_string(r);
        if (!key) {
            break;
        }
        list.keys[list.len] = key;
        if (!json_char(r, ':') || !json_value(r, slot_at(list.values, list.len))) {
            free(key);
            r->failed = 1;
            break;
        }
        list.len++;
        if (json_char(r, ',')) {
            continue;
        }
        if (json_char(r, '}')) {
            code_object(out, list.keys, list.values, list.len);
            json_list_free(&list, 1);
            return 1;
        }
        r->failed = 1;
        break;
    }
    json_list_free(&list, 1);
    return 0;
}

static int json_value(JsonReader *r, CodeValue *out) {
    json_space(r);
    if (r->at >= r->end) {
        r->failed = 1;
        return 0;
    }
    char c = *r->at;
    if (c == '{' || c == '[') {
        if (r->depth >= CODE_JSON_DEPTH) {
            r->failed = 1;
            return 0;
        }
        r->at++;
        r->depth++;
        int read = c == '{' ? json_object(r, out) : json_array(r, out);
        r->depth--;
        return read;
    }
    if (c == '"') {
        char *text = json_string(r);
        if (!text) {
            return 0;
        }
        code_str_owned(out, text);
        free(text);
        return 1;
    }
    if (json_literal(r, "true")) {
        code_bool(out, 1);
        return 1;
    }
    if (json_literal(r, "false")) {
        code_bool(out, 0);
        return 1;
    }
    if (json_literal(r, "null")) {
        code_null(out);
        return 1;
    }
    if (c == '-' || (c >= '0' && c <= '9')) {
        /* The extent is found here rather than left to the parser, which is
         * handed a length: the buffer is not a C string past `end`, and a
         * number is the one value whose end is not marked by a character of
         * its own. */
        const char *start = r->at;
        int whole = 1;
        if (*r->at == '-') {
            r->at++;
        }
        const char *digits = r->at;
        /* JSON's own number grammar: an integer part with no leading zero,
         * then a fraction and an exponent each with at least one digit. */
        if (r->at < r->end && *r->at == '0') {
            r->at++;
        } else if (r->at < r->end && *r->at >= '1' && *r->at <= '9') {
            while (r->at < r->end && *r->at >= '0' && *r->at <= '9') {
                r->at++;
            }
        } else {
            r->failed = 1;
            return 0;
        }
        if (r->at < r->end && *r->at == '.') {
            r->at++;
            whole = 0;
            if (r->at >= r->end || *r->at < '0' || *r->at > '9') {
                r->failed = 1;
                return 0;
            }
            while (r->at < r->end && *r->at >= '0' && *r->at <= '9') {
                r->at++;
            }
        }
        if (r->at < r->end && (*r->at == 'e' || *r->at == 'E')) {
            r->at++;
            whole = 0;
            if (r->at < r->end && (*r->at == '+' || *r->at == '-')) {
                r->at++;
            }
            if (r->at >= r->end || *r->at < '0' || *r->at > '9') {
                r->failed = 1;
                return 0;
            }
            while (r->at < r->end && *r->at >= '0' && *r->at <= '9') {
                r->at++;
            }
        }
        double number = number_parse(start, (size_t)(r->at - start));
        if (whole && r->wide != WIDE_ROUNDED
            && !code_number_kept(digits, (long long)(r->at - digits), number)) {
            if (r->wide == WIDE_TEXT) {
                str_owned_n(out, start, (size_t)(r->at - start));
                return 1;
            }
            r->refused = start;
            r->failed = 1;
            return 0;
        }
        if (!__builtin_isfinite(number)) {
            /* `1e999`: grammatical, but no Number holds it, and an infinity
             * is not a value JSON has. Refused rather than turned into one. */
            r->failed = 1;
            return 0;
        }
        code_number(out, number);
        return 1;
    }
    r->failed = 1;
    return 0;
}

int code_is_particle(const CodeValue *a, const char *name);

/* Reads the buffer into a particle, or answers zero.
 *
 * Refused rather than guessed at, on every path where the answer is not
 * clear: text that is not JSON, JSON that is not an object, an object with no
 * `_class` string. A refused event is one the program never hears about,
 * which is what the program would want — a handler is written for a particle,
 * and half of one is not it. */
static int code_event_read(long long len, CodeValue *out) {
    if (!code_program_dispatch) {
        return 0;
    }
    if (len <= 0) {
        return 0;
    }
    if (!code_event_buf) {
        return 0;
    }
    if (len > code_event_cap) {
        len = code_event_cap;
    }
    code_event_buf[len] = 0;

    JsonReader reader = {code_event_buf, code_event_buf + len, 0, 0, WIDE_ROUNDED, NULL};
    CodeValue particle = {0};
    if (!json_value(&reader, &particle) || reader.failed) {
        code_release(&particle);
        return 0;
    }
    if (particle.tag != CODE_OBJECT) {
        code_release(&particle);
        return 0;
    }
    for (long long i = 0; i < LEN(&particle); i++) {
        if (strcmp(KEYS(&particle)[i], "_class") == 0 &&
            slot_at(ITEMS(&particle), i)->tag == CODE_STR) {
            *out = particle;
            return 1;
        }
    }
    code_release(&particle);
    return 0;
}

/* `v` over the buffer as JSON, and its length: zero when there is no room.
 * It may be larger than what came in, so it is written once and the room made
 * for it, instead of silently dropping it. */
/* See "Events: `emit`" below. */
static long long emitted_busy;
long long code_emitted_round(void);

static long long code_event_write(const CodeValue *v) {
    CodeValue text = {0};
    code_json_text(&text, v, 0);
    long long written = text.tag == CODE_STR && text.str ? (long long)strlen(text.str) : 0;
    if (written > 0) {
        code_event_text_reserve(written);
        if (written <= code_event_cap) memcpy(code_event_buf, text.str, (size_t)written);
        else written = 0;
    }
    code_release(&text);
    return written > 0 ? written : 0;
}

/* "This happened." The buffer holds the particle as JSON; `len` says how much
 * of it the host wrote.
 *
 * The answer a handler returns is released rather than given back: an event
 * is told, not asked. `code_event_ask` is the other one. A failure is the
 * program's to take (`code_nobody_took`), and written over the buffer too,
 * its length returned, for a host that records what happens. */
static int code_hearing;
long long code_event_fire_to(long long len, int file);

long long code_event_fire(long long len) { return code_event_fire_to(len, -1); }

/* The same, for the file that had asked the module that tells it. */
long long code_event_fire_to(long long len, int file) {
    CodeValue particle = {0};
    if (!code_event_read(len, &particle)) {
        return 0;
    }
    code_hearing = file;
    CodeValue answer = {0};
    emitted_busy++;
    code_program_hear(&answer, &particle);
    emitted_busy--;
    code_nobody_took(&particle, &answer, 0);
    long long failed = is_failure(&answer) ? code_event_write(&answer) : 0;
    code_release(&answer);
    code_release(&particle);
    while (code_emitted_round()) {
    }
    return failed;
}

/* "What should I do about this?" The same particle in, and the handler's own
 * answer back — written over the buffer as JSON, with its length returned.
 * Zero when nothing answered, or when the answer did not fit.
 *
 * The difference from `code_event_fire` is the whole of it, and it is a
 * difference in kind rather than in degree. An event is told: a click has
 * happened whether or not the program has an opinion, and a handler that
 * returns something has simply finished. A question cannot proceed without
 * the answer — the caller is waiting inside its own call, and what it does
 * next depends on what comes back.
 *
 * That is what lets a page put a program in the middle of something. A shell
 * hosting another application can be *asked* whether the guest may draw
 * there, or store that, and answer in the language rather than in the page.
 *
 * The particle is owned before dispatch, and the answer is written only
 * after dispatch returns. A synchronous guest/host callback may therefore
 * reuse or grow the buffer while this call is running. The JavaScript host
 * must reread its address after the call, never keep the incoming pointer. */

long long code_event_ask(long long len) {
    CodeValue particle = {0};
    if (!code_event_read(len, &particle)) {
        return 0;
    }
    CodeValue answer = {0};
    emitted_busy++;
    code_program_dispatch(&answer, &particle);
    emitted_busy--;
    while (code_emitted_round()) {
    }
    /* After them: what they do may use the buffer. */
    long long written = code_event_write(&answer);
    code_release(&answer);
    code_release(&particle);
    return written;
}

/* ---- JSON, for a module with a world on the other side of a wire ---------
 *
 * A module speaks particles — that is the whole of its contract with the
 * language, in both directions. But a module whose world is a page, or a
 * socket, has to put a particle into bytes and read one back out, and every
 * module doing that for itself is the same code five times, each with its own
 * ideas about what a fraction looks like.
 *
 * So the runtime does it. `code_json_write` is the JSON writer the page's
 * wire uses (`code_json_text`); `code_json_read` is the reader the event path
 * already needed. Both were here, neither was reachable.
 *
 * A module that never leaves the machine has no use for either — `mongodb`
 * and `jwt` speak to libraries, not to bytes. */

/* Writes `v` as JSON into `out`, and answers how many bytes that took, or a
 * negative number when it would not fit. `cap` includes room for the
 * terminating zero this writes. The same bytes as `code_json_text` — `to
 * text` once, until a text was found to need quoting at the top and every
 * control character escaped before a page's `JSON.parse` would take it. */
long long code_json_write(const CodeValue *v, char *out, long long cap) {
    if (!out || cap <= 0) {
        return -1;
    }
    CodeValue text = {0};
    code_json_text(&text, v, 0);
    if (text.tag != CODE_STR || !text.str) {
        code_release(&text);
        return -1;
    }
    long long len = (long long)strlen(text.str);
    if (len >= cap) {
        code_release(&text);
        return -1;
    }
    memcpy(out, text.str, (size_t)len + 1);
    code_release(&text);
    return len;
}

/* ---- The two buffers a browser module asks its page through -------------
 *
 * A browser module is `no_std` and brings no allocator, so its half used to
 * carry two fixed arrays of its own — and a `Send` with a recording inside
 * was bigger than either, and answered null without a word. The runtime has
 * an allocator, so it keeps the buffers now and grows them: the module asks
 * for the question to be written (`code_web_asked_write`), the page asks
 * for room to write the answer (`code_web_answer_reserve`), and neither
 * ever shrinks. One question at a time, as before — a half answers before
 * the next call can start. */

static char *code_web_grow(char **buf, long long *cap, long long n) {
    if (n < CODE_EVENT_MIN) {
        n = CODE_EVENT_MIN;
    }
    if (n > *cap) {
        char *grown = realloc(*buf, (size_t)n + 1);
        if (grown) {
            *buf = grown;
            *cap = n;
        }
    }
    return *buf;
}

static char *code_web_asked_buf = NULL;
static long long code_web_asked_cap = 0;
static char *code_web_answer_buf = NULL;
static long long code_web_answer_cap = 0;

/* ---- The question in binary ----------------------------------
 *
 * A program that draws sends its page ~76 KB of JSON a frame, mostly numbers:
 * each written out as text here, the text decoded and parsed there. Writing
 * the same value as bytes skips both. The page turns it on by calling
 * `code_web_wire(1)` once it can read it. A page that never calls it (one
 * older than this, hosting a newer program) keeps getting JSON.
 *
 * The page must read exactly what `JSON.parse` would have made of the JSON.
 * So anything that JSON could not carry goes as JSON, and the page fails on
 * it the same way: a number that is not finite (written `NaN`, `inf`), a
 * control character other than a newline or a tab (written raw), a question
 * that is not an object.
 *
 * Little-endian, after a first byte of 1 (JSON never starts with it):
 *   0 number: 8 bytes        1 text: u32 length, its UTF-8 bytes
 *   2 false  3 true  4 null  5 list: u32 count, the values
 *   6 object: u32 count, then each key (u32 length, bytes) and its value
 *   7 list of numbers only: u32 count, one byte n, n bytes of padding so the
 *     numbers sit on 8 bytes in the buffer, then the numbers, 8 bytes each */

static int code_web_wire_binary = 0;

/* Asked by the page: may questions come as binary of `version`? Answers 1
 * when they will from now on. */
int code_web_wire(int version) {
    code_web_wire_binary = version == 1;
    return code_web_wire_binary;
}

typedef struct {
    const CodeValue *value;
    const char *key;
} WireStep;

static WireStep *wire_steps = NULL;
static size_t wire_steps_cap = 0;

/* Room for `n` more bytes at `at`; 0 when there is none. Doubling, since
 * the question is written a few bytes at a time. */
static int wire_room(long long at, long long n) {
    long long need = at + n;
    if (need <= code_web_asked_cap && code_web_asked_buf) return 1;
    long long ask = need < 2 * code_web_asked_cap ? 2 * code_web_asked_cap : need;
    char *buf = code_web_grow(&code_web_asked_buf, &code_web_asked_cap, ask);
    return buf && need <= code_web_asked_cap;
}

static int wire_bytes(long long *at, const void *bytes, long long n) {
    if (!wire_room(*at, n)) return 0;
    memcpy(code_web_asked_buf + *at, bytes, (size_t)n);
    *at += n;
    return 1;
}

static int wire_u32(long long *at, long long n) {
    unsigned char b[4] = {(unsigned char)n, (unsigned char)(n >> 8), (unsigned char)(n >> 16),
                          (unsigned char)(n >> 24)};
    return n >= 0 && n <= 0xffffffffLL && wire_bytes(at, b, 4);
}

static int wire_number(long long *at, double d) {
    d += 0.0; /* a zero has no sign, as in JSON */
    /* `d != d` and the bounds: NaN and the infinities, which JSON cannot
     * carry. Native and wasm are both little-endian. */
    if (d != d || d > 1.7976931348623157e308 || d < -1.7976931348623157e308) return 0;
    return wire_bytes(at, &d, 8);
}

/* A text the binary wire carries: no control character but a newline and a
 * tab. Any other goes as JSON instead, which escapes it. */
static int wire_text(long long *at, const char *s) {
    size_t n = strlen(s);
    for (size_t i = 0; i < n; i++) {
        unsigned char c = (unsigned char)s[i];
        if (c < 0x20 && c != '\n' && c != '\t') return 0;
    }
    return wire_u32(at, (long long)n) && wire_bytes(at, s, (long long)n);
}

/* `v` as binary into the question buffer; its length, or 0 when it has to go
 * as JSON instead. */
static long long wire_write(const CodeValue *v) {
    if (v->tag != CODE_OBJECT) return 0;
    long long at = 0;
    unsigned char one = 1;
    if (!wire_bytes(&at, &one, 1)) return 0;
    size_t len = 0;
    wire_steps = grow(wire_steps, &wire_steps_cap, 1, sizeof(WireStep));
    wire_steps[len++] = (WireStep){v, NULL};
    while (len > 0) {
        WireStep step = wire_steps[--len];
        if (step.key && !wire_text(&at, step.key)) return 0;
        const CodeValue *current = step.value;
        unsigned char tag;
        switch (current->tag) {
        case CODE_NUMBER:
            tag = 0;
            if (!wire_bytes(&at, &tag, 1) || !wire_number(&at, current->number)) return 0;
            break;
        case CODE_STR:
            tag = 1;
            if (!wire_bytes(&at, &tag, 1) || !wire_text(&at, current->str ? current->str : "")) return 0;
            break;
        case CODE_BOOL:
            tag = current->boolean ? 3 : 2;
            if (!wire_bytes(&at, &tag, 1)) return 0;
            break;
        case CODE_NULL:
            tag = 4;
            if (!wire_bytes(&at, &tag, 1)) return 0;
            break;
        case CODE_ARRAY: {
            long long n = LEN(current);
            int numbers = n > 0;
            for (long long i = 0; numbers && i < n; i++) {
                numbers = slot_at(ITEMS(current), i)->tag == CODE_NUMBER;
            }
            if (numbers) {
                tag = 7;
                if (!wire_bytes(&at, &tag, 1) || !wire_u32(&at, n) || !wire_room(at, 1)) return 0;
                /* The padding is counted from the buffer's own address: the
                 * page views the numbers in place when they are aligned. */
                unsigned char pad =
                    (unsigned char)((8 - (((uintptr_t)code_web_asked_buf + (uintptr_t)at + 1) & 7)) & 7);
                unsigned char zeros[8] = {0};
                if (!wire_bytes(&at, &pad, 1) || !wire_bytes(&at, zeros, pad)) return 0;
                for (long long i = 0; i < n; i++) {
                    if (!wire_number(&at, slot_at(ITEMS(current), i)->number)) return 0;
                }
                break;
            }
            tag = 5;
            if (!wire_bytes(&at, &tag, 1) || !wire_u32(&at, n)) return 0;
            wire_steps = grow(wire_steps, &wire_steps_cap, len + (size_t)n, sizeof(WireStep));
            for (long long i = n - 1; i >= 0; i--) {
                wire_steps[len++] = (WireStep){slot_at(ITEMS(current), i), NULL};
            }
            break;
        }
        case CODE_OBJECT: {
            long long n = LEN(current);
            tag = 6;
            if (!wire_bytes(&at, &tag, 1) || !wire_u32(&at, n)) return 0;
            wire_steps = grow(wire_steps, &wire_steps_cap, len + (size_t)n, sizeof(WireStep));
            for (long long i = n - 1; i >= 0; i--) {
                wire_steps[len++] = (WireStep){slot_at(ITEMS(current), i), KEYS(current)[i]};
            }
            break;
        }
        default:
            return 0;
        }
    }
    return at;
}

/* Writes `v` into the question buffer and answers its length, or a negative
 * number when it could not: as binary when the page reads it and the value
 * allows (`wire_write`), as JSON otherwise. */
long long code_web_asked_write(const CodeValue *v) {
    if (code_web_wire_binary) {
        long long written = wire_write(v);
        if (written > 0) return written;
    }
    CodeValue text = {0};
    code_json_text(&text, v, 0);
    if (text.tag != CODE_STR || !text.str) {
        code_release(&text);
        return -1;
    }
    long long len = (long long)strlen(text.str);
    char *buf = code_web_grow(&code_web_asked_buf, &code_web_asked_cap, len);
    if (!buf || len > code_web_asked_cap) {
        code_release(&text);
        return -1;
    }
    memcpy(buf, text.str, (size_t)len + 1);
    code_release(&text);
    return len;
}

char *code_web_asked_text(void) { return code_web_asked_buf; }

/* Room for an answer of `n` bytes, and where to write it — which may have
 * moved. The page reads `code_web_answer_capacity` after, in case the room
 * could not be had. */
char *code_web_answer_reserve(long long n) {
    return code_web_grow(&code_web_answer_buf, &code_web_answer_cap, n);
}

long long code_web_answer_capacity(void) {
    code_web_grow(&code_web_answer_buf, &code_web_answer_cap, 0);
    return code_web_answer_cap;
}

char *code_web_answer_text(void) { return code_web_answer_buf; }

/* Reads `len` bytes of JSON into `out`: -1 when they were one JSON value,
 * otherwise the offset where reading stopped — and then `out` is untouched,
 * because half a value is worse than none. `code_json_read` is the same
 * answered as non-zero or zero.
 *
 * JSON's grammar and nothing more (see the reader above). Numbers go through
 * the same reader the language uses, so one spelled by a page and one spelled
 * here agree. */
long long code_json_parse(const char *text, long long len, CodeValue *out) {
    return json_parse(text, len, out, WIDE_ROUNDED);
}

/* The same for text from anywhere, where a whole number no Number holds
 * (`code_number_kept`) is an identifier about to become another one: a text
 * of its digits when `as_text`, otherwise refused, answering -2 less the
 * offset where it starts. */
long long code_json_parse_whole(const char *text, long long len, CodeValue *out, int as_text) {
    return json_parse(text, len, out, as_text ? WIDE_TEXT : WIDE_REFUSED);
}

static long long json_parse(const char *text, long long len, CodeValue *out, int wide) {
    if (!text || len < 0 || !out) {
        return 0;
    }
    JsonReader reader = {text, text + len, 0, 0, wide, NULL};
    CodeValue value = {0};
    int read = json_value(&reader, &value) && !reader.failed;
    if (read) {
        json_space(&reader);
        read = reader.at == reader.end;
    }
    if (!read) {
        code_release(&value);
        if (reader.refused) {
            return -2 - (long long)(reader.refused - text);
        }
        return (long long)(reader.at - text);
    }
    code_release(out);
    *out = value;
    return -1;
}

int code_json_read(const char *text, long long len, CodeValue *out) {
    return len > 0 && code_json_parse(text, len, out) < 0;
}

#ifdef CODE_WASM
/* Memory for a browser module's own work: the runtime's allocator, under
 * names a module can link to (`malloc` here is the shim's and static). A
 * Rust module built on `code-native` makes these its global allocator, so
 * one heap serves the runtime and every module linked into the page, and a
 * module's text or list is built in that heap before it becomes a value.
 * Running out of memory ends the program here as it does for the runtime's
 * own values (`code_wasm_big_alloc`). */
void *code_wasm_alloc(long long bytes) {
    return malloc(bytes < 0 ? 0 : (size_t)bytes);
}

void code_wasm_free(void *ptr) {
    free(ptr);
}

void *code_wasm_realloc(void *ptr, long long bytes) {
    return realloc(ptr, bytes < 0 ? 0 : (size_t)bytes);
}
#endif

/* The module's *name*, from whatever path the guest was compiled with.
 *
 * A host's handler wants to say `if name = "net_server"`. What arrives is a
 * path, and which path depends on how the guest was built: a bare
 * `net_server.so` in one, a resolved
 * `.code/modules/net_server/1.5.1/net_server-linux-x86_64.so` in another,
 * because the module resolver rewrites the tidy spelling into the real
 * release asset before the guest is compiled. A handler matching on any of
 * that would be matching on someone else's deployment.
 *
 * So: last path segment, drop `.so`, stop at the first `-`. That last step
 * has a premise worth stating — module names never contain a hyphen (they
 * use `_`: `net_server`, `json_store`, `blob_storage`), while the release
 * asset convention appends `-<os>-<arch>`. So a hyphen is always the start
 * of the platform suffix and never part of the name. If that convention
 * changes, this is where it breaks. */
static void module_stem(const char *ref, char *out, size_t outlen) {
    const char *start = ref;
    for (const char *c = ref; *c; c++) {
#if defined(_WIN32) && !defined(CODE_WASM)
        if (*c == '/' || *c == '\\') start = c + 1; /* Windows writes either */
#else
        if (*c == '/') start = c + 1;
#endif
    }
    size_t n = strlen(start);
    if (n > 3 && strcmp(start + n - 3, ".so") == 0) n -= 3;
    for (size_t i = 0; i < n; i++) {
        if (start[i] == '-') {
            n = i;
            break;
        }
    }
    if (n >= outlen) n = outlen - 1;
    memcpy(out, start, n);
    out[n] = '\0';
}

static void ask_program(CodeValue *out, const char *class_name, const char *app, const char *name,
                        const CodeValue *extra) {
    code_null(out);
    if (!code_program_dispatch) return;
    const char *keys[4] = {"_class", "app", "name", "particle"};
    _Alignas(8) char slots[4 * CODE_VALUE_SLOT_SIZE] = {0};
    code_str(slot_at(slots, 0), class_name);
    code_str_owned(slot_at(slots, 1), app);
    code_str_owned(slot_at(slots, 2), name);
    long long len = 3;
    if (extra) {
        /* `code_native_copy_in`, not `code_copy`. `extra` is the particle a
         * *guest* sent, built by the guest's own copy of this runtime with
         * its own refcounts — retaining it here would count it in the host's
         * bookkeeping and free it in the guest's. Values never cross this
         * boundary by shared ownership. */
        code_native_copy_in(slot_at(slots, 3), extra);
        len = 4;
    }
    CodeValue particle = {0};
    code_object(&particle, keys, slots, len);
    for (long long i = 0; i < len; i++) code_release(slot_at(slots, i));
    code_program_dispatch(out, &particle);
    code_release(&particle);
}

static int is_class(const CodeValue *v, const char *class_name) {
    if (v->tag != CODE_OBJECT) return 0;
    const CodeValue *cls = find_field(v, "_class");
    return cls && cls->tag == CODE_STR && cls->str && strcmp(cls->str, class_name) == 0;
}

/* What a guest's `send ... to <module>` becomes: an `Module` particle
 * asked of the host's own handlers, on the host's thread, as an ordinary
 * nested handler call.
 *
 * Nested rather than queued, and that is the whole reason it works. A queue
 * is drained between the program's statements, and this call happens *during*
 * one — the host is inside the emit that reached the guest in the first
 * place. `code_abi.h` item 8 describes that trap from the other side. The
 * existing re-entry guard still applies, so a host whose answer loops back
 * into the same guest gets an `Exception` rather than a hang. */
static void hosted_dispatch(void *ctx, CodeValue *out, const CodeValue *particle) {
    long long row = handle_row(ctx);
    if (row < 0 || row >= hosted_module_count || !hosted_modules[row].name) {
        code_make_exception(out, "host", "this module's application has been stopped", NULL);
        return;
    }
    HostedModule *o = &hosted_modules[row];
    if (!o->offered) {
        char msg[256];
        snprintf(msg, sizeof msg, "module '%s' is not offered by the host", o->name);
        code_make_exception(out, "host", msg, NULL);
        return;
    }
    const char *app = hosted_guests[o->guest].app;
    ask_program(out, "Module", app ? app : "", o->name, particle);
}

static void hosted_release(void *ctx, CodeValue *v) {
    (void)ctx;
    code_release(v);
}

/* A guest is asking for a module. The program decides. */
static int hosted_resolve(void *host_ctx, const char *ref, CodeHostModule *out) {
    long long guest = handle_row(host_ctx);
    if (guest < 0 || guest >= hosted_guest_count || !hosted_guests[guest].app) return 0;
    char name[128];
    module_stem(ref, name, sizeof name);
    /* **A host furnishes only what it says it furnishes.** If the program
     * has no `Offer` handler at all, nothing answers and the guest opens its
     * own module, exactly as it would running alone — its own file, its
     * own settings, isolated. That is the ordinary case: an application's
     * modules are its own business, and a host that wants no say has to
     * write nothing to get none.
     *
     * A program with the handler says it each time: `Offered`, `Own` for the
     * guest's own, and anything else refuses. */
    CodeValue answer = {0};
    ask_program(&answer, "Offer", hosted_guests[guest].app, name, NULL);
    if (answer.tag == CODE_NULL || is_class(&answer, "Own")) {
        code_release(&answer);
        return 0;
    }
    int offered = is_class(&answer, "Offered");
    code_release(&answer);

    /* A refusal is never a *failure to resolve*, and this is the one place
     * that distinction decides whether a host survives its guests.
     *
     * The ABI lets a host answer "I do not offer that", and the guest's
     * `link` then fails. But a guest's top-level `link` failing ends the
     * guest — and a fatal error inside a module ends the process it was
     * loaded into. So a host that refused a module would be killed by
     * its own policy, by a guest it deliberately said no to. Measured, and
     * exactly backwards.
     *
     * So a refused module is handed over as a module that refuses:
     * the guest links it, and every particle it sends gets an `Exception`.
     * That is the language's own rule everywhere else — trouble is a value,
     * not the end of the program. */
    if (hosted_module_count == hosted_module_cap) {
        long long cap = hosted_module_cap ? hosted_module_cap * 2 : 8;
        HostedModule *grown = realloc(hosted_modules, (size_t)cap * sizeof(HostedModule));
        if (!grown) code_runtime_error("out of memory");
        hosted_modules = grown;
        hosted_module_cap = cap;
    }
    char *kept = malloc(strlen(name) + 1);
    if (!kept) code_runtime_error("out of memory");
    memcpy(kept, name, strlen(name) + 1);
    long long row = hosted_module_count++;
    hosted_modules[row].guest = guest;
    hosted_modules[row].name = kept;
    hosted_modules[row].offered = offered;
    out->dispatch = hosted_dispatch;
    out->release = hosted_release;
    /* No exported values and nothing held open. A stand-in is reached only
     * by `send`, and what actually holds the program up is the host's own
     * module, which the host holds directly. */
    out->vars = NULL;
    out->serving = NULL;
    out->ctx = row_handle(row);
    return 1;
}

/* A guest's module pushed something. Wake this program the same way its
 * own modules do, so the one park/drain loop covers guests too — no
 * polling, and nothing at all while everyone is idle. */
static void hosted_wake(void *host_ctx) {
    (void)host_ctx;
#ifndef CODE_WASM
    pthread_mutex_lock(&code_wakeup_lock);
    code_wakeups++;
    pthread_cond_broadcast(&code_wakeup_cond);
    pthread_mutex_unlock(&code_wakeup_lock);
#endif
}

static const CodeHostVtable hosted_vtable = {hosted_resolve, hosted_wake};

static long long open_hosted_guest(const char *path) {
    if (hosted_guest_count == hosted_guest_cap) {
        long long cap = hosted_guest_cap ? hosted_guest_cap * 2 : 8;
        HostedGuest *grown = realloc(hosted_guests, (size_t)cap * sizeof(HostedGuest));
        if (!grown) code_runtime_error("out of memory");
        hosted_guests = grown;
        hosted_guest_cap = cap;
    }
    char *kept = malloc(strlen(path) + 1);
    if (!kept) code_runtime_error("out of memory");
    memcpy(kept, path, strlen(path) + 1);
    long long row = hosted_guest_count++;
    hosted_guests[row].app = kept;
    return row;
}

/* Empties a guest's row and every stand-in handed out on its behalf. Their
 * handles stay valid *as handles* — they simply name nothing now, and answer
 * so. */
static void close_hosted_guest(long long guest) {
    if (guest < 0 || guest >= hosted_guest_count) return;
    for (long long i = 0; i < hosted_module_count; i++) {
        if (hosted_modules[i].name && hosted_modules[i].guest == guest) {
            free(hosted_modules[i].name);
            hosted_modules[i].name = NULL;
        }
    }
    free(hosted_guests[guest].app);
    hosted_guests[guest].app = NULL;
}

/* `link <path> as <name>` inside a handler: opens the module and answers
 * with the address value naming it. On any failure `out` is null and the
 * frame's landing block turns the failure into an `Exception` — a host must
 * survive a guest it cannot load. */
void code_runtime_link(CodeValue *out, const CodeValue *path, const char *name, int fresh,
                       CodeHearFn hear, long long who) {
    code_null(out);
    if (path->tag != CODE_STR) {
        fail("'link' needs a path");
        return;
    }
    const char *text = path->str ? path->str : "";
    /* Only a `.so`. A `.code` source would mean adding handlers while the
     * program runs — deliberately out of scope — and a `.a` is already part
     * of this binary and has nothing to open. Checked on the value rather
     * than in the parser because there is no value until now. */
    size_t n = strlen(text);
    if (n < 3 || strcmp(text + n - 3, ".so") != 0) {
        char msg[256];
        snprintf(msg, sizeof msg,
                 "'link %s' inside a handler can only open a module ('.so')", text);
        fail(msg);
        return;
    }

    /* `dlopen` only treats its argument as a *path* when it contains a
     * slash; a bare name it looks for the way it looks for a shared library,
     * along the loader's search paths — so `link "guest.so"` would quietly
     * miss the file sitting right there and report it as absent. A top-level
     * `link` never runs into this because `loader.rs` has already turned the
     * spelling into a real path before the runtime sees it. Here there is no
     * such pass, so "taken as written" has to be made to mean "as a path",
     * which is what a program that just built a path out of a directory and
     * a name meant by it. */
    char rooted[4096 + 8];
    int has_slash = 0;
    /* A loop rather than `strchr`: the freestanding wasm shim declares only
     * the handful of string functions this file actually needed, and one
     * more would be a header change for a single character search. */
    for (const char *c = text; *c; c++) {
        if (*c == '/' || *c == '\\') {
            has_slash = 1;
            break;
        }
    }
    if (!has_slash) {
        snprintf(rooted, sizeof rooted, "./%s", text);
        text = rooted;
    }

    char *file = NULL;
#ifndef CODE_WASM
    if (!fresh) file = one_file(text);
#else
    (void)fresh;
#endif
    for (long long i = 0; file && i < runtime_module_count; i++) {
        if (runtime_modules[i].file && strcmp(runtime_modules[i].file, file) == 0) {
            free(file);
            runtime_modules[i].links++;
            if (hear) code_native_heard_by(runtime_modules[i].handle, hear, who);
            module_address(out, i);
            return;
        }
    }

    char err[2 * 4096 + 512];
    NativeHandle *nh = open_native(text, err, sizeof err);
    if (!nh) {
        free(file);
        fail(err);
        return;
    }
    /* A module that speaks first used to be refused here, because the
     * generated drain ran only over the modules known when the program
     * started and a queue appearing later would never be read. It is
     * listened to now: `code_runtime_drain_speakers` empties these queues
     * from the same loop, and `code_runtime_any_serving` keeps the program
     * up while one of them is still working. So a door can be chosen while
     * the program runs — which is the point, since an application that may
     * be held cannot know at build time whether it is opening a port or
     * being given a membrane. */

    if (runtime_module_count == runtime_module_cap) {
        long long cap = runtime_module_cap ? runtime_module_cap * 2 : 8;
        RuntimeModule *grown =
            realloc(runtime_modules, (size_t)cap * sizeof(RuntimeModule));
        if (!grown) {
            code_runtime_error("out of memory");
        }
        runtime_modules = grown;
        runtime_module_cap = cap;
    }
    long long row = runtime_module_count++;
    if (hear) code_native_heard_by(nh, hear, who);
    /* Become its host, if it can be hosted. From here on every `link` inside
     * this module asks this program's handlers instead of the
     * filesystem — which is what lets a guest share what the host already
     * has rather than opening its own. A module built before this
     * existed has no such symbol and is simply left to open its own; it can
     * still be linked and talked to, it just cannot be furnished. */
    long long guest = -1;
#ifndef CODE_WASM
    void (*set_host)(const CodeHostVtable *, void *) =
        (void (*)(const CodeHostVtable *, void *))dlsym(nh->lib, "code_module_set_host");
    if (set_host) {
        guest = open_hosted_guest(text);
        /* Before anything else touches the module. A `.code` library runs
         * its top level lazily, on the first dispatch or the first read of
         * its values, and its own `link`s run with it — installing this
         * afterwards would be too late for exactly the statements it exists
         * to intercept. */
        set_host(&hosted_vtable, row_handle(guest));
    }
#endif
    /* Not `heap_alloc`: this is bookkeeping, not a `CodeValue` block, and
     * must not move the leak counter. */
    size_t kept_len = strlen(text);
    char *kept = malloc(kept_len + 1);
    if (!kept) {
        code_runtime_error("out of memory");
    }
    memcpy(kept, text, kept_len + 1);
    runtime_modules[row].handle = nh;
    runtime_modules[row].path = kept;
    runtime_modules[row].file = file;
    runtime_modules[row].links = 1;
    runtime_modules[row].guest = guest;
    runtime_modules[row].name = name;
    runtime_modules[row].flows_take = NULL;
    runtime_modules[row].flows_quiet = NULL;
#ifndef CODE_WASM
    /* A program that answers `Trace` wants to see inside what it holds too:
     * asked once, before anything runs in it. */
    if (flows_on) {
        void (*record)(void) = (void (*)(void))dlsym(nh->lib, "code_module_flows");
        if (record) {
            record();
            runtime_modules[row].flows_take =
                (void (*)(CodeValue *))dlsym(nh->lib, "code_module_flows_take");
            void (*quiet)(int) = (void (*)(int))dlsym(nh->lib, "code_module_flows_quiet");
            runtime_modules[row].flows_quiet = quiet;
            if (quiet) quiet(flows_delivering);
        }
    }
#endif

    module_address(out, row);
}

/* Releases and unloads one module. Shared by `code_runtime_unlink` and the
 * end-of-program sweep, which differ only in how they find the row. */
static void release_module(long long row) {
    RuntimeModule *slot = &runtime_modules[row];
    NativeHandle *nh = slot->handle;
    /* Order is the whole of it: the module's own release point runs while
     * its code is still mapped, and only then is the mapping dropped.
     * Reversed, the release would be a call into unmapped memory. */
    if (nh->module_release) {
        nh->module_release();
    }
    void *lib = nh->lib;
    int image = nh->image_fd;
    /* Frees the handle and drains anything still queued. Safe to free here
     * because the only caller that can reach a live module refuses while
     * it is still serving, and the end-of-program sweep skips those: an
     * module that answers no to `code_native_serving` has no thread left
     * to hold this pointer. */
    code_native_close(nh);
    close_hosted_guest(slot->guest);
    free(slot->path);
    free(slot->file);
    slot->file = NULL;
    slot->handle = NULL;
    slot->path = NULL;
#ifndef CODE_WASM
    if (lib) {
        dlclose(lib);
    }
    /* After the unmapping, not before: the image is this object's identity
     * to the loader, and releasing it while the object is still mapped would
     * let the number be reused for the next one. */
    if (image >= 0) {
        close(image);
    }
#else
    (void)lib;
    (void)image;
#endif
}

/* `unlink <address>` — the symmetric half.
 *
 * Order is the whole of it: the module's own release point runs *first*,
 * while its code is still mapped, and only then is the mapping dropped.
 * Reversed, the release would be a call into unmapped memory. */
void code_runtime_unlink(const CodeValue *address) {
    NativeHandle *nh = module_at(address);
    if (!nh) {
        return;
    }
    RuntimeModule *slot = &runtime_modules[module_row(address)];
    if (slot->links > 1) {
        slot->links--;
        return;
    }
    /* **Refused while anything it holds is still working.** Unmapping code a
     * thread is running in is not a risk to weigh, it is a crash; and an
     * module that still answers "yes" to `code_native_serving` has one.
     *
     * The answer is an observation, not a promise: a door turns its own to
     * no as the last act of its accepting thread, after that loop has
     * exited, and counts requests taken but not yet answered separately. So
     * a refusal here means something is genuinely still running.
     *
     * A failure rather than a silent skip, because the caller has to know.
     * Told it did not happen, a host can say so and leave the application
     * listed as running; told nothing, it would mark something stopped that
     * is still answering on its own port. */
    if (code_native_serving(nh)) {
        fail("this module is still working — stop what it holds before unlinking it");
        return;
    }
    release_module(module_row(address));
}

/* Closes whatever is still linked when the program ends — the same "owns
 * nothing when it exits" rule every `CodeValue` slot is already held to, and
 * for the same reason: a guest still holding its world at exit is a guest
 * whose release point never ran, which is exactly the thing `unlink` exists
 * to guarantee. Called from the sweep generated at the end of `main`, before
 * `code_check_leaks` looks. */
void code_runtime_unlink_all(void) {
    for (long long i = 0; i < runtime_module_count; i++) {
        /* Left alone while it is still working, for the same reason `unlink`
         * refuses: releasing its values and unmapping its code out from
         * under a running thread is a crash on the way out. The process is
         * ending anyway, so what is skipped costs nothing. */
        if (runtime_modules[i].handle && code_native_serving(runtime_modules[i].handle)) {
            continue;
        }
        while (runtime_modules[i].handle) {
            release_module(i);
        }
    }
    free(runtime_modules);
    runtime_modules = NULL;
    runtime_module_count = 0;
    runtime_module_cap = 0;
}

/* Hands every module linked while running a turn to deliver whatever its
 * own modules pushed.
 *
 * Called from the program's own drain, so it happens exactly where the
 * program already handles its own queues — between statements, and on
 * waking. A guest with nothing queued costs a lock and a comparison per
 * module it holds; an idle program never gets here at all, because
 * nothing woke it.
 *
 * Modules that are not `.code` libraries have no drain of their own and
 * are skipped. */
void code_runtime_drain_guests(void) {
    for (long long i = 0; i < runtime_module_count; i++) {
        NativeHandle *nh = runtime_modules[i].handle;
        if (nh && nh->module_drain) {
            nh->module_drain();
#ifndef CODE_WASM
            /* What it did on its own — a timer of its own firing — is an
             * interaction of its own, handed to `Trace` below. */
            if (runtime_modules[i].flows_take) {
                flow_collect(runtime_modules[i].flows_take, nh->release, runtime_modules[i].path, 0);
            }
#endif
        }
    }
#ifndef CODE_WASM
    flow_deliver_pending();
#endif
}

/* Empties the inbound queues of modules linked while the program ran, the
 * way the generated drain empties the ones linked at the top level.
 *
 * Same three steps, in the same order: take the oldest particle, ask the
 * program's handlers for an answer, hand that answer back to the module
 * that pushed. A class the program has no handler for is *dropped* rather
 * than made an error — the rule top-level modules already live under, and
 * for the same reason: a module speaks on its own initiative, and a
 * diagnostic nobody asked to hear is not a mistake by the program.
 *
 * Loops until every queue is empty, because answering one particle commonly
 * produces another.
 *
 * Without `code_program_dispatch` there is nothing to ask, and every
 * particle is answered with null. That is the honest answer rather than a
 * dropped one — a door has to turn "nobody replied" into a status either
 * way. */
int code_runtime_drain_speakers(void) {
    int more = 1, heard = 0;
    while (more) {
        more = 0;
        for (long long i = 0; i < runtime_module_count; i++) {
            NativeHandle *nh = runtime_modules[i].handle;
            if (!nh || !nh->has_inbound) {
                continue;
            }
            CodeValue particle = {0};
            while (code_poll_inbound(nh, &particle)) {
                more = heard = 1;
                CodeValue answer = {0};
#ifndef CODE_WASM
                long long flow = code_flow_begin_push(
                    runtime_modules[i].name ? runtime_modules[i].name : "", &particle);
#endif
                if (code_program_dispatch) {
                    code_program_hear(&answer, &particle);
                } else {
                    code_null(&answer);
                }
#ifndef CODE_WASM
                code_flow_finish(flow, &answer);
#endif
                code_nobody_took(&particle, &answer, code_native_reply(nh, &particle, &answer));
                code_release(&answer);
                code_release(&particle);
                memset(&particle, 0, sizeof particle);
            }
        }
    }
    return heard;
}

/* ---- Events: `emit` ------------------------------------------------------
 *
 * An event is handled once the job that emitted it is done: it waits here,
 * in the order it was emitted, until the drain between jobs hands it on.
 * Who hears it is the emitting program's to know, so each one comes with its
 * generated `_code_hear`: an archive linked into a program shares this queue
 * with it and still means its own handlers. Must agree with interpreter.rs's
 * `hear_events`. */
typedef struct {
    CodeHearFn hear;
    long long who;
    CodeValue particle;
    /* The module it is for, when a handler linked that one. */
    CodeValue address;
    /* Said while `Trace` ran: it is no interaction of its own either, nor is
     * what hearing it leads to. */
    int quiet;
} Emitted;

static Emitted *emitted = NULL;
static long long emitted_first = 0, emitted_count = 0, emitted_room = 0;
/* How many top levels are running, and whether a handler that something
 * outside the program called is: nothing is heard while one does. */
static long long emitted_held = 0;
static long long emitted_busy = 0;

void code_emitted_put(CodeHearFn hear, long long who, const CodeValue *particle,
                      const CodeValue *address) {
    if (address && !module_at(address)) {
        return;
    }
    if (emitted_count == emitted_room) {
        long long room = emitted_room ? emitted_room * 2 : 16;
        Emitted *more = calloc((size_t)room, sizeof *more);
        if (!more) {
            code_runtime_error("out of memory");
        }
        for (long long i = 0; i < emitted_count; i++) {
            more[i] = emitted[(emitted_first + i) % emitted_room];
        }
        free(emitted);
        emitted = more;
        emitted_room = room;
        emitted_first = 0;
    }
    Emitted *next = &emitted[(emitted_first + emitted_count++) % emitted_room];
    memset(next, 0, sizeof *next);
    next->hear = hear;
    next->who = who;
    next->quiet = code_flow_quiet && code_flow_quiet(-1);
    code_copy(&next->particle, particle);
    if (address) {
        code_copy(&next->address, address);
    }
}

/* Hands on each event there is now; what those emit waits for the next
 * round. Answers whether there was any. */
long long code_emitted_round(void) {
    if (emitted_held || emitted_busy) {
        return 0;
    }
    long long round = emitted_count;
    for (long long i = 0; i < round && emitted_count && !closed; i++) {
        Emitted one = emitted[emitted_first];
        emitted_first = (emitted_first + 1) % emitted_room;
        emitted_count--;
        emitted_busy++;
        int before = one.quiet ? code_flow_quiet(-1) : 0;
        if (one.quiet) code_flow_quiet(1);
        one.hear(one.who, &one.particle, &one.address);
        if (one.quiet) code_flow_quiet(before);
        emitted_busy--;
        code_release(&one.particle);
        code_release(&one.address);
    }
    return round > 0;
}

/* What was emitted before a failure that ends the run is heard first, as it is
 * where the failure is lost and the program goes on. What fails there, or
 * `Exit`s, does not take the place of that failure. A program that always
 * emits again has to end all the same. Must agree with interpreter.rs's
 * `last_heard`, and the number with its own. */
#define MOST_LAST 10000
static void last_heard(void) {
    closing = 1;
    emitted_held = emitted_busy = 0;
    long long all = 0;
    while (!closed && emitted_count && all < MOST_LAST) {
        all += emitted_count;
        code_emitted_round();
    }
}

/* A top level starts (1) or is done (-1). */
void code_emitted_hold(long long by) { emitted_held += by; }

/* A round of a loop at the top level is a job of its own: what holds is let
 * go of, and answered, to be held again after it (`code_emitted_hold`). */
long long code_emitted_let_go(void) {
    long long held = emitted_held;
    emitted_held = 0;
    return held;
}

/* A failure that is on its way out of an event's listener, as its answer. */
void code_emitted_failed(CodeValue *out) {
    if (code_failed) {
        code_take_failure(out, NULL);
    }
}

/* A library linked at the top level gets its turn as a held one does. */
void code_native_drain_guest(void *handle) {
    NativeHandle *nh = (NativeHandle *)handle;
    if (nh && nh->module_drain) {
        nh->module_drain();
    }
}

/* Whether any module linked while the program ran still expects to speak
 * — the runtime-linked half of the condition that holds a program open past
 * its last statement.
 *
 * A program that chose its door while running has no compile-time handle to
 * ask, so without this it would reach the end of `main` and exit while its
 * own listener was still accepting. */
int code_runtime_any_serving(void) {
    for (long long i = 0; i < runtime_module_count; i++) {
        NativeHandle *nh = runtime_modules[i].handle;
        if (nh && code_native_serving(nh)) {
            return 1;
        }
    }
    return 0;
}

/* `send <particle> to <address>` — the runtime-linked half of
 * `code_native_dispatch`, which takes an alias's handle directly. */
void code_runtime_dispatch(CodeValue *out, const CodeValue *address, const CodeValue *particle) {
    code_null(out);
    NativeHandle *nh = module_at(address);
    if (!nh) {
        return;
    }
    code_native_dispatch(nh, out, particle);
#ifndef CODE_WASM
    /* A call into a program this one holds: what it did inside is part of
     * this interaction, under the step that called. */
    for (long long i = 0; i < runtime_module_count; i++) {
        if (runtime_modules[i].handle == nh && runtime_modules[i].flows_take) {
            flow_collect(runtime_modules[i].flows_take, nh->release, runtime_modules[i].path, 1);
        }
    }
#endif
}

/* `link "x.so" as x` — build the object of the module's exported variables
 * (constants), bound under `alias` so `alias.name` is ordinary field access.
 * Reads the module's optional `code_module_vars` export and deep-copies each
 * value out (the same boundary rule as `code_native_dispatch`), then calls
 * the module's own `code_release` on each. A module with no such export
 * yields an empty object. The key *strings* are borrowed from the module
 * (like every object's keys in this runtime — `code_object` copies the
 * pointers, never the characters); that is safe because the module owns them
 * for its whole lifetime and `code_native_close` never `dlclose`s it, so they
 * outlive the object. `handle` is whatever `code_native_open` returned. */
void code_native_vars_object(void *handle, CodeValue *out) {
    NativeHandle *nh = (NativeHandle *)handle;
    const CodeVarList *list = nh->vars ? nh->vars() : NULL;
    long long count = list ? list->count : 0;
    if (count < 0) {
        code_runtime_error("native module reports a negative variable count");
    }
    const char **keys = NULL;
    void *values = NULL;
    if (count > 0) {
        keys = (const char **)malloc((size_t)count * sizeof(const char *));
        // Zero-initialized (calloc, not malloc): each code_native_copy_in
        // below may write a result via a constructor that calls
        // code_release(out) first (see code_str_owned) — that reads
        // out->heap, which has to start real rather than garbage.
        values = calloc((size_t)count, CODE_VALUE_SLOT_SIZE);
        for (long long i = 0; i < count; i++) {
            keys[i] = list->names[i];
            code_native_copy_in(slot_at(values, i), slot_at(list->values, i));
        }
    }
    code_object(out, keys, values, count);
    // code_object retained each scratch value into the fresh object block;
    // drop the scratch copies now (and the module's own copies are the
    // module's to keep — we never release its name strings, only the values
    // we copied out of its buffer).
    if (count > 0) {
        for (long long i = 0; i < count; i++) {
            code_release(slot_at(values, i));
        }
        free(values);
    }
    free(keys);
}

/* `link "x.a" as x`'s equivalent of `code_native_vars_object` above, for a
 * module whose `code_module_vars` (if it exports one — `list` is NULL
 * otherwise) already returns host-allocated values: no `code_native_copy_in`
 * needed, just `code_retain` into a fresh object, exactly like building an
 * object literal from existing bindings. Key strings are borrowed exactly
 * as `code_native_vars_object` borrows them — the module's static storage
 * outlives the program, there being no `.a` equivalent of `dlclose` to worry
 * about at all. */
void code_static_vars_object(const CodeVarList *list, CodeValue *out) {
    long long count = list ? list->count : 0;
    if (count < 0) {
        code_runtime_error("native module reports a negative variable count");
    }
    const char **keys = NULL;
    void *values = NULL;
    if (count > 0) {
        keys = (const char **)malloc((size_t)count * sizeof(const char *));
        values = malloc((size_t)count * CODE_VALUE_SLOT_SIZE);
        for (long long i = 0; i < count; i++) {
            keys[i] = list->names[i];
            CodeValue *slot = slot_at(values, i);
            *slot = *slot_at(list->values, i);
            code_retain(slot);
        }
    }
    code_object(out, keys, values, count);
    if (count > 0) {
        for (long long i = 0; i < count; i++) {
            code_release(slot_at(values, i));
        }
        free(values);
    }
    free(keys);
}

/* `loop [k,] v over <expr>` support. Three calls instead of one combined
 * "iterate" entry point because the loop's control flow lives in the
 * generated IR, not here: codegen emits the counter, the bounds check and
 * the back-edge itself (see codegen.rs's `gen_loop`), and only calls into
 * the runtime for the things that need to inspect a `CodeValue`. Must match
 * interpreter.rs's `Stmt::Loop` eval rule: the iterable must be an array or
 * object — anything else aborts rather than iterating zero times. An
 * object's `items` is laid out parallel to its `keys` (see `code_object`),
 * which is what lets `code_iter_at` serve both container kinds unchanged. */
long long code_iter_len(const CodeValue *v) {
    if (v->tag != CODE_ARRAY && v->tag != CODE_OBJECT) {
        fail_operand("loop requires an array or object", v);
        return 0;
    }
    return LEN(v);
}

/* `i` is always in range: the only caller is the loop header codegen emits,
 * which already compared it against `code_iter_len`'s result. */
void code_iter_at(CodeValue *out, const CodeValue *arr, long long i) {
    code_copy(out, slot_at(ITEMS(arr), i));
}

/* The `key` half of `loop k, v over <expr>` — see `Stmt::Loop`'s doc comment
 * for the law (`X[k] = v`) this exists to satisfy. `code_str_owned`, not a
 * borrowed pointer into `keys`: a key can outlive the loop (assigned to a
 * `get` accumulator), and for an object built by a *different* copy of this
 * runtime (a dlopen'd module) the key bytes aren't even ours to hand back a
 * pointer into. `i` is always in range, same as `code_iter_at`. */
void code_iter_key(CodeValue *out, const CodeValue *v, long long i) {
    if (v->tag == CODE_OBJECT) {
        code_str_owned(out, KEYS(v)[i]);
        return;
    }
    code_number(out, (double)i);
}

/* ---- Handlers written in the language itself -------------------------------
 *
 * The one check the compiled backend needs that nothing else did. Its
 * interpreter counterpart lives in `interpreter.rs`'s `dispatch_handler`, so
 * a handler behaves identically whichever backend runs it. */

/* A handler's result must be a particle, so every `get` binding has a class
 * to test with `∈`. Same rule the core handlers follow. */
/* Whether `v` can be emitted at all: emitting is dispatch by `_class`, so a
 * value carrying none is not a particle and there is nothing to dispatch on.
 * Deliberately *not* the same question as "does anyone handle this class" —
 * that one answers null, because sending a particle is not a demand.
 *
 * Called once by generated code before the target is chosen (codegen.rs's
 * `gen_emit`), which is why `code_core_dispatch` below no longer asks: a
 * non-particle `send` is the emitting frame's own mistake, not something a
 * recipient did, and a module could never have asked at all — it reads
 * `_class`, finds none, and cannot tell "not a particle" from "a class I
 * don't handle". Must match interpreter.rs's `check_emittable` exactly. */
void code_check_emittable(const CodeValue *v) {
    if (v->tag == CODE_OBJECT) {
        for (long long i = 0; i < LEN(v); i++) {
            if (strcmp(KEYS(v)[i], "_class") == 0) {
                return;
            }
        }
    }
    char msg[160];
    snprintf(msg, sizeof msg,
             "send requires a particle — an object with a '_class' field — found %s %s",
             article_for(v), type_name(v));
    fail(msg);
}

/* An `Exception` a handler returns is what every failure is: whoever takes
 * it, near or far, relies on it. Must match interpreter.rs's
 * `check_exception`. */
static void check_exception(const CodeValue *v) {
    static const char *const fields[] = {"message", "source", "at", "handler"};
    for (int i = 0; i < 4; i++) {
        const CodeValue *field = find_field(v, fields[i]);
        int missing = !field || field->tag == CODE_NULL;
        if (missing ? i > 0 : field->tag == CODE_STR) {
            continue;
        }
        char msg[160];
        const char *label = i == 0 ? "String" : "String ∪ Null";
        if (missing) {
            snprintf(msg, sizeof msg, "an Exception has '%s' ∈ %s, and this one has none",
                     fields[i], label);
        } else {
            snprintf(msg, sizeof msg,
                     "an Exception has '%s' ∈ %s, and the %s it is given is not one", fields[i],
                     label, type_name(field));
        }
        fail(msg);
        return;
    }
}

void code_check_particle(const CodeValue *v) {
    if (v->tag == CODE_OBJECT) {
        for (long long i = 0; i < LEN(v); i++) {
            if (strcmp(KEYS(v)[i], "_class") == 0) {
                if (is_failure(v)) {
                    check_exception(v);
                }
                return;
            }
        }
    }
    char msg[128];
    snprintf(msg, sizeof msg,
             "a handler must return a particle — an object with a '_class' field — found %s %s",
             article_for(v), type_name(v));
    fail(msg);
}

/* ---- Rendering a value as text -------------------------------------------
 *
 * The compiled side of string interpolation (`"hi $name"`), and the first
 * place either runtime had to turn a value back into characters — so this
 * has to agree with `value.rs`'s `Display` byte for byte, or the same
 * fixture would assert differently under `code run` than under `code build`.
 *
 * Same split as `Expr::Interpolated`'s doc comment: a string at the *top*
 * level renders bare, everything else as compact JSON — which means a string
 * nested inside an array or object does keep its quotes. Iterative, for the
 * reason the traversal section above gives. */

/* Strings alone use this encoding; object shapes/index pointers are unchanged.
 * A power-of-two lower bound remembers capacity without enlarging the header.
 * 58 length bits exceed any addressable allocation on the supported targets. */
#define TEXT_LENGTH_MASK ((1ULL << 58) - 1)
static void *room_for(void *payload, size_t bytes);
static size_t block_room(void *block);

static void remember_text(char *buf, size_t len, size_t cap) {
    unsigned long long exponent = 0;
    while (cap) { exponent++; cap >>= 1; }
    header_of(buf)->text_length = (long long)((exponent << 58) | (len + 1));
}

static size_t text_capacity(const CodeValue *v) {
    unsigned long long word = (unsigned long long)header_of(v->str)->text_length;
    unsigned int exponent = (unsigned int)(word >> 58);
    if (!exponent) {
        size_t cap = block_room(header_of(v->str));
        cap = cap > sizeof(CodeHeader) ? cap - sizeof(CodeHeader) : 0;
        size_t len = word ? (size_t)(word - 1) : strlen(v->str);
        remember_text((char *)v->str, len, cap);
        word = (unsigned long long)header_of(v->str)->text_length;
        exponent = (unsigned int)(word >> 58);
    }
    return exponent ? (size_t)(1ULL << (exponent - 1)) : 0;
}

typedef struct {
    char *buf;
    size_t len;
    size_t cap;
} TextBuf;

static void text_push(TextBuf *t, const char *s, size_t n) {
    if (t->len + n + 1 > t->cap) {
        size_t next = t->cap ? t->cap : 64;
        while (next < t->len + n + 1) {
            next *= 2;
        }
        char *bigger = t->buf ? room_for(t->buf, next) : heap_alloc(next);
        if (!bigger) {
            code_runtime_error("out of memory");
        }
        t->buf = bigger;
        t->cap = next;
    }
    memcpy(t->buf + t->len, s, n);
    t->len += n;
}

static void text_push_str(TextBuf *t, const char *s) { text_push(t, s, strlen(s)); }

/* Rust's `{}` for f64 is the shortest decimal that round-trips, laid out
 * positionally (never in exponent form). Reproduced here digit by digit,
 * because the obvious shortcut — let `printf("%.*e")` do the rounding and
 * just move the point — disagrees on exact ties: glibc rounds those to even
 * (2181495296738027.25 -> "...27.2") while Rust rounds away from zero
 * ("...27.3"). So `printf` is used only for the *exact* expansion, and the
 * rounding to the shortest round-tripping length happens below. Verified
 * against Rust's own output over 205k values, random bit patterns included.
 *
 * Whole numbers are the exception: they are written in all their digits
 * (`whole_digits`), which below 2^53 is the same thing and the overwhelmingly
 * common case.
 *
 * The fractional path needs exactly two things a freestanding build cannot
 * compute for itself — the exact expansion, and reading a candidate back —
 * and they are the two helpers below. Everything between them, the rounding
 * rule included, is the same code on every target, so wasm and native agree
 * by construction rather than by two implementations happening to match. */

/* The exact decimal expansion, to 41 significant digits. */
static void number_exact(char *out, size_t cap, double d) {
#ifdef CODE_WASM
    int written = code_host_number_exact(d, out, (unsigned int)cap);
    if (written < 0 || (size_t)written >= cap) {
        code_runtime_error("the host could not render a number as text");
    }
    out[written] = '\0';
#else
    snprintf(out, cap, "%.40e", d);
#endif
}

/* The page's own shortest spelling of `d`, as its significant digits
 * (`toExponential()` with no argument, sign, point and exponent removed);
 * answers how many, or 0 when there is no such help. On wasm every candidate
 * the search below tries is checked by a call out to the page, which made a
 * fraction cost up to eighteen calls. These digits change nothing it decides:
 * no shorter decimal of any rounding reads back as `d`, so the search starts
 * at their length; and when its own candidate there is the same digits, that
 * candidate is known to read back without asking. Natively `strtod` is cheap,
 * and the search starts at one, as it always has. */
static int number_shortest(double d, char *digits, unsigned int cap) {
#ifdef CODE_WASM
    int n = code_host_number_shortest(d, digits, cap);
    return (n >= 1 && n <= 17) ? n : 0;
#else
    (void)d;
    (void)digits;
    (void)cap;
    return 0;
#endif
}

/* Reading one back — the round-trip half of "shortest that round-trips". */
static double number_parse(const char *text, size_t len) {
#ifdef CODE_WASM
    return code_host_number_parse(text, (unsigned int)len);
#else
    (void)len;
    return strtod(text, NULL);
#endif
}

/* Every digit of a whole number that is not negative, written so that they
 * end before `end`; answers where they start. At most 309 of them. Past 2^53
 * too, where fewer digits would already read back as the same number: those
 * would be another whole number than the one held, and one no Number holds is
 * refused (`code_number_kept`), so this runtime could not read what it wrote.
 * Rust's `{:.0}`. */
static char *whole_digits(double whole, char *end) {
    char *at = end;
    if (whole < 18446744073709551616.0) {
        unsigned long long left = (unsigned long long)whole;
        do {
            *--at = (char)('0' + left % 10);
            left /= 10;
        } while (left);
        return at;
    }
    /* 53 bits doubled as often as the exponent says, nine digits to a limb. */
    unsigned long long bits;
    memcpy(&bits, &whole, sizeof bits);
    int doublings = (int)(bits >> 52) - 1075;
    unsigned long long carry = (bits & 0xFFFFFFFFFFFFFULL) | 0x10000000000000ULL;
    unsigned int limbs[36];
    int count = 0;
    for (; carry; carry /= 1000000000) {
        limbs[count++] = (unsigned int)(carry % 1000000000);
    }
    while (doublings > 0) {
        int step = doublings > 29 ? 29 : doublings;
        doublings -= step;
        for (int i = 0; i < count; i++) {
            carry += (unsigned long long)limbs[i] << step;
            limbs[i] = (unsigned int)(carry % 1000000000);
            carry /= 1000000000;
        }
        if (carry) {
            limbs[count++] = (unsigned int)carry;
            carry = 0;
        }
    }
    for (int i = 0; i < count; i++) {
        unsigned int limb = limbs[i];
        /* Nine digits each, but none before the first of the last. */
        for (int k = 0; k < 9 && (limb || i < count - 1); k++, limb /= 10) {
            *--at = (char)('0' + limb % 10);
        }
    }
    return at;
}

static void text_push_number(TextBuf *t, double d) {
    char tmp[512];
    if (d != d) { text_push_str(t, "NaN"); return; }
    if (d > 1.7976931348623157e308) { text_push_str(t, "inf"); return; }
    if (d < -1.7976931348623157e308) { text_push_str(t, "-inf"); return; }
    double size = d < 0 ? -d : d;
    if (size >= 9007199254740992.0 || size == (double)(long long)size) {
        /* Zero has no sign in a text: `0 * -5` is 0, and equals it. */
        char *end = tmp + sizeof tmp;
        char *at = whole_digits(size, end);
        if (d < 0) *--at = '-';
        text_push(t, at, (size_t)(end - at));
        return;
    }
    /* A short decimal — 0.28, 5.2, 0.9611, the alphas, scales and colours a
     * drawing sends — is written without the search below and, on wasm,
     * without calling out to the page, which cost a drawing 28% of its
     * time. For each count of decimals k, the nearest
     * integers c to |d|·10^k are candidates; `c / 10^k == |d|` decides
     * whether "c·10^-k" reads back as `d`: c and 10^k (k ≤ 22) are exact
     * doubles, so that one correctly rounded division is what reading the
     * text would give (Clinger's fast path). The first k that works gives
     * the fewest digits. Only up to 15 significant digits: two decimals that
     * short differ by at least 10^-15 of their size, more than the spacing
     * of doubles there (2^-52), so at most one of them reads back as `d` —
     * the one the search below would find. */
    {
        double a = d < 0 ? -d : d;
        double scale = 1.0;
        for (int k = 1; k <= 22; k++) {
            scale *= 10.0;
            double v = a * scale;
            if (v >= 1e15) {
                break;
            }
            unsigned long long nearest = (unsigned long long)(v + 0.5); /* not `near`: a macro on Windows */
            unsigned long long found = 0;
            for (int step = 0; step < 3 && !found; step++) {
                unsigned long long c = step == 0 ? nearest : step == 1 ? nearest + 1 : nearest - 1;
                if (c != 0 && (double)c / scale == a) {
                    found = c;
                }
            }
            if (!found) {
                continue;
            }
            char digits[40];
            char *end = digits + sizeof digits;
            char *at = end;
            for (int i = 0; i < k; i++) {
                *--at = (char)('0' + found % 10);
                found /= 10;
            }
            *--at = '.';
            do {
                *--at = (char)('0' + found % 10);
                found /= 10;
            } while (found);
            if (d < 0) *--at = '-';
            text_push(t, at, (size_t)(end - at));
            return;
        }
    }
    /* 41 significant digits: more than the 17 any double needs to round-trip,
     * so `full` is the exact expansion as far as the rounding below can care. */
    char exact[80];
    number_exact(exact, sizeof exact, d);
    const char *p = exact;
    int negative = (*p == '-');
    if (negative) {
        p++;
    }
    char full[48];
    size_t nfull = 0;
    for (; *p && *p != 'e'; p++) {
        if (*p != '.') {
            full[nfull++] = *p;
        }
    }
    int fullexp = (int)strtol(p + 1, NULL, 10);

    /* Shortest length whose correctly-rounded form reads back bit-identically.
     * 17 always does, so the loop always terminates with a usable answer. */
    char m[48];
    size_t n = 1;
    int exp10 = fullexp;
    char shortest[24];
    int nshort = number_shortest(d, shortest, sizeof shortest);
    for (int len = nshort > 0 ? nshort : 1; len <= 17; len++) {
        n = (size_t)len;
        exp10 = fullexp;
        memcpy(m, full, n);
        if (nfull > n && full[n] >= '5') {
            size_t i = n;
            while (i > 0) {
                if (m[i - 1] == '9') {
                    m[i - 1] = '0';
                    i--;
                } else {
                    m[i - 1]++;
                    break;
                }
            }
            /* Carried off the front (999... -> 1000...): one more digit, one
             * higher power of ten. */
            if (i == 0) {
                memmove(m + 1, m, n);
                m[0] = '1';
                exp10++;
            }
        }
        char sci[64];
        size_t o = 0;
        if (negative) {
            sci[o++] = '-';
        }
        sci[o++] = m[0];
        if (n > 1) {
            sci[o++] = '.';
            memcpy(sci + o, m + 1, n - 1);
            o += n - 1;
        }
        o += (size_t)snprintf(sci + o, sizeof sci - o, "e%d", exp10);
        sci[o] = '\0';
        if (len == nshort) {
            /* byte by byte: the freestanding build has no `memcmp` */
            size_t same = 0;
            while (same < n && m[same] == shortest[same]) {
                same++;
            }
            if (same == n) {
                break;
            }
        }
        if (number_parse(sci, o) == d) {
            break;
        }
    }
    while (n > 1 && m[n - 1] == '0') {
        n--;
    }

    /* Exponent form was only ever the intermediate — lay the digits out
     * positionally, which is the one form Rust's `Display` ever prints. */
    size_t out = 0;
    if (negative) {
        tmp[out++] = '-';
    }
    if (exp10 >= 0) {
        /* Point falls inside the digit run: a whole number left above. */
        memcpy(tmp + out, m, (size_t)exp10 + 1);
        out += (size_t)exp10 + 1;
        tmp[out++] = '.';
        memcpy(tmp + out, m + exp10 + 1, n - (size_t)exp10 - 1);
        out += n - (size_t)exp10 - 1;
    } else {
        /* Leading `0.` and however many zeros before the first digit. */
        tmp[out++] = '0';
        tmp[out++] = '.';
        for (int i = 0; i < -exp10 - 1; i++) {
            tmp[out++] = '0';
        }
        memcpy(tmp + out, m, n);
        out += n;
    }
    text_push(t, tmp, out);
}

/* One spelling of a quoted text for interpolation and `json` alike. */
static void json_text_string(TextBuf *t, const char *s);

/* One entry of the render work stack. `value` is a value still to write;
 * otherwise `punct` is literal text to emit (a bracket, a comma, or a key
 * that has already been quoted into the buffer's own storage). */
typedef struct {
    const CodeValue *value;
    const char *punct;
    int is_key;
} TextStep;

static TextStep *steps = NULL;
static size_t steps_cap = 0;

static void render_text(TextBuf *t, const CodeValue *v) {
    size_t len = 0;

    steps = grow(steps, &steps_cap, len + 1, sizeof(TextStep));
    steps[len++] = (TextStep){v, NULL, 0};
    int top_level = 1;

    while (len > 0) {
        TextStep step = steps[--len];
        if (!step.value) {
            if (step.is_key) {
                json_text_string(t, step.punct);
                text_push(t, ":", 1);
            } else {
                text_push_str(t, step.punct);
            }
            continue;
        }
        const CodeValue *current = step.value;
        switch (current->tag) {
        case CODE_NUMBER:
            /* Inside a list or an object this is JSON, which cannot spell
             * NaN or an infinity: `null`, as `json` writes them. */
            if (!top_level && !__builtin_isfinite(current->number)) {
                text_push_str(t, "null");
            } else {
                text_push_number(t, current->number);
            }
            break;
        case CODE_STR:
            if (top_level) {
                text_push_str(t, current->str);
            } else {
                json_text_string(t, current->str);
            }
            break;
        case CODE_BOOL:
            text_push_str(t, current->boolean ? "true" : "false");
            break;
        case CODE_NULL:
            text_push_str(t, "null");
            break;
        /* Pushed in reverse so they pop in source order, with the closing
         * bracket pushed first and therefore popped last — mirroring
         * `value.rs`'s `Display`. */
        case CODE_ARRAY:
            text_push(t, "[", 1);
            steps = grow(steps, &steps_cap, len + 1, sizeof(TextStep));
            steps[len++] = (TextStep){NULL, "]", 0};
            for (long long i = LEN(current) - 1; i >= 0; i--) {
                steps = grow(steps, &steps_cap, len + 2, sizeof(TextStep));
                steps[len++] = (TextStep){slot_at(ITEMS(current), i), NULL, 0};
                if (i > 0) {
                    steps[len++] = (TextStep){NULL, ",", 0};
                }
            }
            break;
        case CODE_OBJECT:
            text_push(t, "{", 1);
            steps = grow(steps, &steps_cap, len + 1, sizeof(TextStep));
            steps[len++] = (TextStep){NULL, "}", 0};
            for (long long i = LEN(current) - 1; i >= 0; i--) {
                steps = grow(steps, &steps_cap, len + 3, sizeof(TextStep));
                steps[len++] = (TextStep){slot_at(ITEMS(current), i), NULL, 0};
                steps[len++] = (TextStep){NULL, KEYS(current)[i], 1};
                if (i > 0) {
                    steps[len++] = (TextStep){NULL, ",", 0};
                }
            }
            break;
        }
        top_level = 0;
    }
}

static void finish_text(CodeValue *out, TextBuf *t, int reused) {
    text_push(t, "", 0);
    t->buf[t->len] = '\0';
    remember_text(t->buf, t->len, t->cap);
    if (!reused) code_release(out);
    out->tag = CODE_STR;
    out->heap = 1;
    out->str = t->buf;
}

void code_to_text(CodeValue *out, const CodeValue *v) {
    TextBuf t = {NULL, 0, 0};
    render_text(&t, v);
    finish_text(out, &t, 0);
}

static void missed_index(CodeValue *out, double n) {
    code_null(out);
    if (is_whole(n)) {
        return;
    }
    TextBuf t = {NULL, 0, 0};
    text_push_str(&t, "cannot read that element — an index is a whole number, and ");
    text_push_number(&t, n);
    text_push_str(&t, " is not one (round it with Floor, Ceil or Round of the math module)");
    CodeValue message = {0};
    finish_text(&message, &t, 0);
    fail(message.str);
    code_release(&message);
}

/* Whether `held`, the nearest Number to the whole number `digits` spell (no
 * sign), is that number. Must match lexer.rs's `held`. */
int code_number_kept(const char *digits, long long len, double held) {
    while (len > 1 && *digits == '0') {
        digits++;
        len--;
    }
    if (len < 16) {
        return 1; /* below 2^53: every one is held */
    }
    if (!__builtin_isfinite(held)) {
        return 0;
    }
    char exact[309];
    char *end = exact + sizeof exact;
    char *at = whole_digits(held < 0 ? -held : held, end);
    return end - at == len && memcmp(at, digits, (size_t)len) == 0;
}

/* ---- JSON text, for the `json` module -------------------------------------
 *
 * `to text` is the language's own spelling, and a top-level text is itself,
 * unquoted. This is JSON proper: a text is always quoted, every control
 * character is escaped (`\b \f \n \r \t`, the rest `\u00xx`, as
 * `JSON.stringify` and serde_json write them), a number JSON cannot spell is
 * `null`, and numbers are otherwise written as `to text` writes them.
 * `CODE_JSON_PRETTY` lays nesting out two spaces a level, `"key": value`;
 * `CODE_JSON_NO_CLASS` leaves every `_class` field out, at any depth. One
 * writer for both places `json` runs, on a machine and in a page. */

static void json_text_string(TextBuf *t, const char *s) {
    static const char hex[] = "0123456789abcdef";
    text_push(t, "\"", 1);
    const char *run = s;
    for (const char *p = s; *p; p++) {
        unsigned char c = (unsigned char)*p;
        const char *escape = NULL;
        char spelled[6];
        switch (c) {
        case '"': escape = "\\\""; break;
        case '\\': escape = "\\\\"; break;
        case '\b': escape = "\\b"; break;
        case '\f': escape = "\\f"; break;
        case '\n': escape = "\\n"; break;
        case '\r': escape = "\\r"; break;
        case '\t': escape = "\\t"; break;
        default:
            if (c >= 0x20) {
                continue;
            }
            spelled[0] = '\\';
            spelled[1] = 'u';
            spelled[2] = '0';
            spelled[3] = '0';
            spelled[4] = hex[c >> 4];
            spelled[5] = hex[c & 15];
        }
        text_push(t, run, (size_t)(p - run));
        if (escape) {
            text_push_str(t, escape);
        } else {
            text_push(t, spelled, 6);
        }
        run = p + 1;
    }
    text_push_str(t, run);
    text_push(t, "\"", 1);
}

/* A step of the JSON work stack: a value to write at `depth`, a key, a
 * line break and indent to `depth` (only when pretty), or literal text. */
typedef enum { JSON_VALUE, JSON_KEY, JSON_BREAK, JSON_TEXT } JsonStepKind;

typedef struct {
    JsonStepKind kind;
    const CodeValue *value;
    const char *text;
    long long depth;
} JsonStep;

static void json_text_render(TextBuf *t, const CodeValue *v, int flags) {
    int pretty = (flags & CODE_JSON_PRETTY) != 0;
    int no_class = (flags & CODE_JSON_NO_CLASS) != 0;
    JsonStep *steps = NULL;
    size_t cap = 0;
    size_t len = 0;
    steps = grow(steps, &cap, 1, sizeof(JsonStep));
    steps[len++] = (JsonStep){JSON_VALUE, v, NULL, 0};
    while (len > 0) {
        JsonStep step = steps[--len];
        if (step.kind == JSON_TEXT) {
            text_push_str(t, step.text);
            continue;
        }
        if (step.kind == JSON_KEY) {
            json_text_string(t, step.text);
            text_push_str(t, pretty ? ": " : ":");
            continue;
        }
        if (step.kind == JSON_BREAK) {
            if (pretty) {
                text_push(t, "\n", 1);
                for (long long i = 0; i < step.depth; i++) {
                    text_push(t, "  ", 2);
                }
            }
            continue;
        }
        const CodeValue *current = step.value;
        long long depth = step.depth;
        switch (current->tag) {
        case CODE_NUMBER:
            if (current->number - current->number != 0) {
                text_push_str(t, "null");   /* NaN or an infinity */
            } else {
                text_push_number(t, current->number);
            }
            break;
        case CODE_STR:
            json_text_string(t, current->str ? current->str : "");
            break;
        case CODE_BOOL:
            text_push_str(t, current->boolean ? "true" : "false");
            break;
        case CODE_NULL:
            text_push_str(t, "null");
            break;
        case CODE_ARRAY:
        case CODE_OBJECT: {
            int object = current->tag == CODE_OBJECT;
            long long n = LEN(current);
            /* The first field written, so it alone has no comma before it. */
            long long first = -1;
            for (long long i = 0; i < n && first < 0; i++) {
                if (!(object && no_class && strcmp(KEYS(current)[i], "_class") == 0)) {
                    first = i;
                }
            }
            if (first < 0) {
                text_push_str(t, object ? "{}" : "[]");
                break;
            }
            text_push_str(t, object ? "{" : "[");
            steps = grow(steps, &cap, len + 2, sizeof(JsonStep));
            steps[len++] = (JsonStep){JSON_TEXT, NULL, object ? "}" : "]", 0};
            steps[len++] = (JsonStep){JSON_BREAK, NULL, NULL, depth};
            /* Pushed last to first, so they pop in order. */
            for (long long i = n - 1; i >= first; i--) {
                if (object && no_class && strcmp(KEYS(current)[i], "_class") == 0) {
                    continue;
                }
                steps = grow(steps, &cap, len + 4, sizeof(JsonStep));
                steps[len++] = (JsonStep){JSON_VALUE, slot_at(ITEMS(current), i), NULL, depth + 1};
                if (object) {
                    steps[len++] = (JsonStep){JSON_KEY, NULL, KEYS(current)[i], 0};
                }
                steps[len++] = (JsonStep){JSON_BREAK, NULL, NULL, depth + 1};
                if (i > first) {
                    steps[len++] = (JsonStep){JSON_TEXT, NULL, ",", 0};
                }
            }
            break;
        }
        }
    }
    free(steps);
}

void code_json_text(CodeValue *out, const CodeValue *v, int flags) {
    TextBuf t = {NULL, 0, 0};
    json_text_render(&t, v, flags);
    finish_text(out, &t, 0);
}

/* All expressions are evaluated before rendering or changing the destination.
 * A single builder replaces per-part strings and repeated concatenation. */
void code_text_parts(CodeValue *out, const CodeValue *const *parts, long long count) {
    /* `"$name"` with `name` a text is that text, character for character:
     * shared, not rebuilt — the usual shape of a computed key. */
    if (count == 1 && parts[0]->tag == CODE_STR) {
        code_copy(out, parts[0]);
        return;
    }
    TextBuf t = {NULL, 0, 0};
    for (long long i = 0; i < count; i++) render_text(&t, parts[i]);
    finish_text(out, &t, 0);
}

/* A program never holds an infinity or NaN: its values are JSON's, which has
 * no way to spell either. An operation whose result would be one fails, as
 * division by zero does. Must match interpreter.rs's `NOT_FINITE`. */
void code_not_finite(void) { fail("the result is not a finite number"); }

static void number_result(CodeValue *out, double n) {
    if (!__builtin_isfinite(n)) {
        code_not_finite();
        return;
    }
    code_number(out, n);
}

/* Operand-type rules below must match ast.rs's `BinOp`/`UnOp` doc comment
 * and interpreter.rs's `apply_binop`/`eval` exactly — this is the compiled
 * side of the same decisions, not an independent design. */

void code_add(CodeValue *out, const CodeValue *a, const CodeValue *b) {
    if (a->tag == CODE_NUMBER && b->tag == CODE_NUMBER) {
        number_result(out, a->number + b->number);
        return;
    }
    if (a->tag == CODE_STR && b->tag == CODE_STR) {
        /* Unlike `code_str`'s literal, a concatenation result is a value
         * this runtime owns, so it gets a refcounted block. Built before
         * `out` is released, because `out` may be one of the operands
         * (`s = s + s`). */
        size_t la = strlen(a->str);
        size_t lb = strlen(b->str);
        char *buf = heap_alloc(la + lb + 1);
        memcpy(buf, a->str, la);
        memcpy(buf + la, b->str, lb);
        buf[la + lb] = '\0';
        code_release(out);
        out->tag = CODE_STR;
        out->heap = 1;
        out->str = buf;
        return;
    }
    /* One array operand is enough: the other is then a single *element* to
     * append or prepend, and only two arrays concatenate. Written as one
     * case rather than three because "how many elements does this operand
     * contribute, and where do they come from" is the only difference —
     * see interpreter.rs's matching arms. */
    if (a->tag == CODE_ARRAY || b->tag == CODE_ARRAY) {
        long long na = (a->tag == CODE_ARRAY) ? LEN(a) : 1;
        long long nb = (b->tag == CODE_ARRAY) ? LEN(b) : 1;
        long long total = na + nb;
        CodeList *list = NULL;
        if (total > 0) {
            list = list_alloc(total, 0);
            void *buf = list + 1;
            for (long long i = 0; i < na; i++) {
                const CodeValue *src = (a->tag == CODE_ARRAY) ? slot_at(ITEMS(a), i) : a;
                code_retain(src);
                *slot_at(buf, i) = *src;
            }
            for (long long i = 0; i < nb; i++) {
                const CodeValue *src = (b->tag == CODE_ARRAY) ? slot_at(ITEMS(b), i) : b;
                code_retain(src);
                *slot_at(buf, na + i) = *src;
            }
        }
        /* Same ordering point as the string case: the elements are already
         * retained, so releasing `out` here can't free anything `buf` now
         * refers to even when `out` was `a` or `b` (`x = x + x`). */
        code_release(out);
        out->tag = CODE_ARRAY;
        out->heap = total > 0;
        out->list = list;
        return;
    }
    /* Two objects merge, the way two arrays concatenate — see
     * interpreter.rs's matching arm for the rule this implements. A field
     * both sides name takes b's value in a's position; b's remaining fields
     * follow in b's own order. Checked *after* the array case above, so one
     * array operand still makes the object a single element rather than
     * something to merge into.
     *
     * `find_field` compares key text, never pointers: two literals spelling
     * the same name are separate objects in read-only data, and a module's
     * keys live in its own storage entirely. Layout and key ownership match
     * `code_object` exactly — one allocation holding
     * `[keys...][values...][characters...]`, with the key characters copied
     * in rather than borrowed from the operand that supplied them.
     *
     * Copied, not borrowed: this used to keep the
     * operand's pointers, on the reasoning that a key's storage outlives the
     * program. That was true while every key was a program literal in
     * read-only data, and stopped being true the day `{ "$name" = v }` began
     * building one at run time — `code_object` started copying then, and
     * this was missed. What it cost: `acc = acc + { "$k" = v }` in a loop
     * left `acc` naming characters inside the literal's block, which the
     * next iteration released, so the merged object's field names were read
     * out of freed memory. It survived on borrowed time, reading bytes that
     * happened not to have been handed out again yet. */
    if (a->tag == CODE_OBJECT && b->tag == CODE_OBJECT) {
        long long total = LEN(a);
        for (long long j = 0; j < LEN(b); j++) {
            if (own_field_of_key(a, KEYS(b)[j]) == NULL) {
                total++;
            }
        }
        CodeList *list = NULL;
        if (total > 0) {
            size_t keys_bytes = (size_t)total * sizeof(const char *);
            size_t chars_bytes = 0;
            for (long long i = 0; i < LEN(a); i++) {
                chars_bytes += KEY_HASH_BYTES + (KEYS(a)[i] ? strlen(KEYS(a)[i]) : 0) + 1;
            }
            for (long long j = 0; j < LEN(b); j++) {
                if (own_field_of_key(a, KEYS(b)[j]) == NULL) {
                    chars_bytes += KEY_HASH_BYTES + (KEYS(b)[j] ? strlen(KEYS(b)[j]) : 0) + 1;
                }
            }
            list = list_alloc(total, keys_bytes + chars_bytes);
            void *value_buf = list + 1;
            const char **key_buf =
                (const char **)((char *)value_buf + (size_t)total * CODE_VALUE_SLOT_SIZE);
            list->keys = key_buf;
            char *chars = (char *)key_buf + keys_bytes;
            long long n = 0;
            for (long long i = 0; i < LEN(a); i++) {
                const CodeValue *override_val = own_field_of_key(b, KEYS(a)[i]);
                const CodeValue *src = override_val ? override_val : slot_at(ITEMS(a), i);
                key_buf[n] = copy_own_key(&chars, KEYS(a)[i]);
                code_retain(src);
                *slot_at(value_buf, n) = *src;
                n++;
            }
            for (long long j = 0; j < LEN(b); j++) {
                if (own_field_of_key(a, KEYS(b)[j]) != NULL) {
                    continue;
                }
                key_buf[n] = copy_own_key(&chars, KEYS(b)[j]);
                const CodeValue *src = slot_at(ITEMS(b), j);
                code_retain(src);
                *slot_at(value_buf, n) = *src;
                n++;
            }
        }
        /* Same ordering point as the two cases above: every value is
         * retained already, so releasing `out` here cannot free anything the
         * new block refers to, even when `out` is `a` or `b` (`x = x + x`). */
        /* No field added: the keys are `a`'s, in `a`'s order — so is the
         * shape. Read before `out` (which may be `a`) is released. */
        long long shape = (total == LEN(a) && a->heap) ? SHAPE_OF(a) : 0;
        code_release(out);
        out->tag = CODE_OBJECT;
        out->heap = total > 0;
        out->list = list;
        if (total > 0) {
            header_of(out->list)->text_length = shape;
        }
        return;
    }
    /* A string on either side makes `+` string concatenation: the other
     * operand is rendered exactly as `code_to_text` (string interpolation)
     * renders it. The array branch above already returned for every
     * string-and-array pairing, and string-and-object stays a type error —
     * both container kinds are excluded here, and null with them, and fall
     * through to `fail_binary`. Mirrors interpreter.rs's `Str`-on-either-side arms. */
    if ((a->tag == CODE_STR || b->tag == CODE_STR)
        && a->tag != CODE_NULL && b->tag != CODE_NULL
        && a->tag != CODE_ARRAY && b->tag != CODE_ARRAY
        && a->tag != CODE_OBJECT && b->tag != CODE_OBJECT) {
        CodeValue ta = {0};
        CodeValue tb = {0};
        code_to_text(&ta, a);
        code_to_text(&tb, b);
        size_t la = strlen(ta.str);
        size_t lb = strlen(tb.str);
        char *buf = heap_alloc(la + lb + 1);
        memcpy(buf, ta.str, la);
        memcpy(buf + la, tb.str, lb);
        buf[la + lb] = '\0';
        code_release(&ta);
        code_release(&tb);
        /* `ta`/`tb` are independent copies, so `buf` holds no reference into
         * the operands — releasing `out` here is safe even when `out` is `a`
         * or `b` (`s = s + 1`), the same ordering point as the cases above. */
        code_release(out);
        out->tag = CODE_STR;
        out->heap = 1;
        out->str = buf;
        return;
    }
    fail_binary("+", a, b);
}

/* ---- A join built once ----------------------------------------------------
 *
 * `a + b + c` with a text in it, compiled as one chain (codegen's
 * `gen_join`) instead of an add per `+` that copies
 * everything to its left again. Each leaf is evaluated where it always was,
 * and each `+` is checked right after its right side, as `code_add` would
 * check it; only the copying waits for the chain's end, where it happens
 * once. A slice in the chain is not copied at all: `code_slice_piece`
 * records where its bytes are in the text it was cut from, which nothing can
 * change before the chain ends (an expression has no side effects).
 */

/* `value[from, to)` (`to` NULL: `value[from, length)`) as a part of a join.
 * A text with finite bounds is a piece: `out` points into `value`'s bytes
 * (`heap` 0, not terminated there) and `*bytes` is how many there are.
 * Anything else is `code_slice`'s or `code_slice_to_end`'s value, failures
 * included, and `*bytes` is -1. */
void code_slice_piece(CodeValue *out, long long *bytes, const CodeValue *value,
                      const CodeValue *from, const CodeValue *to) {
    *bytes = -1;
    if (value->tag == CODE_STR && from->tag == CODE_NUMBER && is_whole(from->number)
        && (!to || (to->tag == CODE_NUMBER && is_whole(to->number)))) {
        double end_at = to ? to->number : (double)text_length(value);
        size_t begin, end;
        text_range(value, from->number, end_at, &begin, &end);
        code_release(out);
        out->tag = CODE_STR;
        out->heap = 0;
        out->str = value->str + begin;
        *bytes = (long long)(end - begin);
        return;
    }
    if (to) {
        code_slice(out, value, from, to);
    } else {
        code_slice_to_end(out, value, from);
    }
}

/* A value of the given kind with nothing in it: what `code_join_check` hands
 * `code_add` in place of the chain so far, whose kind is all a failure's
 * words depend on (`fail_binary`). */
static CodeValue empty_of_kind(int tag) {
    CodeValue v;
    memset(&v, 0, sizeof v);
    v.tag = (CodeTag)tag;
    if (tag == CODE_STR) {
        v.str = "";
    }
    return v;
}

/* One `+` of the chain, checked: `*kind` is the kind (a `CodeTag`) of
 * everything to its left (`first`: there is nothing to the left yet, and
 * `leaf` starts it).
 * Text and text, or text and a number or boolean, stay text with no
 * call; any other pair asks `code_add` itself, on empty stand-ins, so the
 * rules and the words are `code_add`'s own. */
void code_join_check(int *kind, const CodeValue *leaf, int first) {
    if (first) {
        *kind = (int)leaf->tag;
        return;
    }
    int a = *kind, b = (int)leaf->tag;
    int scalar_a = a == CODE_NUMBER || a == CODE_BOOL;
    int scalar_b = b == CODE_NUMBER || b == CODE_BOOL;
    if ((a == CODE_STR && (b == CODE_STR || scalar_b)) || (b == CODE_STR && scalar_a)) {
        *kind = CODE_STR;
        return;
    }
    CodeValue left = empty_of_kind(a);
    CodeValue right = empty_of_kind(b);
    CodeValue sum;
    memset(&sum, 0, sizeof sum);
    code_add(&sum, &left, &right);
    if (!code_failed) {
        *kind = (int)sum.tag;
    }
    code_release(&sum);
}

/* A leaf as a value of its own: a piece copied out, anything else shared. */
static void join_leaf_value(CodeValue *out, const CodeValue *leaf, long long bytes) {
    if (bytes >= 0) {
        str_owned_n(out, leaf->str, (size_t)bytes);
    } else {
        code_copy(out, leaf);
    }
}

/* `parts` joined into one text, in one allocation, written to `out` (which
 * may be one of the parts). A size of -1 is the whole text, or a number,
 * boolean or null to render. */
static void join_build(CodeValue *out, const CodeValue *const *parts, const long long *sizes,
                       long long count) {
    CodeValue *rendered = calloc((size_t)count, sizeof *rendered);
    if (!rendered) {
        code_runtime_error("out of memory");
    }
    size_t total = 0;
    for (long long k = 0; k < count; k++) {
        if (parts[k]->tag != CODE_STR) {
            code_to_text(&rendered[k], parts[k]);
            total += text_length(&rendered[k]);
        } else {
            total += sizes[k] >= 0 ? (size_t)sizes[k] : text_length(parts[k]);
        }
    }
    TextBuf t = {heap_alloc(total + 1), 0, total + 1};
    for (long long k = 0; k < count; k++) {
        const CodeValue *part = parts[k]->tag != CODE_STR ? &rendered[k] : parts[k];
        text_push(&t, part->str,
                  sizes[k] >= 0 && parts[k]->tag == CODE_STR ? (size_t)sizes[k]
                                                             : text_length(part));
    }
    for (long long k = 0; k < count; k++) {
        code_release(&rendered[k]);
    }
    free(rendered);
    finish_text(out, &t, 0);
}

/* A text, number or boolean: what joins a text and leaves a text. */
static int texty(int tag) {
    return tag == CODE_STR || tag == CODE_NUMBER || tag == CODE_BOOL;
}

/* The chain's value, every `+` already checked by `code_join_check`. Left to
 * right as `code_add` would go, but while the value so far is a text, each
 * text, number or boolean joining it is only noted. The text is built
 * in one allocation when the chain ends, or when something else (a list)
 * joins it, which then goes through `code_add` as before. Numbers and
 * booleans are rendered as `code_add` renders them. */
void code_join(CodeValue *out, const CodeValue *const *leaves, const long long *bytes,
               long long count) {
    CodeValue acc;
    memset(&acc, 0, sizeof acc);
    /* The text not built yet: `parts[0..noted)`, `acc` first when it is one
     * of them (it is then kept until the text is built). */
    const CodeValue **parts = malloc((size_t)(count + 1) * sizeof *parts);
    long long *sizes = malloc((size_t)(count + 1) * sizeof *sizes);
    if (!parts || !sizes) {
        code_runtime_error("out of memory");
    }
    long long noted = 0;
    for (long long i = 0; i < count && !code_failed; i++) {
        const CodeValue *leaf = leaves[i];
        if (noted > 0 && texty(leaf->tag)) {
            parts[noted] = leaf;
            sizes[noted++] = bytes[i];
            continue;
        }
        if (i == 0 ? leaf->tag == CODE_STR
                   : (noted == 0 && leaf->tag == CODE_STR && texty(acc.tag))) {
            if (i > 0) {
                parts[noted] = &acc;
                sizes[noted++] = -1;
            }
            parts[noted] = leaf;
            sizes[noted++] = bytes[i];
            continue;
        }
        if (noted > 0) {
            join_build(&acc, parts, sizes, noted);
            noted = 0;
        }
        CodeValue value;
        memset(&value, 0, sizeof value);
        join_leaf_value(&value, leaf, bytes[i]);
        if (i == 0) {
            acc = value;
        } else {
            code_add(&acc, &acc, &value);
            code_release(&value);
        }
    }
    if (noted > 0 && !code_failed) {
        join_build(&acc, parts, sizes, noted);
    }
    free(parts);
    free(sizes);
    code_release(out);
    *out = acc;
}

/* Only generated for a last-element read immediately followed by trimming
 * that same array, inside a loop (no inbound drain between the statements).
 * A shared array keeps its contents until the usual copy/slice finishes. */
void code_take_last(CodeValue *out, CodeValue *array) {
    if (array->tag == CODE_ARRAY && array->heap && header_of(array->list)->rc == 1
        && LEN(array) > 0) {
        code_move(out, slot_at(ITEMS(array), LEN(array) - 1));
        return;
    }
    CodeValue length = {0};
    code_length_of(&length, array);
    if (code_failed) return;
    CodeValue index = {0};
    index.number = length.number - 1;
    code_index(out, array, &index);
}

/* ---- Growing a value nothing else holds -----------------------
 *
 * `xs += x`, `s = s + "…"` and `counts = counts + { k = v }` used to build a
 * whole new value and drop the old one, so growing anything one piece at a
 * time was n² work: 1,000 appends copied half a million slots. Values never
 * change in place — but when the variable being assigned is the only holder
 * of its block (a count of 1), nobody can tell the difference, so the block
 * is grown where it is, with room doubling the way every growable buffer's
 * does — a list's slots, a text's characters, an object's fields, new
 * ones included. Anything else — a shared block, a literal list or object, an
 * operand that is the value itself — takes `code_add`, exactly as before. The idea is Lean's and Koka's reuse of unique cells, done at run
 * time like Swift's `isKnownUniquelyReferenced`.
 *
 * The room a block has is the allocator's own figure, so the header and the
 * module ABI stay as they are. */
#ifdef CODE_WASM
static size_t block_room(void *block) {
    return code_wasm_size_of(block);
}
#else
#if defined(__GLIBC__)
static size_t system_room(void *m) {
    return malloc_usable_size(m);
}
#elif defined(__APPLE__)
static size_t system_room(void *m) {
    return malloc_size(m);
}
#elif defined(_WIN32)
static size_t system_room(void *m) {
    return _msize(m);
}
#else
static size_t system_room(void *m) {
    (void)m;
    return 0; /* unknown: grow by exactly what is needed */
}
#endif
static size_t block_room(void *block) {
    unsigned int cls = ((CodeHeader *)block)->pool_class;
    if (cls & MALLOC_ROOM) {
        return (size_t)(cls & ~MALLOC_ROOM) << 4;
    }
    cls &= POOL_CLASS_MASK;
    if (cls) {
        return (size_t)cls << 4;
    }
    return system_room(block);
}
#endif

/* Whether `v` owns a heap block nothing else holds. */
static int held_alone(const CodeValue *v) {
    return v->heap && header_of(heap_block(v))->rc == 1;
}

/* The block behind `payload`, able to hold `bytes`: unchanged when it has the
 * room, otherwise reallocated at least twice as big. Only for a block held
 * alone — it may move. */
static void *room_to_grow(void *payload, size_t bytes);

static inline void *room_for(void *payload, size_t bytes) {
#ifndef CODE_WASM
    /* The usual case, with no call: a block that already has the room,
     * its size read from its header. */
    unsigned int word = header_of(payload)->pool_class;
    unsigned int cls = word & (word & MALLOC_ROOM ? ~MALLOC_ROOM : POOL_CLASS_MASK);
    if (cls && ((size_t)cls << 4) >= sizeof(CodeHeader) + bytes) {
        return payload;
    }
#endif
    return room_to_grow(payload, bytes);
}

static __attribute__((noinline)) void *room_to_grow(void *payload, size_t bytes) {
    CodeHeader *h = header_of(payload);
    size_t want = sizeof(CodeHeader) + bytes;
    size_t have = block_room(h);
    if (have >= want) {
        return payload;
    }
    size_t next = have * 2 > want ? have * 2 : want;
#ifdef CODE_WASM
    CodeHeader *bigger = realloc(h, next);
#else
    CodeHeader *bigger;
    if (block_class(h) == 0) {
        next = (next + 15) & ~(size_t)15;
        bigger = realloc(h, next);
        if (bigger) {
            bigger->pool_class = malloc_room_mark(next);
        }
    } else {
        bigger = block_new(next);
        if (bigger) {
            unsigned int cls = bigger->pool_class;
            memcpy(bigger, h, have);
            bigger->pool_class = cls;
            block_free(h);
        }
    }
#endif
    if (!bigger) {
        code_runtime_error("out of memory");
    }
    return (char *)bigger + sizeof(CodeHeader);
}

/* `*dst = *dst + *b` for an array: `b`'s elements (or `b` itself) appended. */
static int append_in_place(CodeValue *dst, const CodeValue *b) {
    long long nb = (b->tag == CODE_ARRAY) ? LEN(b) : 1;
    if (nb == 0) {
        return 1;
    }
    long long had = LEN(dst);
    long long total = had + nb;
    CodeList *list;
    if (dst->heap) {
        list = room_for(dst->list, sizeof(CodeList) + (size_t)total * CODE_VALUE_SLOT_SIZE);
    } else {
        /* Empty, so there is nothing to copy — a fresh block with room. */
        long long room = total < 4 ? 4 : total;
        list = list_alloc(room, 0);
    }
    for (long long i = 0; i < nb; i++) {
        const CodeValue *src = (b->tag == CODE_ARRAY) ? slot_at(ITEMS(b), i) : b;
        code_retain(src);
        *slot_at(list + 1, had + i) = *src;
    }
    list->len = total;
    dst->list = list;
    dst->heap = 1;
    return 1;
}

/* `*dst = *dst + *b` for two strings, `dst` held alone or a literal. */
/* How many bytes `v`'s text is. A heap string's is measured once and kept
 * in its header, so appending to a long text one piece at a time does not
 * walk all of it again each time (string_build: ~70% `strlen`). Written
 * only from the program's own thread, like everything else that reads a
 * value the program holds. */
static size_t text_length(const CodeValue *v) {
    if (!v->heap) {
        return strlen(v->str);
    }
    CodeHeader *h = header_of(v->str);
    unsigned long long word = (unsigned long long)h->text_length;
    if (!(word & TEXT_LENGTH_MASK)) {
        word |= strlen(v->str) + 1;
        h->text_length = (long long)word;
    }
    return (size_t)((word & TEXT_LENGTH_MASK) - 1);
}

/* Start by keeping an owned text, or copying a literal once. */
static TextBuf append_buffer(CodeValue *dst) {
    size_t len = text_length(dst);
    if (dst->heap) return (TextBuf){(char *)dst->str, len, text_capacity(dst)};
    size_t cap = len + 64;
    char *buf = heap_alloc(cap);
    memcpy(buf, dst->str, len);
    return (TextBuf){buf, len, cap};
}

static void join_in_place(CodeValue *dst, const CodeValue *b) {
    TextBuf t = append_buffer(dst);
    text_push(&t, b->str, text_length(b));
    finish_text(dst, &t, 1);
}

/* `*dst = *dst + *b` for two objects, `dst` held alone: fields `b` shares
 * with `dst` get their new values where they stand, and fields that are new
 * go on the end — the same answer and the same order `code_add` gives.
 *
 * An object is one block, `[count][value slots][key pointers][key
 * characters]`, and its key pointers point into its own characters. A block
 * that has grown has room in all three: `keys - items` says how many slots
 * and pointers fit, and
 * the characters run in key order, so the last key's end is where the next
 * one goes. When the room runs out the object moves to a block twice the
 * size, its values moved rather than copied. Reports 0 (changing nothing)
 * only when `b` names a field twice, which `code_add` answers its own way. */
static int grow_object_in_place(CodeValue *dst, const CodeValue *b) {
    long long extra = 0;
    size_t extra_chars = 0;
    long long local_positions[16];
    long long *positions = LEN(b) <= 16 ? local_positions : malloc((size_t)LEN(b) * sizeof(long long));
    if (!positions) code_runtime_error("out of memory");
    for (long long j = 0; j < LEN(b); j++) {
        for (long long k = 0; k < j; k++) {
            if (strcmp(KEYS(b)[k], KEYS(b)[j]) == 0) {
                if (positions != local_positions) free(positions);
                return 0;
            }
        }
        positions[j] = field_position(dst, KEYS(b)[j], stored_hash(KEYS(b)[j]));
        if (positions[j] < 0) {
            extra++;
            extra_chars += KEY_HASH_BYTES + strlen(KEYS(b)[j]) + 1;
        }
    }
    /* Positions survive a move, and new keys go on the end, so the index
     * stays right for every key already there: it is set aside here and
     * given the new keys below, or let go when it has no room for them, in
     * which case the next lookup builds one twice the size. Dropping it on
     * every new key made filling an object key by key quadratic. */
    ObjectIndex *index = NULL;
    if (extra > 0) {
        index = object_index(dst);
        if (index) header_of(dst->list)->text_length = index->shape;
        CodeList *base = dst->list;
        size_t block_end = block_room(header_of(base)) - sizeof(CodeHeader);
        /* A literal's keys are the compiler's constant, not in the block
         * (`code_object_literal`): such an object always moves. */
        int shared = (char *)base->keys < (char *)(base + 1)
            || (char *)base->keys >= (char *)base + block_end;
        long long fits = 0;
        long long room = 0;
        char *used = NULL;
        if (!shared) {
            fits = ((char *)base->keys - (char *)(base + 1)) / CODE_VALUE_SLOT_SIZE;
            const char *last = base->keys[base->len - 1];
            used = (char *)last + strlen(last) + 1;
            room = (long long)block_end - (used - (char *)base);
        }
        if (shared || base->len + extra > fits || room < (long long)extra_chars) {
            /* Move to a bigger block: slots, pointers and characters all
             * with room to spare. */
            long long total = base->len + extra;
            long long cap = total < 4 ? 4 : 2 * total;
            size_t chars = 0;
            if (shared) {
                for (long long i = 0; i < base->len; i++) {
                    chars += KEY_HASH_BYTES + strlen(base->keys[i]) + 1;
                }
            } else {
                chars = (size_t)(used - (char *)(base->keys + fits));
            }
            size_t char_room = 2 * (chars + extra_chars) + 16;
            CodeList *moved = heap_alloc(sizeof(CodeList)
                + (size_t)cap * (CODE_VALUE_SLOT_SIZE + sizeof(const char *)) + char_room);
            void *items = moved + 1;
            const char **keys = (const char **)((char *)items + (size_t)cap * CODE_VALUE_SLOT_SIZE);
            char *cursor = (char *)(keys + cap);
            for (long long i = 0; i < base->len; i++) {
                keys[i] = copy_own_key(&cursor, base->keys[i]);
                *slot_at(items, i) = *slot_at(base + 1, i);
            }
            moved->len = base->len;
            moved->keys = keys;
            block_free(header_of(base));
            code_blocks_add(-1);
            dst->list = moved;
        }
    }
    long long n = LEN(dst);
    char *cursor = NULL;
    if (extra > 0) {
        const char *last = KEYS(dst)[n - 1];
        cursor = (char *)last + strlen(last) + 1;
    }
    for (long long j = 0; j < LEN(b); j++) {
        const CodeValue *src = slot_at(ITEMS(b), j);
        CodeValue *slot = positions[j] < 0 ? NULL : slot_at(ITEMS(dst), positions[j]);
        code_retain(src);
        if (slot) {
            code_release(slot);
            *slot = *src;
        } else {
            dst->list->keys[n] = copy_own_key(&cursor, KEYS(b)[j]);
            *slot_at(ITEMS(dst), n) = *src;
            n++;
        }
    }
    if (extra > 0) {
        header_of(dst->list)->text_length = 0; /* a key list of its own now */
    }
    dst->list->len = n;
    if (index && (size_t)n * 4 <= (index->mask + 1) * 3) {
        for (long long i = n - extra; i < n; i++) {
            size_t bucket = stored_hash(KEYS(dst)[i]) & index->mask;
            while (index->positions[bucket]) bucket = (bucket + 1) & index->mask;
            index->positions[bucket] = i + 1;
        }
        index->shape = 0;
        header_of(dst->list)->text_length = (long long)((size_t)index | 1);
    } else if (index) {
        free(index);
        code_blocks_add(-1);
    }
    if (positions != local_positions) free(positions);
    return 1;
}

/* What `name = name + value` and `name += value` compile to. Same answer as
 * `code_add(dst, dst, b)`, which is what it falls back to. */
void code_add_into(CodeValue *dst, const CodeValue *b) {
    /* A Number owns no heap block. Read both payloads before the store,
     * including when the right operand is the destination itself. Keep the
     * same floating-point operation and operand order as code_add. */
    if (dst->tag == CODE_NUMBER && b->tag == CODE_NUMBER) {
        number_result(dst, dst->number + b->number);
        return;
    }
    if (b != dst) {
        if (dst->tag == CODE_ARRAY && (held_alone(dst) || !dst->heap)) {
            if (append_in_place(dst, b)) {
                return;
            }
        }
        if (dst->tag == CODE_STR && b->tag == CODE_STR && (held_alone(dst) || !dst->heap)) {
            join_in_place(dst, b);
            return;
        }
        if (dst->tag == CODE_OBJECT && b->tag == CODE_OBJECT && held_alone(dst)) {
            if (grow_object_in_place(dst, b)) {
                return;
            }
        }
    }
    code_add(dst, dst, b);
}

/* `name += part` where `part` is a temporary of this statement and nothing
 * else holds it: what `code_add_into` then clearing the temporary does,
 * except that one element appended to a list held alone moves in, so
 * neither the retain nor the temporary's release is paid
 * (binary_trees' `level += { … }` and `stack += node.l`). `part` is left
 * zeroed either way. */
void code_add_take(CodeValue *dst, CodeValue *part) {
    if (part != dst && dst->tag == CODE_ARRAY && part->tag != CODE_ARRAY
        && (held_alone(dst) || !dst->heap)) {
        long long had = LEN(dst);
        long long total = had + 1;
        CodeList *list = dst->heap
            ? room_for(dst->list, sizeof(CodeList) + (size_t)total * CODE_VALUE_SLOT_SIZE)
            : list_alloc(4, 0);
        *slot_at(list + 1, had) = *part;
        memset(part, 0, sizeof *part);
        list->len = total;
        dst->list = list;
        dst->heap = 1;
        return;
    }
    code_add_into(dst, part);
    code_clear(part);
}

/* Fused `name += "...$part..."`. Every borrowed part must stay readable
 * until rendering ends. Self-interpolation takes the ordinary render-then-add
 * path, as do shared texts and every non-text destination. */
void code_append_text(CodeValue *dst, const CodeValue *const *parts, long long count) {
    int can_append = dst->tag == CODE_STR && (!dst->heap || held_alone(dst));
    for (long long i = 0; can_append && i < count; i++) {
        if (parts[i] == dst || (parts[i]->tag == CODE_STR && parts[i]->str == dst->str))
            can_append = 0;
    }
    if (can_append) {
        TextBuf t = append_buffer(dst);
        for (long long i = 0; i < count; i++) render_text(&t, parts[i]);
        finish_text(dst, &t, 1);
    } else {
        CodeValue text = {0};
        code_text_parts(&text, parts, count);
        code_add_into(dst, &text);
        code_release(&text);
    }
}

/* What `name = name[from, to)` compiles to — popping a stack, dropping a
 * queue's head: the list cut where it stands when nothing else holds it,
 * the elements outside the range let go, the rest moved to the front. The
 * same answer as `code_slice`, which everything else (a shared list, a
 * string, a wrong kind) still goes to. */
void code_slice_into(CodeValue *dst, const CodeValue *from, const CodeValue *to) {
    if (dst->tag == CODE_ARRAY && held_alone(dst) && is_bound(from) && is_bound(to)) {
        double len = (double)LEN(dst);
        double lo = from->number < 0 ? 0 : (from->number > len ? len : from->number);
        double hi = to->number < 0 ? 0 : (to->number > len ? len : to->number);
        long long start = (long long)lo;
        long long stop = (long long)hi;
        if (start < stop) {
            for (long long i = 0; i < start; i++) {
                code_release(slot_at(ITEMS(dst), i));
            }
            for (long long i = stop; i < LEN(dst); i++) {
                code_release(slot_at(ITEMS(dst), i));
            }
            if (start > 0) {
                memmove(ITEMS(dst), slot_at(ITEMS(dst), start),
                        (size_t)(stop - start) * CODE_VALUE_SLOT_SIZE);
            }
            dst->list->len = stop - start;
            return;
        }
        /* Empty: an empty list owns no block. */
        CodeValue empty;
        memset(&empty, 0, sizeof empty);
        code_array(&empty, NULL, 0);
        code_move(dst, &empty);
        return;
    }
    CodeValue cut;
    memset(&cut, 0, sizeof cut);
    code_slice(&cut, dst, from, to);
    if (code_failed) {
        return; /* `cut` was never written, and `dst` keeps its value */
    }
    code_move(dst, &cut);
}

/* `name = name[0, length - 1)`, popping a stack: the last element let go
 * where it stands when nothing else holds the list. Anything else — a
 * shared list, one or no elements, a text, a wrong kind — is the statement
 * as written: `length`, then `code_slice_into`, the same answer and the
 * same failure. */
void code_drop_last(CodeValue *dst) {
    if (dst->tag == CODE_ARRAY && held_alone(dst) && LEN(dst) > 1) {
        code_release(slot_at(ITEMS(dst), LEN(dst) - 1));
        dst->list->len -= 1;
        return;
    }
    CodeValue to;
    memset(&to, 0, sizeof to);
    code_length_of(&to, dst);
    if (code_failed) {
        return;
    }
    CodeValue from;
    memset(&from, 0, sizeof from);
    code_number(&from, 0);
    code_number(&to, to.number - 1);
    code_slice_into(dst, &from, &to);
}

/* `fishes[5].x = v`: the part of `*target` at `keys` (a slot buffer, one key
 * per step) replaced by `*value`. What `Expr::SetAt` compiles to, and the
 * same rules as interpreter.rs's `set_at`, messages included.
 *
 * Each level on the way down is made the target's own first (`own_level`):
 * held alone, it is changed where it stands; held by anything else too, that
 * one level is copied and the other holder keeps the old one. `value` is
 * held before any of that, so `xs[0] = xs` copies `xs` rather than putting it
 * inside itself. On a failure nothing has visibly changed: a level copied on
 * the way down has the same contents as the one it replaced. */
static void own_level(CodeValue *v) {
    void *block = v->heap ? heap_block(v) : NULL;
    if (!block || header_of(block)->rc == 1) {
        return;
    }
    CodeValue copy;
    memset(&copy, 0, sizeof copy);
    if (v->tag == CODE_ARRAY) {
        code_array(&copy, ITEMS(v), LEN(v));
    } else {
        build_object(&copy, KEYS(v), ITEMS(v), LEN(v), 1);
        header_of(copy.list)->text_length = SHAPE_OF(v); /* the same keys, in the same order */
    }
    code_release(v);
    *v = copy;
}

/* Where field `key` is in object `current`, or -1, for step `step` of a part
 * write (the arguments are `code_set_at`'s). */
static long long part_field(const CodeValue *current, const CodeValue *key, long long step,
                            const long long *hashes, const long long *guesses,
                            const void *const *shapes, const long long *slots) {
    if (shapes[step] && current->heap && SHAPE_OF(current) == (long long)(size_t)shapes[step]) {
        /* Built the way the program builds it: the slot is known. */
        return slots[step];
    }
    unsigned int hash = (hashes[step] >> 32) ? (unsigned int)hashes[step] : key_hash(key->str);
    long long at = guesses[step];
    if (at < LEN(current) && stored_hash(KEYS(current)[at]) == hash
        && strcmp(KEYS(current)[at], key->str) == 0) {
        return at;
    }
    return field_position(current, key->str, hash);
}

/* `keys` points at each step's key where it already is. `hashes[step]` is
 * a literal field name's hash with bit 32 set, or 0 for a key known only
 * when the program runs; `guesses` is this assignment's own memory of where
 * each field was last (see `code_field_ref`). `shapes[step]`, when not 0, is
 * the shape the compiler expects the object at that step to have, and
 * `slots[step]` the field's slot in it. */
void code_set_at(CodeValue *target, const CodeValue *const *keys, long long count,
                 const CodeValue *value, const long long *hashes, long long *guesses,
                 const void *const *shapes, const long long *slots) {
    char msg[320];
    CodeValue v = *value;
    code_retain(&v);
    CodeValue *current = target;
    for (long long step = 0; step < count; step++) {
        const CodeValue *key = keys[step];
        if (current->tag == CODE_ARRAY) {
            if (key->tag != CODE_NUMBER) {
                snprintf(msg, sizeof msg,
                         "cannot set an array element by %s %s — an array's index is a number",
                         article_for(key), type_name(key));
                goto failed;
            }
            long long at = (long long)key->number;
            if (!((double)at == key->number && at >= 0 && at < LEN(current))) {
                snprintf(msg, sizeof msg,
                         "cannot set that element — an index to set is a whole number below the "
                         "array's length, %lld",
                         LEN(current));
                goto failed;
            }
            own_level(current);
            current = slot_at(ITEMS(current), at);
        } else if (current->tag == CODE_OBJECT) {
            if (key->tag != CODE_STR) {
                snprintf(msg, sizeof msg,
                         "cannot set an object field by %s %s — a field is named by a string",
                         article_for(key), type_name(key));
                goto failed;
            }
            long long at = part_field(current, key, step, hashes, guesses, shapes, slots);
            if (at < 0) {
                if (step + 1 < count) {
                    snprintf(msg, sizeof msg,
                             "cannot set inside field '%s' — the object has no such field",
                             key->str);
                    goto failed;
                }
                /* A new field goes on the end, the way a merge adds one. */
                own_level(current);
                CodeValue one;
                memset(&one, 0, sizeof one);
                const char *name = key->str;
                code_object(&one, &name, &v, 1);
                code_add_into(current, &one);
                code_release(&one);
                code_release(&v);
                return;
            }
            guesses[step] = at;
            own_level(current);
            current = slot_at(ITEMS(current), at);
        } else {
            snprintf(msg, sizeof msg,
                     "cannot set a part of %s %s — only an array's elements and an object's "
                     "fields can be set",
                     article_for(current), type_name(current));
            goto failed;
        }
    }
    code_release(current);
    *current = v;
    return;
failed:
    code_release(&v);
    fail(msg);
}

/* `name[k]… += value` (or `name[k]… = name[k]… + value`) where every step
 * leads to a part that is there: each level made the target's own on the
 * way down, as `code_set_at` does, and the part grown where it stands by
 * `code_add_into`. Building the sum and setting it instead copied the part
 * every time — `groups[key] += [item]` one item at a time was n² work.
 * `value` is held first, so `xs[0] += xs` copies `xs` rather than growing
 * something inside itself. Answers 0, having changed nothing anyone can
 * see, when a step is missing or of the wrong kind: the caller then runs
 * the statement as written, which gives that case its own answer or error.
 * Same arguments as `code_set_at`. */
int code_add_at(CodeValue *target, const CodeValue *const *keys, long long count,
                const CodeValue *value, const long long *hashes, long long *guesses,
                const void *const *shapes, const long long *slots) {
    CodeValue v = *value;
    code_retain(&v);
    CodeValue *current = target;
    for (long long step = 0; step < count; step++) {
        const CodeValue *key = keys[step];
        long long at;
        if (current->tag == CODE_ARRAY && key->tag == CODE_NUMBER) {
            at = (long long)key->number;
            if (!((double)at == key->number && at >= 0 && at < LEN(current))) at = -1;
        } else if (current->tag == CODE_OBJECT && key->tag == CODE_STR) {
            at = part_field(current, key, step, hashes, guesses, shapes, slots);
            if (at >= 0) guesses[step] = at;
        } else {
            at = -1;
        }
        if (at < 0) {
            code_release(&v);
            return 0;
        }
        own_level(current);
        current = slot_at(ITEMS(current), at);
    }
    code_add_into(current, &v);
    code_release(&v);
    return 1;
}

/* `name = name + { key = value }`, one field: what `code_add_into` with that
 * one-field object answers, without building the object. An object held
 * alone gets the field where it stands, as `code_set_at` sets a last step —
 * and as `grow_object_in_place` would. Anything else, a shared object
 * included, builds the object and adds it as before. Same arguments as
 * `code_set_at`, with one key. */
void code_add_field(CodeValue *target, const CodeValue *const *keys, long long count,
                    const CodeValue *value, const long long *hashes, long long *guesses,
                    const void *const *shapes, const long long *slots) {
    const CodeValue *key = keys[0];
    if (key->tag != CODE_STR) {
        char msg[128];
        snprintf(msg, sizeof msg, "a field is named by a string, found %s %s",
                 article_for(key), type_name(key));
        fail(msg);
        return;
    }
    if (count == 1 && target->tag == CODE_OBJECT && held_alone(target)) {
        code_set_at(target, keys, 1, value, hashes, guesses, shapes, slots);
        return;
    }
    CodeValue one;
    memset(&one, 0, sizeof one);
    const char *name = key->str;
    code_object(&one, &name, (void *)value, 1);
    code_add_into(target, &one);
    code_release(&one);
}

/* Every failing branch below leaves `out` exactly as it found it, rather than
 * writing a placeholder. That is safe and deliberate: `out` is either a
 * zero-initialized slot or still holds its previous value, so it is a valid
 * `CodeValue` that the frame's cleanup sweep can release exactly once — and
 * writing null instead would have to reason about `out` aliasing `a` or `b`
 * (`x = x / x`) for no gain, since the caller branches away without reading
 * it. */
void code_sub(CodeValue *out, const CodeValue *a, const CodeValue *b) {
    if (a->tag == CODE_NUMBER && b->tag == CODE_NUMBER) {
        number_result(out, a->number - b->number);
        return;
    }
    fail_binary("-", a, b);
}

void code_mul(CodeValue *out, const CodeValue *a, const CodeValue *b) {
    if (a->tag == CODE_NUMBER && b->tag == CODE_NUMBER) {
        number_result(out, a->number * b->number);
        return;
    }
    fail_binary("*", a, b);
}

void code_div(CodeValue *out, const CodeValue *a, const CodeValue *b) {
    if (a->tag == CODE_NUMBER && b->tag == CODE_NUMBER) {
        if (b->number == 0.0) {
            /* Not Infinity: the value model is JSON, which has no way to
             * represent that (see ast.rs's BinOp doc comment). */
            fail("division by zero");
            return;
        }
        number_result(out, a->number / b->number);
        return;
    }
    fail_binary("/", a, b);
}

/* The number in `v`, for an operator whose operands must both be numbers
 * (`-`, `*`, `/`, `<` and the rest of ordering): what lets codegen do the
 * arithmetic itself when it already holds the other side as a plain number,
 * instead of boxing that number to call `code_mul`. `other` is
 * the operand on the other side, or NULL for one codegen knows is a number;
 * `v_on_left` says which side `v` is, so the message is `code_mul`'s,
 * operands in the order written. The 0 on failure is not an answer: the
 * caller checks `code_failed` first. */
double code_operand_number(const CodeValue *v, const CodeValue *other, int v_on_left,
                           const char *op) {
    if (v->tag == CODE_NUMBER) {
        return v->number;
    }
    CodeValue number;
    memset(&number, 0, sizeof number);
    number.tag = CODE_NUMBER;
    const CodeValue *rest = other ? other : &number;
    fail_binary(op, v_on_left ? v : rest, v_on_left ? rest : v);
    return 0;
}

void code_neg(CodeValue *out, const CodeValue *a) {
    if (a->tag == CODE_NUMBER) {
        code_number(out, -a->number);
        return;
    }
    char msg[96];
    snprintf(msg, sizeof msg, "cannot negate %s %s", article_for(a), type_name(a));
    fail(msg);
}

void code_not(CodeValue *out, const CodeValue *a) {
    if (a->tag == CODE_BOOL) {
        code_bool(out, !a->boolean);
        return;
    }
    fail_operand("'not' requires a boolean", a);
}

/* `expr is ClassName` — the type test (see ast.rs's `Expr::Is`): 1 when
 * `a` is an object whose `"_class"` field holds the string `name`, 0 for
 * everything else. Total by design — a missing `_class` or a non-object
 * operand simply answers 0, mirroring how `find_field` reports absence as
 * null and equality turns that into false. Must match interpreter.rs's
 * `Expr::Is` arm exactly. */
/* `x is String` and its five siblings. The kinds are exactly `CodeTag`, so
 * this is one integer compare — codegen passes the tag rather than a name,
 * since which six exist is settled at compile time and a string comparison
 * would be answering a question nobody asked. A particle is an Object, so
 * `p ∈ Object` and `p ∈ Reply` are both true of the same value. */
int code_is_kind(const CodeValue *a, int tag) {
    return a->tag == (CodeTag)tag ? 1 : 0;
}

int code_is_particle(const CodeValue *a, const char *name) {
    if (a->tag != CODE_OBJECT) {
        return 0;
    }
    const CodeValue *class_val = find_field(a, "_class");
    if (!class_val || class_val->tag != CODE_STR) {
        return 0;
    }
    return strcmp(class_val->str, name) == 0 ? 1 : 0;
}

static int is_failure(const CodeValue *v) { return code_is_particle(v, "Exception"); }

/* Whether the particle's class is one of `names`, each between two newlines. */
long long code_class_among(const CodeValue *v, const char *names) {
    const char *class = text_of(v, "_class");
    size_t length = class ? strlen(class) : 0;
    for (const char *at = names; length && (at = strstr(at, class)); at++) {
        if (at[-1] == '\n' && at[length] == '\n') {
            return 1;
        }
    }
    return 0;
}

/* The particle's class name hashed the way `key_hash` hashes a key, or 0
 * for anything that is not a particle. `_code_dispatch_this` switches on it
 * (codegen.rs's `gen_dispatch_chain`), so finding a handler is one switch
 * and one compare however many handlers a program has. The class is nearly
 * always the first key, which is looked at before the search. */
unsigned int code_class_hash(const CodeValue *p) {
    if (p->tag != CODE_OBJECT) {
        return 0;
    }
    const CodeValue *class_val = LEN(p) > 0 && strcmp(KEYS(p)[0], "_class") == 0
                                     ? slot_at(ITEMS(p), 0)
                                     : find_field(p, "_class");
    if (!class_val || class_val->tag != CODE_STR) {
        return 0;
    }
    return key_hash(class_val->str);
}

/* ---- `∈` a data type ---------------------------------------
 *
 * A type is a set of values, described by the compiler as a graph of these
 * nodes (`codegen.rs`'s `type_node`): a type that contains itself — an
 * element whose children are elements — points back at its own node. Not in
 * `code_abi.h`: only generated code asks. Must answer as `types.rs`'s
 * `Types::contains` does: null is in `Null` and `Any` only, and a field left
 * out is one that holds null. */
enum {
    CODE_TYPE_ANY,
    CODE_TYPE_KIND,   /* `number` is the tag */
    CODE_TYPE_STR,    /* `text` is the value */
    CODE_TYPE_NUMBER, /* `number` is the value */
    CODE_TYPE_BOOL,   /* `number` is 0 or 1 */
    CODE_TYPE_UNION,  /* `count` members in `children` */
    CODE_TYPE_ARRAY_OF,
    CODE_TYPE_OBJECT_OF, /* `children[0]` is the element's type */
    CODE_TYPE_FIELDS, /* `count` fields: `names`, `children`; no others */
    CODE_TYPE_OPEN,   /* the same, and others allowed */
    CODE_TYPE_CLASS   /* a particle whose `_class` is `text` */
};

typedef struct CodeTypeNode {
    int op;
    int count;
    const struct CodeTypeNode *const *children;
    const char *const *names;
    const char *text;
    double number;
} CodeTypeNode;

static int type_holds(const CodeValue *v, const CodeTypeNode *t) {
    static const CodeValue absent = {.tag = CODE_NULL};
    long long next = 0, there = 0;
    switch (t->op) {
    case CODE_TYPE_ANY:
        return 1;
    case CODE_TYPE_KIND:
        return v->tag == (CodeTag)(int)t->number;
    case CODE_TYPE_STR:
        return v->tag == CODE_STR && strcmp(v->str, t->text) == 0;
    case CODE_TYPE_NUMBER:
        return v->tag == CODE_NUMBER && v->number == t->number;
    case CODE_TYPE_BOOL:
        return v->tag == CODE_BOOL && (v->boolean != 0) == (t->number != 0);
    case CODE_TYPE_UNION:
        for (int i = 0; i < t->count; i++) {
            if (type_holds(v, t->children[i])) {
                return 1;
            }
        }
        return 0;
    case CODE_TYPE_ARRAY_OF:
    case CODE_TYPE_OBJECT_OF: {
        CodeTag tag = t->op == CODE_TYPE_ARRAY_OF ? CODE_ARRAY : CODE_OBJECT;
        if (v->tag != tag) {
            return 0;
        }
        for (long long i = 0; i < LEN(v); i++) {
            if (!type_holds(slot_at(ITEMS(v), i), t->children[0])) {
                return 0;
            }
        }
        return 1;
    }
    case CODE_TYPE_FIELDS:
    case CODE_TYPE_OPEN:
        if (v->tag != CODE_OBJECT) {
            return 0;
        }
        /* A field left out is null, and fits what admits null. The fields are
         * most often in the label's own order, so each is looked for first
         * where the last one was found. */
        for (int f = 0; f < t->count; f++) {
            const char *name = t->names[f];
            const CodeValue *part = NULL;
            if (next < LEN(v) && strcmp(KEYS(v)[next], name) == 0) {
                part = slot_at(ITEMS(v), next++);
            } else {
                part = find_field(v, name);
                next = part ? part - slot_at(ITEMS(v), 0) + 1 : next;
            }
            there += part != NULL;
            if (!type_holds(part ? part : &absent, t->children[f])) {
                return 0;
            }
        }
        /* A closed label names every field there may be, and a particle's
         * class is what it is, not one of them. */
        if (t->op == CODE_TYPE_OPEN || there == LEN(v)) {
            return 1;
        }
        for (long long i = 0; i < LEN(v); i++) {
            const char *key = KEYS(v)[i];
            int named = strcmp(key, "_class") == 0;
            for (int f = 0; f < t->count && !named; f++) {
                named = strcmp(t->names[f], key) == 0;
            }
            if (!named) {
                return 0;
            }
        }
        return 1;
    case CODE_TYPE_CLASS:
        return code_is_particle(v, t->text);
    default:
        return 0;
    }
}

int code_is_type(const CodeValue *v, const CodeTypeNode *t) {
    return type_holds(v, t);
}

/* The part of `t` that says what is inside `v`: the only list, or object,
 * among what it may be. NULL when none does, or several. */
static const CodeTypeNode *type_inside(const CodeValue *v, const CodeTypeNode *t) {
    const CodeTypeNode *fit = NULL;
    switch (t->op) {
    case CODE_TYPE_UNION:
        for (int i = 0; i < t->count; i++) {
            const CodeTypeNode *one = type_inside(v, t->children[i]);
            if (one && fit) {
                return NULL;
            }
            fit = one ? one : fit;
        }
        return fit;
    case CODE_TYPE_ARRAY_OF:
        return v->tag == CODE_ARRAY ? t : NULL;
    case CODE_TYPE_OBJECT_OF:
    case CODE_TYPE_FIELDS:
    case CODE_TYPE_OPEN:
        return v->tag == CODE_OBJECT ? t : NULL;
    default:
        return NULL;
    }
}

/* Where in `v`, which is not in `t`, it goes wrong, in the words of
 * `types.rs`'s `Types::fault`: the way in from `field` (`field_len` bytes),
 * and what is there. NULL when `v` itself is what does not fit. Only a
 * refusal asks. */
static const char *type_fault(const CodeValue *v, const CodeTypeNode *t, const char *field,
                              size_t field_len) {
    static const CodeValue absent = {.tag = CODE_NULL};
    static char *path = NULL, *said = NULL;
    static size_t path_cap = 0, said_cap = 0;
    size_t len = field_len;
    int found = 0;
    path = grow(path, &path_cap, len + 1, 1);
    memcpy(path, field, len);
    path[len] = '\0';
    while ((t = type_inside(v, t)) != NULL) {
        const CodeValue *part = NULL;
        const char *name = NULL;
        long long at = 0;
        if (t->op == CODE_TYPE_ARRAY_OF || t->op == CODE_TYPE_OBJECT_OF) {
            while (at < LEN(v) && type_holds(slot_at(ITEMS(v), at), t->children[0])) {
                at++;
            }
            if (at == LEN(v)) {
                break;
            }
            part = slot_at(ITEMS(v), at);
            name = t->op == CODE_TYPE_OBJECT_OF ? KEYS(v)[at] : NULL;
            t = t->children[0];
        } else {
            for (int f = 0; f < t->count && !part; f++) {
                const CodeValue *given = find_field(v, t->names[f]);
                given = given ? given : &absent;
                if (!type_holds(given, t->children[f])) {
                    part = given;
                    name = t->names[f];
                    at = f;
                }
            }
            for (long long i = 0; !part && i < LEN(v); i++) {
                int named = strcmp(KEYS(v)[i], "_class") == 0;
                for (int f = 0; f < t->count && !named; f++) {
                    named = strcmp(t->names[f], KEYS(v)[i]) == 0;
                }
                if (!named) {
                    size_t need = len + strlen(KEYS(v)[i]) + 64;
                    said = grow(said, &said_cap, need, 1);
                    snprintf(said, need, "'%s' has a field '%s', which it does not name", path,
                             KEYS(v)[i]);
                    return said;
                }
            }
            if (!part) {
                break;
            }
            t = t->children[at];
        }
        size_t need = len + (name ? strlen(name) : 24) + 4;
        path = grow(path, &path_cap, need, 1);
        if (name) {
            snprintf(path + len, need - len, ".%s", name);
        } else {
            snprintf(path + len, need - len, "[%lld]", at);
        }
        len += strlen(path + len);
        v = part;
        found = 1;
    }
    if (!found) {
        return NULL;
    }
    size_t need = len + 64;
    said = grow(said, &said_cap, need, 1);
    if (v->tag == CODE_NULL) {
        snprintf(said, need, "'%s' is missing", path);
    } else {
        snprintf(said, need, "'%s' holds a %s", path, type_name(v));
    }
    return said;
}

/* The answer of a taker that `asks` for a field in `t` and is given `v`. */
static void refuse_part(CodeValue *out, const CodeValue *v, const CodeTypeNode *t,
                        const char *asks, const char *field, size_t quoted) {
    static char *message = NULL;
    static size_t cap = 0;
    const char *fault = v->tag == CODE_NULL ? NULL : type_fault(v, t, field, quoted);
    size_t need = strlen(asks) + (fault ? strlen(fault) : 0) + 64;
    message = grow(message, &cap, need, 1);
    if (v->tag == CODE_NULL) {
        snprintf(message, need, "%s, and the particle has none", asks);
    } else if (fault) {
        snprintf(message, need, "%s, and %s", asks, fault);
    } else {
        snprintf(message, need, "%s, and the %s it is given is not one", asks, type_name(v));
    }
    code_refuse_handler(out, message);
}

/* The first field of the object `v` that `t` does not name, its class aside. */
static const char *unnamed_field(const CodeValue *v, const CodeTypeNode *t) {
    int next = 0;
    for (long long i = 0; i < LEN(v); i++) {
        const char *key = KEYS(v)[i];
        /* Most often in the list's own order. */
        if (next < t->count && strcmp(t->names[next], key) == 0) {
            next++;
            continue;
        }
        int named = strcmp(key, "_class") == 0;
        for (int f = 0; f < t->count && !named; f++) {
            named = strcmp(t->names[f], key) == 0;
            next = named ? f + 1 : next;
        }
        if (!named) {
            return key;
        }
    }
    return NULL;
}

/* The answer of a `taker`, `handler 'Class'`, that is given a `field` its list
 * does not name: `entry.rs`'s `takes_no`. */
static void refuse_field(CodeValue *out, const char *taker, const char *field) {
    static char *message = NULL;
    static size_t cap = 0;
    size_t need = strlen(taker) + strlen(field) + 32;
    message = grow(message, &cap, need, 1);
    snprintf(message, need, "%s takes no field '%s'", taker, field);
    code_refuse_handler(out, message);
}

/* What a module answered `particle`, against its contract: one that is not what
 * it says is replaced by an Exception. Each row of `table` is six pointers: the
 * class sent, the class answered (NULL for any other one), the type of its
 * fields, what is said of each that is not in it (`entry.rs`'s `broken`), who
 * answers, `'Upper' of module 'strings'`, and the classes it says it does,
 * `UpperResult`. Must match `entry.rs`'s `Answered::fault`. */
void code_module_answers(CodeValue *answer, const CodeValue *particle, const void *const *table,
                         int count) {
    static const CodeValue absent = {.tag = CODE_NULL};
    const CodeValue *sent = particle->tag == CODE_OBJECT ? find_field(particle, "_class") : NULL;
    const char *class = sent && sent->tag == CODE_STR ? sent->str : "";
    const CodeValue *has = answer->tag == CODE_OBJECT ? find_field(answer, "_class") : NULL;
    const char *named = has && has->tag == CODE_STR ? has->str : NULL;
    if (named && strcmp(named, "Exception") == 0) {
        return;
    }
    static char *message = NULL;
    static size_t cap = 0;
    const char *who = NULL;
    const char *says = NULL;
    const char *fault = NULL;
    for (int i = 0; i < count; i++, table += 6) {
        if (strcmp(table[0], class) != 0) {
            continue;
        }
        who = table[4];
        says = table[5];
        if (!table[1] && named) {
            return;
        }
        if (!named || strcmp(table[1], named) != 0) {
            continue;
        }
        const CodeTypeNode *t = table[2];
        const char *const *broken = table[3];
        for (int f = 0; f < t->count && !fault; f++) {
            const CodeValue *part = find_field(answer, t->names[f]);
            fault = type_holds(part ? part : &absent, t->children[f]) ? NULL : broken[f];
        }
        const char *more = t->op == CODE_TYPE_FIELDS && !fault ? unnamed_field(answer, t) : NULL;
        if (!fault && !more) {
            return;
        }
        if (more) {
            size_t need = strlen(who) + strlen(more) + 64;
            message = grow(message, &cap, need, 1);
            snprintf(message, need, "%s answered '%s', a field its contract does not have", who,
                     more);
            fault = message;
        }
        break;
    }
    if (!who) {
        return;
    }
    if (!fault) {
        size_t need = strlen(who) + strlen(says) + (named ? strlen(named) : 0) + 64;
        message = grow(message, &cap, need, 1);
        if (named) {
            snprintf(message, need, "%s answered '%s', and its contract says %s", who, named, says);
        } else {
            snprintf(message, need, "%s answered no particle", who);
        }
        fault = message;
    }
    /* Lets go of the answer itself, as every write to a slot does. */
    code_refuse_handler(answer, fault);
}

/* Whoever `particle` was sent to had nothing to say to it: `out` is the
 * Exception that says so. Must match interpreter.rs's `Stmt::Emit`. */
void code_no_answer(CodeValue *out, const CodeValue *particle, const char *from) {
    static char *message = NULL;
    static size_t cap = 0;
    const CodeValue *named = particle->tag == CODE_OBJECT ? find_field(particle, "_class") : NULL;
    const char *class = named && named->tag == CODE_STR ? named->str : "";
    size_t need = strlen(class) + strlen(from) + 32;
    message = grow(message, &cap, need, 1);
    snprintf(message, need, "'%s' got no answer from %s", class, from);
    code_refuse_handler(out, message);
}

/* A handler's field list is the type of what it takes: whether `v`, given for
 * one of its labelled fields, is in the label. When it is not, `out` is the
 * handler's answer, an Exception, and its body does not run. `asks` is
 * `entry.rs`'s; must end it as interpreter.rs's `not_taken` does. */
int code_handler_takes(CodeValue *out, const CodeValue *v, const CodeTypeNode *t,
                       const char *asks) {
    if (type_holds(v, t)) {
        return 1;
    }
    /* `asks` is `handler 'Class' takes 'field' ∈ …`: past the third quote. */
    const char *field = asks;
    for (int quotes = 0; *field && quotes < 3; field++) {
        quotes += *field == '\'';
    }
    size_t quoted = 0;
    while (field[quoted] && field[quoted] != '\'') {
        quoted++;
    }
    refuse_part(out, v, t, asks, field, quoted);
    return 0;
}

/* What a failed `v` says of itself: the message of an Exception, or NULL. */
static const char *failed_with(const CodeValue *v) {
    if (!v || !code_is_particle(v, "Exception")) {
        return NULL;
    }
    const CodeValue *message = find_field(v, "message");
    return message && message->tag == CODE_STR ? message->str : NULL;
}

/* A label holds for what is given to a name, a part of one or a field too:
 * whether `v` is in it. When it is not, that is this statement's error.
 * `says` is `'place' expects …`, and `answer`, or NULL, is what a `get { … }`
 * list is read from. The words are held.rs's `refusal`. */
int code_held(const CodeValue *v, const CodeTypeNode *t, const char *says, const char *named,
              const CodeValue *answer) {
    if (type_holds(v, t)) {
        return 1;
    }
    static char *message = NULL;
    static size_t cap = 0;
    const char *failed = failed_with(answer);
    const char *how = failed ? "and the answer is an Exception: " : NULL;
    if (!failed && (failed = failed_with(v)) != NULL) {
        how = "and it is given an Exception: ";
    }
    if (!failed && v->tag != CODE_NULL && (failed = type_fault(v, t, named, strlen(named)))) {
        how = "and ";
    }
    size_t need = strlen(says) + (failed ? strlen(failed) : 0) + 64;
    message = grow(message, &cap, need, 1);
    if (failed) {
        snprintf(message, need, "%s, %s%s", says, how, failed);
    } else if (v->tag == CODE_NULL) {
        snprintf(message, need, "%s, and it is given null", says);
    } else {
        snprintf(message, need, "%s, and the %s it is given is not one", says, type_name(v));
    }
    fail(message);
    return 0;
}

/* A handler's list without `…` names every field there may be: whether `v`
 * has none but those of `t`. When it has, `out` is the handler's answer. */
int code_handler_names(CodeValue *out, const CodeValue *v, const CodeTypeNode *t,
                       const char *handler) {
    static char *taker = NULL;
    static size_t cap = 0;
    const char *more = v->tag == CODE_OBJECT ? unnamed_field(v, t) : NULL;
    if (!more) {
        return 1;
    }
    size_t need = strlen(handler) + 16;
    taker = grow(taker, &cap, need, 1);
    snprintf(taker, need, "handler '%s'", handler);
    refuse_field(out, taker, more);
    return 0;
}

/* What the module of an alias takes, by its contract, of a particle sent to
 * it as it came: `table` has four pointers for each class, its name, the type
 * of what it takes, what it says of each field it asks for, and its own name
 * in a sentence. A class it does not list is the module's to answer. The
 * words are `code_handler_takes`' and `code_handler_names`'. */
int code_module_takes(CodeValue *out, const CodeValue *v, const void *const *table, int count) {
    static const CodeValue absent = {.tag = CODE_NULL};
    const CodeValue *class = v->tag == CODE_OBJECT ? find_field(v, "_class") : NULL;
    if (!class || class->tag != CODE_STR) {
        return 1;
    }
    for (int i = 0; i < count; i++, table += 4) {
        if (strcmp(table[0], class->str) != 0) {
            continue;
        }
        const CodeTypeNode *t = table[1];
        const char *const *asks = table[2];
        for (int f = 0; f < t->count; f++) {
            const CodeValue *part = find_field(v, t->names[f]);
            part = part ? part : &absent;
            if (!type_holds(part, t->children[f])) {
                refuse_part(out, part, t->children[f], asks[f], t->names[f],
                            strlen(t->names[f]));
                return 0;
            }
        }
        const char *more = t->op == CODE_TYPE_FIELDS ? unnamed_field(v, t) : NULL;
        if (more) {
            refuse_field(out, table[3], more);
            return 0;
        }
        return 1;
    }
    return 1;
}

/* Used by `and`/`or`/`if` codegen to check an operand is actually a bool
 * before branching on it. `requirement` is the whole clause, not just the
 * operator name — `if` is not an operator and wants "if requires a boolean",
 * not "'if' requires booleans". codegen.rs passes exactly what
 * interpreter.rs's matching arm formats. */
int code_bool_value(const CodeValue *v, const char *requirement) {
    if (v->tag != CODE_BOOL) {
        fail_operand(requirement, v);
        return 0;
    }
    return v->boolean;
}

/* Deep structural equality, matching Rust's derived `PartialEq` on `Value`
 * exactly — objects included, which compare by field name rather than by
 * position (see value.rs's `PartialEq`). Used for `==`/`!=`,
 * which (unlike every other operator here) are well-defined for *any* two
 * values, including mismatched kinds — never calls code_runtime_error. */
typedef struct {
    const CodeValue *a;
    const CodeValue *b;
} Pair;

static Pair *pending = NULL; /* value pairs still to compare */
static size_t pending_cap = 0;

int code_values_equal(const CodeValue *a, const CodeValue *b) {
    size_t len = 0;
    pending = grow(pending, &pending_cap, len + 1, sizeof(Pair));
    pending[len].a = a;
    pending[len].b = b;
    len++;

    while (len > 0) {
        Pair pair = pending[--len];
        const CodeValue *x = pair.a;
        const CodeValue *y = pair.b;
        if (x->tag != y->tag) {
            return 0;
        }
        switch (x->tag) {
        case CODE_NUMBER:
            if (x->number != y->number) {
                return 0;
            }
            break;
        case CODE_STR:
            /* A shared text is the same bytes: nothing to read. */
            if (x->str != y->str && strcmp(x->str, y->str) != 0) {
                return 0;
            }
            break;
        case CODE_BOOL:
            if (x->boolean != y->boolean) {
                return 0;
            }
            break;
        case CODE_NULL:
            break;
        case CODE_ARRAY:
            if (LEN(x) != LEN(y)) {
                return 0;
            }
            pending = grow(pending, &pending_cap, len + (size_t)LEN(x), sizeof(Pair));
            for (long long i = 0; i < LEN(x); i++) {
                pending[len].a = slot_at(ITEMS(x), i);
                pending[len].b = slot_at(ITEMS(y), i);
                len++;
            }
            break;
        case CODE_OBJECT:
            if (LEN(x) != LEN(y)) {
                return 0;
            }
            pending = grow(pending, &pending_cap, len + (size_t)LEN(x), sizeof(Pair));
            for (long long i = 0; i < LEN(x); i++) {
                /* By name, not by position — matching value.rs's `PartialEq`
                 * exactly (see its comment for why). A name may appear more
                 * than once, so the nth occurrence on the left is matched
                 * with the nth on the right. */
                long long seen = 0;
                for (long long p = 0; p < i; p++) {
                    if (strcmp(KEYS(x)[p], KEYS(x)[i]) == 0) {
                        seen++;
                    }
                }
                long long found = -1;
                for (long long q = 0; q < LEN(y); q++) {
                    if (strcmp(KEYS(y)[q], KEYS(x)[i]) == 0) {
                        if (seen == 0) {
                            found = q;
                            break;
                        }
                        seen--;
                    }
                }
                if (found < 0) {
                    return 0;
                }
                pending[len].a = slot_at(ITEMS(x), i);
                pending[len].b = slot_at(ITEMS(y), found);
                len++;
            }
            break;
        }
    }
    return 1;
}

/* Silent on success (no output, no return value). Must match
 * interpreter.rs's `Stmt::Assert` eval rule exactly: `v` must be
 * CODE_BOOL, and its value must be true — anything else goes down the
 * failure channel, same as every other operator error here. */
void code_assert(const CodeValue *v) {
    if (v->tag != CODE_BOOL) {
        fail_operand("assert requires a boolean", v);
        return;
    }
    if (!v->boolean) {
        fail("assertion failed");
    }
}

#ifndef CODE_WASM
/* Opt-in executable tracing. Only instrumented objects call these functions.
 * Snapshot JSON at the boundary: no retained runtime values survive the normal
 * leak check. IDs are preorder positions; answers fill those positions later.
 * The CLI canonicalizes this private transport through trace::render_trace. */
typedef struct {
    long long depth;
    char *target, *particle, *answer;
} CodeTraceEvent;
static CodeTraceEvent *trace_events;
static size_t trace_len, trace_cap;
static long long trace_depth;
static FILE *trace_file;

static char *trace_json(const CodeValue *v) {
    CodeValue text = {0};
    code_json_text(&text, v, 0);
    char *result = strdup(text.str);
    code_release(&text);
    if (!result) code_runtime_error("cannot allocate execution trace");
    return result;
}

static void trace_write(void) {
    fputs("{\"schema_version\":1,\"entry\":\"\",\"events\":[", trace_file);
    for (size_t i = 0; i < trace_len; i++) {
        CodeTraceEvent *event = &trace_events[i];
        fprintf(trace_file, "%s{\"sequence\":%zu,\"depth\":%lld,\"target\":%s,"
                "\"particle_class\":\"\",\"particle\":%s,\"answer\":%s}",
                i ? "," : "", i, event->depth, event->target,
                event->particle, event->answer ? event->answer : "null");
        free(event->target);
        free(event->particle);
        free(event->answer);
    }
    fputs("]}", trace_file);
    int failed = ferror(trace_file);
    if (fclose(trace_file)) failed = 1;
    free(trace_events);
    if (failed) {
        fputs("error: cannot write execution trace\n", stderr);
        _Exit(1);
    }
}
void code_trace_init(void) {
    const char *path = getenv("CODE_TRACE_FILE");
    if (!path || !(trace_file = fopen(path, "w")))
        code_runtime_error("cannot open execution trace");
    if (atexit(trace_write)) code_runtime_error("cannot register execution trace writer");
}
void code_trace_enter(void) { trace_depth++; }
void code_trace_leave(void) { trace_depth--; }
long long code_trace_begin(const char *target, const CodeValue *particle) {
    trace_events = grow(trace_events, &trace_cap, trace_len + 1, sizeof(CodeTraceEvent));
    CodeValue name = {0};
    name.tag = CODE_STR;
    name.str = (char *)target;
    trace_events[trace_len] = (CodeTraceEvent){trace_depth, trace_json(&name), trace_json(particle), NULL};
    return (long long)trace_len++;
}
void code_trace_finish(long long sequence, const CodeValue *answer) {
    trace_events[sequence].answer = trace_json(answer);
}
#endif
