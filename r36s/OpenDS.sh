#!/bin/bash
# ArkOS / R36S launcher for openDS. Copy to /roms/ports/ together with the `openDS` folder that holds
# the aarch64 `opends-play` binary and your own Dark Souls PTDE data (dvdbnd0..3.bhd5/.bdt) in DATA/.
DIR="$(dirname "$0")/openDS"
cd "$DIR" || exit 1
export SDL_VIDEODRIVER=kmsdrm
export OPENDS_LOG=1
mkdir -p ./cache
./opends-play ./DATA --low --tex 128 --far 120 --cache ./cache "$@" > opends.log 2>&1
