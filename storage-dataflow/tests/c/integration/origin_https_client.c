/*
 * W6.15 HTTPS origin probe: drives sdf_http_ops() against one URL for
 * test_origin_https.py and prints machine-readable results.
 */
#define _POSIX_C_SOURCE 200809L

#include "sdf/origin.h"
#include "sdf/origin/http.h"

#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t cv;
    int done;
    int status;
    uint32_t len;
    uint64_t hash;
} wait_t;

static void on_done(void *ud, const sdf_fetch_req_t *req, const uint8_t *out, uint32_t len,
                    int status) {
    (void)req;
    wait_t *w = ud;
    uint64_t hash = 14695981039346656037ull;
    if (status == 0 && out != NULL) {
        for (uint32_t i = 0; i < len; i++) {
            hash ^= out[i];
            hash *= 1099511628211ull;
        }
    }
    pthread_mutex_lock(&w->mu);
    w->status = status;
    w->len = len;
    w->hash = hash;
    w->done = 1;
    pthread_cond_broadcast(&w->cv);
    pthread_mutex_unlock(&w->mu);
}

int main(int argc, char **argv) {
    if (argc != 4) {
        fprintf(stderr, "usage: %s URL REQUESTS RANGE_LEN\n", argv[0]);
        return 2;
    }
    const char *url = argv[1];
    int requests = atoi(argv[2]);
    uint32_t len = (uint32_t)strtoul(argv[3], NULL, 10);
    if (requests <= 0 || len == 0 || len > SDF_ORIGIN_UNIT_MAX) {
        return 2;
    }

    sdf_origin_cfg_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.id = 0;
    cfg.cls = SDF_ORIGIN_HTTP;
    snprintf(cfg.dst, sizeof(cfg.dst), "%s", url);
    cfg.timeout_ms = 2000;
    cfg.max_inflight = 4;

    sdf_origin_t o = {.ops = sdf_http_ops(), .impl = NULL};
    if (o.ops->open(&o, &cfg, 1) != 0) {
        printf("OPEN_FAIL\n");
        return 1;
    }
    for (int r = 0; r < requests; r++) {
        wait_t w;
        pthread_mutex_init(&w.mu, NULL);
        pthread_cond_init(&w.cv, NULL);
        w.done = 0;
        w.status = 0;
        w.len = 0;
        w.hash = 0;
        sdf_fetch_req_t req = {
            .origin_id = 0,
            .job_id = (uint64_t)(r + 1),
            .obj_offset = 0,
            .len = len,
        };
        int rc = o.ops->fetch(&o, &req, on_done, &w);
        if (rc == 0) {
            pthread_mutex_lock(&w.mu);
            while (!w.done) {
                pthread_cond_wait(&w.cv, &w.mu);
            }
            pthread_mutex_unlock(&w.mu);
        } else {
            w.status = rc;
        }
        printf("FETCH %d status=%d len=%u hash=%016llx\n", r, w.status, w.len,
               (unsigned long long)w.hash);
        pthread_mutex_destroy(&w.mu);
        pthread_cond_destroy(&w.cv);
    }

    sdf_origin_stats_t st;
    sdf_http_transport_stats_t tr;
    memset(&st, 0, sizeof(st));
    memset(&tr, 0, sizeof(tr));
    if (o.ops->stats(&o, 0, &st) == 0 && sdf_http_transport_stats(&o, 0, &tr) == 0) {
        printf("STATS done=%llu failed=%llu hard_down=%d rx=%llu connects=%llu body_allocs=%u\n",
               (unsigned long long)st.reqs_done, (unsigned long long)st.reqs_failed, st.hard_down,
               (unsigned long long)st.bytes_rx, (unsigned long long)tr.connects, tr.body_allocs);
    }
    o.ops->close(&o);
    return 0;
}
