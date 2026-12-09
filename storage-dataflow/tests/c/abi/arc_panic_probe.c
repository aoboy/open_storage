/*
 * W6.18: a panic inside an FFI export must be contained by the wrapper and
 * must not poison the singleton. Built only with the `panic-test` feature.
 */
#define _POSIX_C_SOURCE 200809L

#include "sdf/arc.h"

#include <errno.h>
#include <stdio.h>
#include <string.h>

#define CHECK(condition)                                                                           \
    do {                                                                                           \
        if (!(condition)) {                                                                        \
            fprintf(stderr, "arc_panic_probe: FAIL %s:%d: %s\n", __FILE__, __LINE__, #condition);  \
            return 1;                                                                              \
        }                                                                                          \
    } while (0)

int arc_test_panic(void);

int main(void) {
    CHECK(arc_test_panic() == -EINVAL);

    arc_cfg_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.capacity = 8;
    cfg.entry_max = 64;
    CHECK(arc_sidecar_start(&cfg, 1) == 0);
    CHECK(arc_sidecar_pump_once() >= 0);
    arc_sidecar_stop();
    CHECK(arc_sidecar_set_mode(1) == -EINVAL);

    printf("arc_panic_probe: OK (panic contained; singleton recovered)\n");
    return 0;
}
