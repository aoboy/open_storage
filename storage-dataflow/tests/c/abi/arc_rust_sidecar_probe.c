/*
 * W6.18: exercise the Rust ARC sidecar behind the C ABI.
 *
 * Links the opt-in sdf-arc-ffi staticlib (not the C sidecar) and checks the
 * exported behavior, panic-free error paths, shadow evidence, the Prometheus
 * renderer, and the endpoint lifecycle. The C suite remains the production
 * gate until the pacer exports and the CMake swap land.
 */
#define _POSIX_C_SOURCE 200809L

#include "sdf/arc.h"
#include "sdf/common/timer.h"

#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define CHECK(condition)                                                                           \
    do {                                                                                           \
        if (!(condition)) {                                                                        \
            fprintf(stderr, "arc_rust_sidecar_probe: FAIL %s:%d: %s\n", __FILE__, __LINE__,        \
                    #condition);                                                                   \
            return 1;                                                                              \
        }                                                                                          \
    } while (0)

/* Test-only seam from arc_internal.h; the probe avoids the private header. */
typedef void (*probe_observer_fn)(void *ctx, const void *entry, size_t len, uint64_t release_ts);
void arc_sidecar_set_apply_observer(probe_observer_fn fn, void *ctx);

static int g_applied;

static void observe_apply(void *ctx, const void *entry, size_t len, uint64_t release_ts) {
    (void)ctx;
    (void)entry;
    (void)len;
    (void)release_ts;
    g_applied++;
}

static void sleep_ms(long milliseconds) {
    struct timespec ts;
    ts.tv_sec = milliseconds / 1000;
    ts.tv_nsec = (milliseconds % 1000) * 1000000L;
    nanosleep(&ts, NULL);
}

static void base_cfg(arc_cfg_t *cfg) {
    memset(cfg, 0, sizeof(*cfg));
    cfg->capacity = 64;
    cfg->entry_max = 64;
    cfg->mode = ARC_MODE_QG;
}

int main(void) {
    arc_cfg_t cfg;
    base_cfg(&cfg);
    char entry[64];
    memset(entry, 0x5a, sizeof(entry));

    CHECK(arc_sidecar_start(NULL, 1) == -EINVAL);
    CHECK(arc_sidecar_start(&cfg, 9) == -EINVAL);
    CHECK(arc_sidecar_start(&cfg, 1) == 0);
    CHECK(arc_sidecar_mode() == 1);
    arc_sidecar_set_apply_observer(observe_apply, NULL);

    CHECK(arc_sidecar_submit(entry, sizeof(entry), sdf_now_ns() - 30000000ull) == 0);
    for (int i = 0; i < 50 && g_applied == 0; i++) {
        arc_sidecar_pump_once();
        sleep_ms(2);
    }
    CHECK(g_applied == 1);
    CHECK(arc_sidecar_applied() == 1);
    CHECK(arc_sidecar_stats().releases == 1);
    CHECK(arc_sidecar_stats().in_flight == 0);

    CHECK(arc_sidecar_set_mode(2) == 0);
    CHECK(arc_sidecar_pump_once() >= 0);
    CHECK(arc_sidecar_mode() == 2);

    /* Shadow: immediate apply plus a recorded QG schedule. */
    CHECK(arc_sidecar_start(&cfg, 0) == 0);
    arc_sidecar_set_apply_observer(observe_apply, NULL);
    g_applied = 0;
    arc_shadow_stats_t shadow;
    CHECK(arc_sidecar_shadow_stats(&shadow) == 0);
    CHECK(shadow.epoch == 1);
    CHECK(shadow.active == 1);
    CHECK(shadow.schedule_mode == ARC_MODE_QG);

    CHECK(arc_sidecar_submit(entry, sizeof(entry), sdf_now_ns()) == 0);
    CHECK(arc_sidecar_pump_once() >= 1);
    CHECK(g_applied == 1);
    CHECK(arc_sidecar_shadow_stats(&shadow) == 0);
    CHECK(shadow.immediate_applies == 1);
    CHECK(shadow.scheduled_backlog == 1);
    CHECK(shadow.record_count == 1);
    arc_shadow_record_t record;
    CHECK(arc_sidecar_shadow_records(&record, 1) == 1);
    CHECK(record.block_n == 0);
    CHECK(record.immediate_applied == 1);
    CHECK(record.released == 0);

    char *body = NULL;
    size_t body_len = 0;
    FILE *stream = open_memstream(&body, &body_len);
    CHECK(stream != NULL);
    CHECK(arc_sidecar_render_metrics(stream) == 0);
    fclose(stream);
    CHECK(body != NULL);
    CHECK(strstr(body, "sdf_arc_shadow_epoch 1\n") != NULL);
    CHECK(strstr(body, "sdf_arc_shadow_immediate_applies_total 1\n") != NULL);
    CHECK(strstr(body, "sdf_arc_release_batch_size_bucket{le=\"+Inf\"}") != NULL);
    CHECK(strstr(body, "sdf_arc_shadow_added_latency_ns_count") != NULL);
    free(body);

    /* Serve lifecycle: one C endpoint over the Rust render callback. */
    CHECK(arc_sidecar_serve(NULL) == -EINVAL);
    char addr[32];
    snprintf(addr, sizeof(addr), "127.0.0.1:%d", 22600 + (int)(getpid() % 400));
    CHECK(arc_sidecar_serve(addr) == 0);
    CHECK(arc_sidecar_serve(addr) == -EEXIST);
    arc_sidecar_serve_stop();

    arc_sidecar_stop();
    CHECK(arc_sidecar_render_metrics(NULL) == -EINVAL);
    FILE *stopped = tmpfile();
    CHECK(stopped != NULL);
    CHECK(arc_sidecar_render_metrics(stopped) == -EINVAL);
    fclose(stopped);
    CHECK(arc_sidecar_set_mode(1) == -EINVAL);
    CHECK(arc_sidecar_pump_once() == -EINVAL);
    CHECK(arc_sidecar_submit(entry, sizeof(entry), 0) == -EINVAL);
    CHECK(arc_sidecar_shadow_stats(NULL) == -EINVAL);

    printf("arc_rust_sidecar_probe: OK (live apply, killed flip, shadow epoch/records, "
           "renderer, endpoint lifecycle, stopped error paths)\n");
    return 0;
}
