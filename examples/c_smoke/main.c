/* Minimal C smoke test for liblovelacer.
 *
 * Build (from repo root, after `cargo build -p lovelacer-ffi`):
 *   cc -Iinclude examples/c_smoke/main.c \
 *      -L target/debug -llovelacer -lpthread -ldl -lm \
 *      -o target/c_smoke
 *   ./target/c_smoke
 */
#include "lovelacer.h"

#include <stdio.h>
#include <stdint.h>

static int healthy_unit(void *userdata) {
    (void)userdata;
    return 0;
}

int main(void) {
    if (lovelacer_register_unit("c_healthy", healthy_unit, NULL) != LOVELACER_OK) {
        fprintf(stderr, "register failed\n");
        return 1;
    }
    (void)lovelacer_maybe_run_worker();

    LovelacerConfig cfg;
    lovelacer_config_default(&cfg);
    cfg.terminal = LOVELACER_TERMINAL_RETURN_ERROR;
    cfg.in_process = 1;

    void *engine = lovelacer_engine_new(&cfg);
    if (!engine) {
        fprintf(stderr, "engine_new failed\n");
        return 1;
    }

    uint32_t restarts = 0;
    int rc = lovelacer_run_unit(engine, "c_healthy", &restarts);
    lovelacer_engine_free(engine);

    if (rc != LOVELACER_OK) {
        fprintf(stderr, "run_unit failed: %d\n", rc);
        return 1;
    }
    printf("c_smoke ok restarts=%u\n", restarts);
    return 0;
}
