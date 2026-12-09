/**
 * Lovelacer — Ada-inspired configurable self-healing (C ABI).
 *
 * Startup order:
 *   1. lovelacer_register_unit(...) for every unit
 *   2. lovelacer_maybe_run_worker()   -- exits if this is a worker child
 *   3. lovelacer_engine_new(...) or lovelacer_engine_from_kdl(...)
 *   4. lovelacer_run_unit(...)
 *   5. lovelacer_engine_free(...)
 */
#ifndef LOVELACER_H
#define LOVELACER_H

#ifdef __cplusplus
extern "C" {
#endif

#include <stdint.h>

#define LOVELACER_OK                 0
#define LOVELACER_ERR                1
#define LOVELACER_ERR_UNKNOWN_UNIT   2
#define LOVELACER_ERR_BUDGET         3
#define LOVELACER_ERR_STRATEGY       4
#define LOVELACER_ERR_CONFIG         5
#define LOVELACER_DEGRADED          10

#define LOVELACER_STRATEGY_SUBPROCESS  0
#define LOVELACER_STRATEGY_CONTRACTS   1
#define LOVELACER_STRATEGY_CHECKPOINT  2
#define LOVELACER_STRATEGY_INTEGRITY   3

#define LOVELACER_TERMINAL_ABORT         0
#define LOVELACER_TERMINAL_RETURN_ERROR  1
#define LOVELACER_TERMINAL_DEGRADE       2

typedef struct LovelacerConfig {
    int strategy;
    uint32_t restart_budget;
    int terminal;
    uint32_t backoff_ms;
    int in_process;
} LovelacerConfig;

typedef int (*lovelacer_unit_fn)(void *userdata);

void lovelacer_config_default(LovelacerConfig *out);

int lovelacer_register_unit(const char *name, lovelacer_unit_fn entry, void *userdata);

/** Returns 0 for the supervisor. Does not return when acting as a worker. */
int lovelacer_maybe_run_worker(void);

void *lovelacer_engine_new(const LovelacerConfig *config);
void *lovelacer_engine_from_kdl(const char *path);
void lovelacer_engine_free(void *engine);

int lovelacer_run_unit(void *engine, const char *name, uint32_t *restarts_out);

/**
 * Verify/restore this process image from known_good_path (self-heal).
 * Non-zero reexec requests process replacement after a restore.
 */
int lovelacer_self_heal(const char *known_good_path, int reexec);

#ifdef __cplusplus
}
#endif

#endif /* LOVELACER_H */
