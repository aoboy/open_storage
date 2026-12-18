/*
 * W6.18 randomized pacer differential: seeded streams of submits, polls,
 * mode/RTT changes and absurd stamps through arc_submit_at/arc_poll, with a
 * fixed receiver clock. Prints every operation result, every apply (block id
 * and release time), and the final stats. Built twice (C archive, Rust
 * archive) and compared by test_rust_arc_pacer_diff.sh.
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

#define SCENARIOS 12
#define OPS 400

static uint64_t g_random;
static uint64_t g_now;
static int g_scenario;

static uint64_t next_random(void) {
    g_random = g_random * 6364136223846793005ull + 1442695040888963407ull;
    return g_random >> 33;
}

static int apply(void *ctx, const void *entry, size_t len, uint64_t release_ts) {
    (void)ctx;
    (void)len;
    uint32_t id = 0;
    memcpy(&id, entry, sizeof(id));
    printf("apply scenario=%d id=%u ts=%" PRIu64 "\n", g_scenario, id, release_ts);
    return 0;
}

static void run_scenario(int scenario) {
    g_scenario = scenario;
    g_random = 0x243f6a8885a308d3ull ^ (uint64_t)scenario;
    arc_cfg_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    static const uint32_t capacities[3] = {64, 128, 256};
    cfg.capacity = capacities[scenario % 3];
    cfg.entry_max = 64;
    cfg.mode = (arc_mode_t)(scenario % 4);
    cfg.rho_u = (scenario & 1) ? 1.0 : 0.5;
    cfg.rho_l = (scenario & 2) ? 1.5 : 1.0;
    cfg.lambda_u = (scenario % 3 == 0) ? 0.16 : 0.05;
    cfg.lambda_l = (scenario % 2) ? 0.04 : 0.03;
    cfg.U = 100000000ull;
    cfg.delta = (scenario % 2) ? 10000000ull : 50000000ull;
    cfg.gamma = 16666667ull;
    cfg.J = (scenario % 4 == 0) ? 5000000ull : 0ull;
    cfg.G = 50000000ull;
    cfg.T_idle_ns = (scenario % 7 == 0) ? 1000000000ull : 1000000000000ull;
    cfg.min_smooth_bytes = (scenario % 5 == 0) ? 128 : 64;
    cfg.auto_params = scenario % 2;
    cfg.c_U = 1.0;
    cfg.c_delta = 1.0;
    cfg.rtt_sm_ns = (scenario % 3 == 0) ? 100000000ull : 0;
    cfg.budget_ns = (scenario % 3 == 1) ? 50000000ull : 0;
    /* batch_max=1 keeps one drain pass per poll on both arms. */
    cfg.batch_max = 1;
    cfg.batch_deadline_ns = 2000000ull;

    size_t size = arc_sizeof(&cfg);
    if (size == 0) {
        printf("skip scenario=%d\n", scenario);
        return;
    }
    arc_pacer_t *pacer = malloc(size);
    if (pacer == NULL || arc_init(pacer, &cfg, apply, NULL) != 0) {
        printf("init-failed scenario=%d\n", scenario);
        free(pacer);
        return;
    }

    g_now = 1000000000ull;
    uint32_t next_id = 0;
    for (int step = 0; step < OPS; step++) {
        uint64_t roll = next_random() % 100;
        if (roll < 70) {
            uint32_t id = next_id;
            uint8_t entry[64];
            memcpy(entry, &id, sizeof(id));
            memset(entry + sizeof(id), (int)(id & 0xffu), sizeof(entry) - sizeof(id));
            uint64_t back = next_random() % 120000000ull;
            uint64_t producer = g_now > back ? g_now - back : 0;
            if (next_random() % 20 == 0) {
                producer = g_now + 11000000000ull; /* absurd stamp */
            }
            int rc = arc_submit_at(pacer, entry, sizeof(entry), producer, g_now);
            printf("op scenario=%d step=%d submit id=%u rc=%d\n", scenario, step, id, rc);
            if (rc == 0 || rc == 1) {
                next_id++;
            }
        } else if (roll < 97) {
            g_now += next_random() % 30000000ull;
            int released = arc_poll(pacer, g_now);
            printf("op scenario=%d step=%d poll released=%d\n", scenario, step, released);
        } else {
            int mode = (int)(next_random() % 4);
            int rc = arc_set_mode(pacer, (arc_mode_t)mode);
            printf("op scenario=%d step=%d mode mode=%d rc=%d\n", scenario, step, mode, rc);
            if (next_random() % 2 == 0) {
                uint64_t rtt = (next_random() % 4) * 50000000ull;
                arc_set_rtt(pacer, rtt);
                printf("op scenario=%d step=%d rtt=%" PRIu64 "\n", scenario, step, rtt);
            }
        }
        if (next_random() % 3 == 0) {
            g_now += next_random() % 5000000ull;
        }
    }
    g_now += 1000000000000ull;
    int final = arc_poll(pacer, g_now);
    printf("op scenario=%d step=final poll released=%d\n", scenario, final);

    arc_stats_t st = arc_stats(pacer);
    printf("stats scenario=%d releases=%" PRIu64 " in_flight=%" PRIu64 " heap=%u D=%.6f E=%.6f "
           "idle=%" PRIu64 " gw=%" PRIu64 " gt=%" PRIu64 " snr=%" PRIu64 " dc=%" PRIu64
           " ba=%" PRIu64 " ac=%" PRIu64 " ap50=%.6f ap95=%.6f ap99=%.6f iem=%" PRIu64 "\n",
           scenario, (uint64_t)st.releases, (uint64_t)st.in_flight, st.heap_depth, st.D, st.E,
           (uint64_t)st.idle_reanchors, (uint64_t)st.guard_waits, (uint64_t)st.guard_timeouts,
           (uint64_t)st.s_n_rejects, (uint64_t)st.delta_clamps, (uint64_t)st.budget_alerts,
           (uint64_t)st.added_count, st.added_p50_ns, st.added_p95_ns, st.added_p99_ns,
           (uint64_t)st.interval_error_max_ns);
    free(pacer);
}

int main(void) {
    for (int scenario = 0; scenario < SCENARIOS; scenario++) {
        run_scenario(scenario);
    }
    return 0;
}
