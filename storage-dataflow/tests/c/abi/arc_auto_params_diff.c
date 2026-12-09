/*
 * W6.18 auto-parameter differential: seeded streams, C pacer vs Rust pacer.
 *
 * Each scenario drives a fixed receiver clock through arc_submit_at, prints
 * (U, delta, G) whenever a parameter changes, and ends with a poll that must
 * release every accepted block. Build twice and diff the output.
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

#define SCENARIO_CHECK(condition)                                                                  \
    do {                                                                                           \
        if (!(condition)) {                                                                        \
            fprintf(stderr, "arc_auto_params_diff: FAIL %s:%d: %s\n", __FILE__, __LINE__,          \
                    #condition);                                                                   \
            return -1;                                                                             \
        }                                                                                          \
    } while (0)

#define SCENARIOS 8
#define BLOCKS 260

static uint64_t g_applied;

static int apply(void *ctx, const void *entry, size_t len, uint64_t release_ts) {
    (void)ctx;
    (void)entry;
    (void)len;
    (void)release_ts;
    g_applied++;
    return 0;
}

static uint64_t next_random(uint64_t *state) {
    *state = *state * 6364136223846793005ull + 1442695040888963407ull;
    return *state >> 33;
}

static int run_scenario(int scenario) {
    uint64_t random = 0x9e3779b97f4a7c15ull ^ (uint64_t)scenario;
    arc_cfg_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.capacity = 512;
    cfg.entry_max = 64;
    cfg.mode = (scenario % 3 == 2) ? ARC_MODE_Q : ARC_MODE_QG;
    cfg.auto_params = 1;
    cfg.c_U = 1.0 + (double)(scenario % 3) * 0.25;
    cfg.c_delta = 1.0 + (double)(scenario % 2) * 0.5;
    cfg.U = 100000000ull;
    cfg.delta = 50000000ull;
    cfg.gamma = 16666667ull;
    cfg.G = 50000000ull;
    cfg.T_idle_ns = 1000000000000ull;
    cfg.min_smooth_bytes = 64;
    cfg.rtt_sm_ns = (scenario % 4 == 0) ? 0u : 80000000ull + (uint64_t)(scenario % 5) * 20000000ull;

    size_t size = arc_sizeof(&cfg);
    SCENARIO_CHECK(size > 0);
    arc_pacer_t *pacer = malloc(size);
    SCENARIO_CHECK(pacer != NULL);
    SCENARIO_CHECK(arc_init(pacer, &cfg, apply, NULL) == 0);

    g_applied = 0;
    uint8_t entry[64];
    memset(entry, (uint8_t)(0x40 + scenario), sizeof(entry));
    uint64_t arrival = 1000000000ull;
    uint64_t last_u = UINT64_MAX;
    uint64_t last_delta = UINT64_MAX;
    uint64_t last_g = UINT64_MAX;
    int changes = 0;
    for (int index = 0; index < BLOCKS; index++) {
        uint64_t back = 5000000ull + next_random(&random) % 20000000ull;
        uint64_t producer = arrival > back ? arrival - back : 0;
        SCENARIO_CHECK(arc_submit_at(pacer, entry, sizeof(entry), producer, arrival) == 0);
        uint64_t u = 0;
        uint64_t delta = 0;
        uint64_t g = 0;
        arc_debug_params(pacer, &u, &delta, &g);
        if (u != last_u || delta != last_delta || g != last_g) {
            printf("params scenario=%d block=%d u=%" PRIu64 " delta=%" PRIu64 " g=%" PRIu64 "\n",
                   scenario, index, u, delta, g);
            last_u = u;
            last_delta = delta;
            last_g = g;
            changes++;
        }
        uint64_t roll = next_random(&random) % 10;
        if (roll < 6) {
            arrival += 10000000ull;
        } else if (roll < 8) {
            arrival += 25000000ull;
        } else if (roll < 9) {
            arrival += 100000000ull;
        } else {
            arrival = arrival > 6000000ull ? arrival - 6000000ull : arrival;
        }
    }

    SCENARIO_CHECK(arc_poll(pacer, 1000000000000000ull) >= 0);
    arc_stats_t stats = arc_stats(pacer);
    printf("final scenario=%d releases=%" PRIu64 " applied=%" PRIu64 "\n", scenario,
           (uint64_t)stats.releases, g_applied);
    SCENARIO_CHECK(stats.releases == BLOCKS);
    SCENARIO_CHECK(g_applied == BLOCKS);
    free(pacer);
    return changes;
}

int main(void) {
    int changes = 0;
    for (int scenario = 0; scenario < SCENARIOS; scenario++) {
        int result = run_scenario(scenario);
        CHECK(result >= 0);
        changes += result;
    }
    CHECK(changes >= SCENARIOS);
    return 0;
}
