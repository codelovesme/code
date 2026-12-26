/* Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License. */
/* Threads that each used big blocks, freed them, and live on: what a program
 * holding many module threads looks like. `tests/idle_memory.rs` runs it. */
#include "code_abi.h"
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define THREADS 24
#define BLOCK ((size_t)15 << 20)

/* Every thread holds its blocks a while before any is freed: the same peak
 * each time, long enough to be seen. */
static pthread_barrier_t all_hold;

static void *use_and_free(void *unused) {
    (void)unused;
    char *volatile first = malloc(BLOCK);
    char *volatile second = malloc(BLOCK);
    memset(first, 1, BLOCK);
    memset(second, 1, BLOCK);
    pthread_barrier_wait(&all_hold);
    usleep(200 * 1000);
    free(first);
    free(second);
    for (;;) {
        pause();
    }
    return NULL;
}

uint32_t code_module_abi_version(void) { return CODE_ABI_VERSION; }
int code_module_serving(void) { return 1; }

void code_module_dispatch(CodeValue *out, const CodeValue *particle) {
    (void)particle;
    /* One freed block near the largest size raises glibc's own limits, as any
     * large reply does; from then on blocks this big stay in the arenas. */
    char *volatile large = malloc((size_t)31 << 20);
    free(large);
    pthread_barrier_init(&all_hold, NULL, THREADS);
    for (int i = 0; i < THREADS; i++) {
        pthread_t thread;
        pthread_create(&thread, NULL, use_and_free, NULL);
        pthread_detach(thread);
    }
    memset(out, 0, sizeof *out);
    out->tag = CODE_NULL;
}
