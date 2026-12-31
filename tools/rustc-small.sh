#!/bin/sh
# Used by build.sh as Cargo's RUSTC_WRAPPER. Leaves out parts of the libraries that LumaPort never
# uses and for which Slint offers no setting:
#   parley_engine  dictionaries for splitting Thai, Khmer, Lao, Burmese, Chinese and Japanese into
#                  words (3 MB). LumaPort's own text is English; names in those languages still show.
#   resvg, image   photos inside drawings, and JPEG. LumaPort's pictures are all drawings (SVG).
# Cargo doesn't notice a change of this file: delete the target folder after one.
unused= crate=
for arg; do
    if [ "$crate" = next ]; then crate=$arg; break; fi
    if [ "$arg" = --crate-name ]; then crate=next; fi
done
case $crate in
parley_engine) unused='feature="complex-scripts"' ;;
resvg) unused='feature="raster-images"' ;;
image) unused='feature="jpeg"' ;;
esac
if [ -n "$unused" ]; then
    n=$#
    while [ "$n" -gt 0 ]; do
        arg=$1; shift; n=$((n - 1))
        if [ "$arg" = --cfg ] && [ "${1:-}" = "$unused" ]; then
            shift; n=$((n - 1))
        else
            set -- "$@" "$arg"
        fi
    done
fi
# The program shouldn't name this PC's folders.
here=$(dirname "$(dirname "$0")")
exec "$@" --remap-path-prefix="$(dirname "$here")=/build"
