/* Feature-complete C host sample (featureset E5).
 *
 * Demonstrates: unit registration, soft-fault recovery under in-process
 * supervision, mode probes, and defaults via LovelacerConfig.
 *
 * Build (from repo root after `cargo build -p lovelacer-ffi`):
 *   cc -Iinclude examples/c_host/main.c \
 *      -L target/debug -llovelacer -lpthread -ldl -lm \
 *      -o target/c_host && ./target/c_host
 */
#include "lovelacer.h"

#include <stdio.h>
#include <stdint.h>

static int g_flaky_hits = 0;

static int always_ok(void *userdata) {
    (void)userdata;
    return 0;
}

static int flaky_once(void *userdata) {
    (void)userdata;
    if (g_flaky_hits == 0) {
        g_flaky_hits = 1;
        return 1; /* soft fault */
    }
    return 0;
}

int main(void) {
    if (lovelacer_register_unit("c_ok", always_ok, NULL) != LOVELACER_OK) {
        fprintf(stderr, "register c_ok failed\n");
        return 1;
    }
    if (lovelacer_register_unit("c_flaky", flaky_once, NULL) != LOVELACER_OK) {
        fprintf(stderr, "register c_flaky failed\n");
        return 1;
    }
    (void)lovelacer_maybe_run_worker();

    LovelacerConfig cfg;
    lovelacer_config_default(&cfg);
    cfg.strategy = LOVELACER_STRATEGY_SUBPROCESS;
    cfg.terminal = LOVELACER_TERMINAL_RETURN_ERROR;
    cfg.restart_budget = 3;
    cfg.backoff_ms = 0;
    cfg.in_process = 1;

    void *engine = lovelacer_engine_new(&cfg);
    if (!engine) {
        fprintf(stderr, "engine_new failed\n");
        return 1;
    }

    uint32_t restarts = 0;
    int rc = lovelacer_run_unit(engine, "c_ok", &restarts);
    if (rc != LOVELACER_OK) {
        fprintf(stderr, "c_ok failed: %d\n", rc);
        lovelacer_engine_free(engine);
        return 1;
    }
    printf("c_ok restarts=%u\n", restarts);

    restarts = 0;
    rc = lovelacer_run_unit(engine, "c_flaky", &restarts);
    lovelacer_engine_free(engine);
    if (rc != LOVELACER_OK) {
        fprintf(stderr, "c_flaky failed: %d\n", rc);
        return 1;
    }
    if (restarts < 1) {
        fprintf(stderr, "expected at least one restart, got %u\n", restarts);
        return 1;
    }
    printf("c_host ok flaky_restarts=%u\n", restarts);

    /* Mode + restore flag probes (self-check needs host-supplied known-good). */
    lovelacer_reset_mode(LOVELACER_MODE_RESET_CONFIRM);
    if (lovelacer_request_mode(LOVELACER_MODE_DEGRADED, 0) != LOVELACER_OK) {
        fprintf(stderr, "request_mode degraded failed\n");
        return 1;
    }
    int mode = lovelacer_current_mode();
    if (mode != LOVELACER_MODE_DEGRADED) {
        fprintf(stderr, "expected degraded mode, got %d\n", mode);
        return 1;
    }
    if (lovelacer_request_mode(LOVELACER_MODE_NOMINAL, 1) != LOVELACER_OK) {
        fprintf(stderr, "request_mode upgrade failed\n");
        return 1;
    }
    printf("c_host mode=%d restored_flag=%d\n",
           lovelacer_current_mode(),
           lovelacer_image_was_restored());
    return 0;
}
