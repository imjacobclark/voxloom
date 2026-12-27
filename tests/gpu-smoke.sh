#!/usr/bin/env bash
# Optional GPU smoke test (not run in CI). Verifies the host exposes a GPU and that Voxloom's
# GPU metric path works. Usage: tests/gpu-smoke.sh /path/to/config-with-gpu_metrics.toml
set -euo pipefail
command -v nvidia-smi >/dev/null || { echo "nvidia-smi not found: skipping (no NVIDIA GPU)"; exit 0; }
nvidia-smi --query-gpu=name,utilization.gpu --format=csv,noheader
cfg="${1:?config path required}"
cargo run -q -p voxloom -- check-config -c "$cfg"
echo "GPU visible and configuration valid. Start the server and check voxloom_gpu_utilization_percent on /api/v1/metrics."
