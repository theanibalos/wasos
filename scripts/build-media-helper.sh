#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

src="crates/wasos-media/helper/wasos_media_helper.c"
out_dir="${CARGO_TARGET_DIR:-$PWD/target}"
out="$out_dir/wasos-media-helper"

for tool in cc pkg-config; do
    command -v "$tool" >/dev/null 2>&1 || {
        echo "build-media-helper: falta $tool" >&2
        exit 1
    }
done

pkgs=(libavformat libavcodec libavutil libswresample libswscale libjpeg libwebp)
if ! pkg-config --exists "${pkgs[@]}"; then
    echo "build-media-helper: faltan bibliotecas FFmpeg de desarrollo (${pkgs[*]})" >&2
    exit 1
fi

mapfile -t cflags < <(pkg-config --cflags "${pkgs[@]}" | tr ' ' '\n' | sed '/^$/d')
mapfile -t libs < <(pkg-config --libs "${pkgs[@]}" | tr ' ' '\n' | sed '/^$/d')

mkdir -p "$out_dir"
tmp="$out.$$"
trap 'rm -f "$tmp"' EXIT

cc -O2 -Wall -Wextra -Werror -fstack-protector-strong -D_FORTIFY_SOURCE=2 -fPIE -pie \
    "${cflags[@]}" "$src" -o "$tmp" "${libs[@]}"
mv "$tmp" "$out"
echo "build-media-helper: $out"
