#!/bin/bash
# usage: bench.sh label prefsfile url...
export LD_LIBRARY_PATH=/workspace/work/servotest/root/usr/lib/aarch64-linux-gnu __EGL_VENDOR_LIBRARY_DIRS=/workspace/work/servotest/root/usr/share/glvnd/egl_vendor.d XDG_RUNTIME_DIR=/tmp/xdg LIBGL_ALWAYS_SOFTWARE=1
L=$1; P=$2; shift 2
for u in "$@"; do n=$(echo $u | sed 's#https\?://##; s#[^a-zA-Z0-9]#_#g' | cut -c1-30)
 S=$(date +%s.%N); timeout 60 /workspace/work/servotest/servo/servoshell -z -x --temporary-storage ${P:+--prefs-file=$P} -o ${L}_$n.png --window-size 1280x800 "$u" > ${L}_$n.log 2>&1; rc=$?
 E=$(date +%s.%N); printf "%s %-32s rc=%s %ss errs=%s\n" $L $n $rc $(python3 -c "print(round($E-$S,1))") $(grep -c "Error at" ${L}_$n.log)
done
