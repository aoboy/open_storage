/*
 * W6.18 randomized sidecar differential: seeded sequences of submits, pumps,
 * mode requests and clock advances through the sidecar API with a fixed
 * clock, a counting apply observer, and the Prometheus renderer. Built twice
 * (C sidecar, Rust sidecar) and compared by check_arc_sidecar_diff.py.
 */
#define _POSIX_C_SOURCE 200809L

#include "sdf/arc.h"

#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef void (*probe_observer_fn)(void *ctx, const void *entry, size_t len, uint64_t release_ts);
void arc_sidecar_set_apply_observer(probe_observer_fn fn, void *ctx);
void arc_sidecar_set_clock(uint64_t (*fn)(void *), void *ctx);

#define SCENARIOS 6
#define OPS 250

static uint64_t g_random;
static uint64_t g_now;
static int g_scenario;

static uint64_t next_random(void) {
    g_random = g_random * 6364136223846793005ull + 2695040888963407ull;
    return g_random >> 33;
}

static uint64_t probe_clock(void *ctx) {
    (void)ctx;
    return g_now;
}

static void observe(void *ctx, const void *entry, size_t len, uint64_t release_ts) {
    (void)ctx;
    uint32_t id = 0;
    memcpy(&id, entry, sizeof(id));
    printf("apply scenario=%d id=%u len=%zu ts=%" PRIu64 "\n", g_scenario, id, len, release_ts);
}

static void print_stats(const arc_stats_t *st) {
    printf("stats scenario=%d releases=%" PRIu64 " in_flight=%" PRIu64 " heap=%u D=%.6f E=%.6f "
           "idle=%" PRIu64 " gw=%" PRIu64 " gt=%" PRIu64 " snr=%" PRIu64 " dc=%" PRIu64
           " ba=%" PRIu64 " ac=%" PRIu64 " ap50=%.6f ap95=%.6f ap99=%.6f iem=%" PRIu64 "\n",
           g_scenario, (uint64_t)st->releases, (uint64_t)st->in_flight, st->heap_depth, st->D,
           st->E, (uint64_t)st->idle_reanchors, (uint64_t)st->guard_waits,
           (uint64_t)st->guard_timeouts, (uint64_t)st->s_n_rejects, (uint64_t)st->delta_clamps,
           (uint64_t)st->budget_alerts, (uint64_t)st->added_count, st->added_p50_ns,
           st->added_p95_ns, st->added_p99_ns, (uint64_t)st->interval_error_max_ns);
}

static void print_shadow(const arc_shadow_stats_t *ss) {
    printf("shadow scenario=%d epoch=%" PRIu64 " sr=%" PRIu64 " ia=%" PRIu64 " samples=%" PRIu64
           " ba=%" PRIu64 " lsr=%" PRIu64 " lia=%" PRIu64 " backlog=%" PRIu64 " rt=%" PRIu64
           " rd=%" PRIu64 " p50=%.6f p95=%.6f p99=%.6f rc=%u active=%u sm=%u\n",
           g_scenario, (uint64_t)ss->epoch, (uint64_t)ss->schedule_releases,
           (uint64_t)ss->immediate_applies, (uint64_t)ss->schedule_samples,
           (uint64_t)ss->budget_alerts, (uint64_t)ss->last_schedule_release_ns,
           (uint64_t)ss->last_immediate_apply_ns, (uint64_t)ss->scheduled_backlog,
           (uint64_t)ss->record_total, (uint64_t)ss->record_dropped, ss->added_p50_ns,
           ss->added_p95_ns, ss->added_p99_ns, ss->record_count, ss->active, ss->schedule_mode);
}

static void run_scenario(int scenario) {
    g_scenario = scenario;
    g_random = 0x13198a2e03707344ull ^ (uint64_t)scenario;
    g_now = 1000000000ull;

    arc_cfg_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    static const uint32_t capacities[3] = {16, 32, 64};
    cfg.capacity = capacities[scenario % 3];
    cfg.entry_max = 64;
    cfg.mode = ARC_MODE_QG;
    cfg.batch_max = (scenario % 2) ? 4 : 1;
    cfg.batch_deadline_ns = 2000000ull;
    cfg.budget_ns = (scenario % 2) ? 50000000ull : 0;

    int start_mode = scenario % 3;
    int rc = arc_sidecar_start(&cfg, start_mode);
    printf("start scenario=%d mode=%d rc=%d\n", scenario, start_mode, rc);
    if (rc != 0) {
        return;
    }
    arc_sidecar_set_clock(probe_clock, NULL);
    arc_sidecar_set_apply_observer(observe, NULL);

    uint32_t next_id = 0;
    for (int step = 0; step < OPS; step++) {
        uint64_t roll = next_random() % 100;
        if (roll < 60) {
            uint32_t id = next_id;
            size_t len = (scenario % 3 == 0 && id % 3 == 0) ? 32u : 64u;
            uint8_t entry[64];
            memcpy(entry, &id, sizeof(id));
            memset(entry + sizeof(id), (int)(id & 0xffu), sizeof(entry) - sizeof(id));
            uint64_t back = next_random() % 100000000ull;
            uint64_t producer = g_now > back ? g_now - back : 0;
            if (next_random() % 25 == 0) {
                producer = g_now - 30000000000ull;
            }
            int rc = arc_sidecar_submit(entry, len, producer);
            printf("op scenario=%d step=%d submit id=%u len=%zu rc=%d\n", scenario, step, id, len,
                   rc);
            if (rc == 0) {
                next_id++;
            }
        } else if (roll < 90) {
            g_now += 1000000ull + next_random() % 15000000ull;
            int n = arc_sidecar_pump_once();
            printf("op scenario=%d step=%d pump now=%" PRIu64 " n=%d\n", scenario, step, g_now, n);
        } else {
            int mode = (int)(next_random() % 3);
            int rc = arc_sidecar_set_mode(mode);
            printf("op scenario=%d step=%d setmode mode=%d rc=%d\n", scenario, step, mode, rc);
        }
    }

    for (int settle = 0; settle < 4; settle++) {
        g_now += 500000000ull;
        int n = arc_sidecar_pump_once();
        printf("op scenario=%d step=settle%d now=%" PRIu64 " n=%d\n", scenario, settle, g_now, n);
    }

    arc_stats_t st = arc_sidecar_stats();
    print_stats(&st);
    arc_shadow_stats_t ss;
    memset(&ss, 0, sizeof(ss));
    int shadow_rc = arc_sidecar_shadow_stats(&ss);
    printf("shadow-ret scenario=%d rc=%d\n", scenario, shadow_rc);
    if (shadow_rc == 0) {
        print_shadow(&ss);
    }
    arc_shadow_record_t records[ARC_SHADOW_RECORD_CAP];
    uint32_t count = arc_sidecar_shadow_records(records, ARC_SHADOW_RECORD_CAP);
    printf("records scenario=%d count=%u\n", scenario, count);
    for (uint32_t i = 0; i < count; i++) {
        printf("record scenario=%d i=%u block_n=%" PRIu64 " seq=%" PRIu64 " S_n=%" PRIu64
               " A_n=%" PRIu64 " T_n=%" PRIu64 " release_ns=%" PRIu64
               " len=%u released=%u imm=%u\n",
               scenario, i, (uint64_t)records[i].block_n, (uint64_t)records[i].seq,
               (uint64_t)records[i].S_n, (uint64_t)records[i].A_n, (uint64_t)records[i].T_n,
               (uint64_t)records[i].release_ns, records[i].len, records[i].released,
               records[i].immediate_applied);
    }

    char *body = NULL;
    size_t body_len = 0;
    FILE *stream = open_memstream(&body, &body_len);
    int render_rc = -1;
    if (stream != NULL) {
        render_rc = arc_sidecar_render_metrics(stream);
        fclose(stream);
    }
    printf("render-ret scenario=%d rc=%d\n", scenario, render_rc);
    if (body != NULL) {
        char *line = body;
        while (*line != '\0') {
            char *end = strchr(line, '\n');
            if (end != NULL) {
                *end = '\0';
            }
            printf("render scenario=%d %s\n", scenario, line);
            if (end == NULL) {
                break;
            }
            line = end + 1;
        }
    }
    free(body);

    arc_sidecar_set_apply_observer(NULL, NULL);
    arc_sidecar_stop();
    arc_sidecar_set_clock(NULL, NULL);
    printf("post scenario=%d applied=%" PRIu64 " mode=%d setmode=%d pump=%d submit=%d\n", scenario,
           arc_sidecar_applied(), arc_sidecar_mode(), arc_sidecar_set_mode(1),
           arc_sidecar_pump_once(), arc_sidecar_submit("x", 1, 0));
    shadow_rc = arc_sidecar_shadow_stats(&ss);
    printf("post scenario=%d shadow=%d records=%u\n", scenario, shadow_rc,
           arc_sidecar_shadow_records(records, 1));
}

int main(void) {
    for (int scenario = 0; scenario < SCENARIOS; scenario++) {
        run_scenario(scenario);
    }
    return 0;
}
