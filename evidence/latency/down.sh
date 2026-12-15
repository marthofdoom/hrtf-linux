#!/bin/bash
. "$(dirname "$0")/env.sh"
[ -f $ISO/pids ] && while read p; do kill $p 2>/dev/null; done <$ISO/pids
sleep 0.5
[ -f $ISO/pids ] && while read p; do kill -9 $p 2>/dev/null; done <$ISO/pids
case $ISO in /tmp/hlg/*) rm -rf $ISO ;; esac
