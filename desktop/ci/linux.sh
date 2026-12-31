#!/usr/bin/env bash
# Builds and tests Pane on Linux (Ubuntu). $OUT gets pictures of the window, and $OUT/dist the program.
set -euo pipefail
cd "$(dirname "$0")/../.."
sudo apt-get update -qq && sudo apt-get install -y -qq fontconfig time fonts-liberation fonts-noto-cjk fonts-noto-color-emoji fonts-dejavu-core fonts-ubuntu >/dev/null
bash press/ci.sh
