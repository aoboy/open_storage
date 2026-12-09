/*
 * W6.18 auto-parameter differential: the same stream against the C and Rust
 * pacers, printing (U, delta, G) whenever a parameter changes.
 *
 * The auto parameters are not part of the public ABI, so the probe uses the
 * internal test seams: arc_submit_at for a fixed receiver clock and
 * arc_debug_params for the current values. Build it twice (C archive, Rust
 * archive) and diff the output.
 */
#define _POSIX_C_SOURCE 200809L

#include "sdf/arc.h"

#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int arc_submit_at(arc_pacer_t *p, const void *entry, size_t len, uint64_t producer_ts,
                  uint64_t arrival_ts);
void arc_debug_params(const arc_pacer_t *p, uint64_t *u_ns, uint64_t *delta_ns, uint64_t *g_ns);

#define CHECK(condition)                                                                           \
    do {                                                                                           \
        if (!(condition)) {                                                                        \
            fprintf(stderr, "arc_auto_params_diff: FAIL %s:%d: %s\n", __FILE__, __LINE__,          \
                    #condition);                                                                   \
            return 1;                                                                              \
        }                                                                                          \
    } while (0)

static uint64_t g_applied;

static int apply(void *ctx, const void *entry, size_t len, uint64_t release_ts) {
    (void)ctx;
    (void)entry;
    (void)len;
    (void)release_ts;
    g_applied++;
    return 0;
}

int main(void) {
    arc_cfg_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.capacity = 512;
    cfg.entry_max = 64;
    cfg.mode = ARC_MODE_QG;
    cfg.auto_params = 1;
    cfg.c_U = 1.0;
    cfg.c_delta = 1.0;
    cfg.U = 100000000ull;
    cfg.delta = 50000000ull;
    cfg.gamma = 16666667ull;
    cfg.G = 50000000ull;
    cfg.T_idle_ns = 1000000000000ull;
    cfg.min_smooth_bytes = 64;
    cfg.rtt_sm_ns = 150000000ull;

    size_t size = arc_sizeof(&cfg);
    CHECK(size > 0);
    arc_pacer_t *pacer = malloc(size);
    CHECK(pacer != NULL);
    CHECK(arc_init(pacer, &cfg, apply, NULL) == 0);

    const int blocks = 260;
    uint8_t entry[64];
    memset(entry, 0x5a, sizeof(entry));
    uint64_t arrival = 1000000000ull;
    uint64_t last_u = UINT64_MAX;
    uint64_t last_delta = UINT64_MAX;
    uint64_t last_g = UINT64_MAX;
    int changes = 0;
    for (int index = 0; index < blocks; index++) {
        uint64_t producer = arrival > 10000000ull ? arrival - 10000000ull : 0;
        CHECK(arc_submit_at(pacer, entry, sizeof(entry), producer, arrival) == 0);
        uint64_t u = 0;
        uint64_t delta = 0;
        uint64_t g = 0;
        arc_debug_params(pacer, &u, &delta, &g);
        if (u != last_u || delta != last_delta || g != last_g) {
            printf("params %d %" PRIu64 " %" PRIu64 " %" PRIu64 "\n", index, u, delta, g);
            last_u = u;
            last_delta = delta;
            last_g = g;
            changes++;
        }
        if (index % 7 == 0) {
            arrival = arrival > 5000000ull ? arrival - 5000000ull : arrival;
        } else if (index % 11 == 0) {
            arrival += 100000000ull;
        } else {
            arrival += 10000000ull;
        }
    }

    CHECK(arc_poll(pacer, 1000000000000000ull) >= 0);
    arc_stats_t stats = arc_stats(pacer);
    printf("final %" PRIu64 " %" PRIu64 " %" PRIu64 " %" PRIu64 "\n", (uint64_t)stats.releases,
           g_applied, (uint64_t)stats.guard_waits, (uint64_t)stats.guard_timeouts);
    CHECK(stats.releases == (uint64_t)blocks);
    CHECK(g_applied == (uint64_t)blocks);
    CHECK(changes > 0);
    free(pacer);
    return 0;
}
