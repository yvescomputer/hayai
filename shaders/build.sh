#!/bin/sh
# Shaders are compiled ahead of time and checked in, so building Hayai needs no shader compiler.
cd "$(dirname "$0")" && mkdir -p spv
for f in *.vert *.frag; do glslc --target-env=vulkan1.3 -O "$f" -o "spv/$f.spv" && spirv-val --target-env vulkan1.3 --scalar-block-layout "spv/$f.spv" || exit 1; done
