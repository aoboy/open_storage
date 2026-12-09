#!/usr/bin/env bash
# Plan prompt W2.6 — P1 end-to-end over the four degradation profiles.
#
# Runs the wm-proxy shell across steady / slow / dies / flapping with
# the built-in gates trusted via exit codes, then the bytes-neutral
# A/B leg (treatment vs control must move the same bytes with zero
# failures), recording every PROXY line to $BUILD/bench_results.txt
# (recorded, never ctest-gated). Exits nonzero on any gate failure.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

# SDF_BUILD_DIR runs the harness against a prebuilt variant tree (W6.18).
BUILD="${SDF_BUILD_DIR:-build}"
if [[ -z "${SDF_BUILD_DIR:-}" ]]; then
    ./scripts/build.sh >/dev/null
elif [[ ! -x "$BUILD/wm-proxy" ]]; then
    echo "e2e: SDF_BUILD_DIR=$BUILD is not built" >&2
    exit 1
fi

UNITS="${SDF_E2E_UNITS:-8192}"
PROXY=""$BUILD/wm-proxy""
RESULTS="$BUILD/bench_results.txt"
mkdir -p "$BUILD"

gate=0

run_profile() {
    local name="$1"
    local out
    if ! out="$("$PROXY" --units "$UNITS" --profile "$name")"; then
        echo "E2E FAIL: profile $name exited nonzero" >&2
        gate=1
        return
    fi
    echo "$out" | tee -a "$RESULTS"
    if ! grep -q 'GATES OK' <<<"$out"; then
        echo "E2E FAIL: profile $name gates" >&2
        gate=1
    fi
}

for p in steady slow dies flapping; do
    run_profile "$p"
done

# W6.1 scrape smoke: one paced run behind the live endpoint, one GET
PORT=$((22800 + RANDOM % 200))
rm -f "/dev/shm/sdf-e2e-scrape-$$" 2>/dev/null || true
SDF_METRICS_ENDPOINT="127.0.0.1:$PORT" \
    "$PROXY" --units 20000 --pace-ns 150000 --shm "sdf-e2e-scrape-$$" \
    --profile steady >"/tmp/sdf-e2e-scrape.log" 2>&1 &
SCRAPE_PID=$!
ok=""
for _ in $(seq 1 60); do
    if out="$(PYTHONPATH="$ROOT/python" python3 - <<PYEOF
import socket
s = socket.create_connection(("127.0.0.1", $PORT), timeout=3)
s.sendall(b"GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n")
buf = b""
while True:
    d = s.recv(4096)
    if not d:
        break
    buf += d
text = buf.decode()
assert "HTTP/1.1 200 OK" in text
assert "sdf_proxy_control_heartbeat_ticks" in text
assert "sdf_proxy_shm_profile_version" in text
print("scraped")
PYEOF
)"; then
        ok="$out"
        break
    fi
    sleep 0.2
done
if [[ -z "$ok" ]]; then
    echo "E2E FAIL: the scrape smoke never answered" >&2
    kill "$SCRAPE_PID" 2>/dev/null || true
    gate=1
else
    echo "scrape smoke: $ok (live 200 + heartbeat + version series)"
fi
wait "$SCRAPE_PID" || true
rm -f "/dev/shm/sdf-e2e-scrape-$$" 2>/dev/null || true

# Bytes-neutral leg (design 01: a dispatch-only change must move the
# same bytes): treatment (100%) vs control (0%) complete every unit.
for arm in 100 0; do
    out="$("$PROXY" --units "$UNITS" --rollout "$arm" --profile steady)"
    echo "$out" | tee -a "$RESULTS"
    if ! grep -q 'GATES OK' <<<"$out"; then
        echo "E2E FAIL: arm rollout=$arm" >&2
        gate=1
    fi
    # every unit completed in both arms
    total_ok=$(grep -oE 'ok=[0-9]+' <<<"$out" | cut -d= -f2 |
        awk '{s+=$1} END {print s}')
    if [[ "$total_ok" != "$UNITS" ]]; then
        echo "E2E FAIL: arm rollout=$arm ok=$total_ok != $UNITS" >&2
        gate=1
    fi
done

if [[ "$gate" -ne 0 ]]; then
    echo "e2e_cache_fill: FAILED" >&2
    exit 1
fi
echo "e2e_cache_fill: OK (steady/slow/dies/flapping + bytes-neutral arms)"
