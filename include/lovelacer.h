/**
 * Lovelacer — Ada-inspired configurable self-healing (C ABI).
 *
 * Startup order:
 *   1. lovelacer_register_unit(...) for every unit
 *   2. lovelacer_maybe_run_worker()   -- exits if this is a worker child
 *   3. lovelacer_engine_new(...) or lovelacer_engine_from_kdl(...)
 *   4. lovelacer_run_unit(...)
 *   5. lovelacer_engine_free(...)
 *
 * Userdata passed to lovelacer_unit_fn must remain valid for the lifetime of
 * every invocation (supervisor + worker re-entry).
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

#define LOVELACER_MODE_NOMINAL   0
#define LOVELACER_MODE_DEGRADED  1
#define LOVELACER_MODE_SAFE      2

typedef struct LovelacerConfig {
    int strategy;
    uint32_t restart_budget;
    int terminal;
    uint32_t backoff_ms;
    int in_process;
    uint32_t hang_timeout_ms; /* 0 => disabled (wait until exit) */
    uint32_t kill_grace_ms;   /* SIGTERM→SIGKILL grace after hang */
    /**
     * Optional path allowlist for worker_exe (absolute confining directory roots;
     * filesystem / drive roots are rejected).
     * NULL or empty list => unrestricted (trusted host).
     */
    const char *const *allowed_path_roots;
} LovelacerConfig;

/** Extended self-heal parameters (nullable paths may be NULL). */
typedef struct LovelacerSelfHealParams {
    const char *known_good_path; /* required */
    const char *artifact_path;   /* optional; default current exe */
    const char *config_path;     /* optional */
    int reexec;                  /* non-zero => re-exec after image restore */
    uint32_t restart_budget;     /* 0 => use default 3 */
    /**
     * Absolute confining directory roots for restore paths.
     * NULL => default confine to current executable's parent directory.
     * Explicit empty list ({ NULL }) => unrestricted trusted-host mode.
     * Non-empty NULL-terminated list => those absolute roots only
     * (filesystem / drive roots rejected).
     */
    const char *const *allowed_path_roots;
} LovelacerSelfHealParams;

/** Self-check input (nullable paths may be NULL). */
typedef struct LovelacerSelfCheckParams {
    const char *known_good_path; /* required */
    const char *artifact_path;   /* optional */
    const char *config_path;     /* optional */
    int require_nominal;         /* non-zero => require Nominal mode */
} LovelacerSelfCheckParams;

/** Compact self-check report for C hosts. */
typedef struct LovelacerSelfCheckReport {
    int all_ok;
    int known_good_ok;
    int image_ok;
    int config_ok; /* 1 if skipped or passed */
    int mode_ok;
} LovelacerSelfCheckReport;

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

/** Extended self-heal with optional artifact/config paths. */
int lovelacer_self_heal_ex(const LovelacerSelfHealParams *params);

/** Run healer self-checks; writes a compact report when out is non-NULL. */
int lovelacer_self_check(
    const LovelacerSelfCheckParams *params,
    LovelacerSelfCheckReport *out);

/** Current system mode: LOVELACER_MODE_*. */
int lovelacer_current_mode(void);

/**
 * Request a mode transition (LOVELACER_MODE_*).
 * Non-zero allow_upgrade permits upgrades toward Nominal.
 */
int lovelacer_request_mode(int mode, int allow_upgrade);

/** Confirmation for lovelacer_reset_mode ('LMRS'). */
#define LOVELACER_MODE_RESET_CONFIRM 0x4C4D5253

/** Reset system mode to Nominal when confirm == LOVELACER_MODE_RESET_CONFIRM. */
void lovelacer_reset_mode(int confirm);

/** Non-zero when the last self-heal restore rewrote the image. */
int lovelacer_image_was_restored(void);

#ifdef __cplusplus
}
#endif

#endif /* LOVELACER_H */
