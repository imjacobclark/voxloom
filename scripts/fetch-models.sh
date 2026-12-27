#!/usr/bin/env bash
# Download model weights from Hugging Face onto this host (non-Nix deployments and development).
# Voxloom never redistributes weights; this pulls them directly from the publisher.
#
#   scripts/fetch-models.sh --accept-licence fish-audio-research-license fishaudio/s2-pro
#
# Needs the Hugging Face CLI: `pip install -U huggingface_hub` (provides `hf`).
set -euo pipefail

licence_of() {
  case "$1" in
    fishaudio/s2-pro) echo "fish-audio-research-license" ;;
    hexgrad/Kokoro-82M) echo "apache-2.0" ;;
    *) echo "" ;;
  esac
}
licence_url() {
  case "$1" in
    fish-audio-research-license) echo "https://huggingface.co/fishaudio/s2-pro (free for research and non-commercial use; commercial use needs a licence from Fish Audio)" ;;
    apache-2.0) echo "https://www.apache.org/licenses/LICENSE-2.0" ;;
  esac
}

dest="${VOXLOOM_MODELS_DIR:-./models}"
accepted=()
repos=()
while [ $# -gt 0 ]; do
  case "$1" in
    --accept-licence) accepted+=("$2"); shift 2 ;;
    --dest) dest="$2"; shift 2 ;;
    -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
    *) repos+=("$1"); shift ;;
  esac
done
[ ${#repos[@]} -gt 0 ] || { echo "no repositories given" >&2; exit 2; }
command -v hf >/dev/null || { echo "the 'hf' CLI is required: pip install -U huggingface_hub" >&2; exit 1; }

for repo in "${repos[@]}"; do
  lic="$(licence_of "$repo")"
  [ -n "$lic" ] || { echo "$repo has no recorded licence in this script; review it and add it first" >&2; exit 1; }
  ok=no; for a in ${accepted[@]+"${accepted[@]}"}; do [ "$a" = "$lic" ] && ok=yes; done
  if [ "$ok" != yes ]; then
    echo "$repo is under '$lic': $(licence_url "$lic")" >&2
    echo "Read it, then re-run with: --accept-licence $lic" >&2
    exit 1
  fi
  echo "fetching $repo -> $dest/${repo//\//--}"
  hf download "$repo" --local-dir "$dest/${repo//\//--}"
done
