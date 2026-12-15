#!/bin/bash
# start isolated pipewire + wireplumber + pipewire-pulse + null sink driver
. "$(dirname "$0")/env.sh"
[ -e $ISO ] && { echo "$ISO exists"; exit 2; }
mkdir -m 700 -p $ISO/run/pulse $ISO/home/.config/wireplumber/wireplumber.conf.d $ISO/home/.config/pipewire/pipewire.conf.d $ISO/work
cat >$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/90-iso.conf <<'E2'
wireplumber.profiles = { main = { hardware.audio = disabled, hardware.bluetooth = disabled, hardware.video-capture = disabled } }
E2
cat >$XDG_CONFIG_HOME/pipewire/pipewire.conf.d/90-iso.conf <<'E2'
context.properties = { default.clock.rate = 48000 default.clock.allowed-rates = [ 48000 ] default.clock.min-quantum = 16 }
E2
setsid pipewire >$ISO/pipewire.log 2>&1 </dev/null & echo $! >>$ISO/pids
for _ in $(seq 50); do pw-cli info 0 >/dev/null 2>&1 && break; sleep 0.1; done
setsid wireplumber >$ISO/wp.log 2>&1 </dev/null & echo $! >>$ISO/pids
setsid pipewire-pulse >$ISO/pp.log 2>&1 </dev/null & echo $! >>$ISO/pids
pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=hlg.null media.class=Audio/Sink object.linger=true audio.position=[FL,FR] priority.session=3000 priority.driver=3000 node.driver=true }' >/dev/null 2>&1
for _ in $(seq 50); do pw-link -i 2>/dev/null | grep -q '^hlg.null:playback_FL' && break; sleep 0.1; done
pw-metadata -n default 0 default.configured.audio.sink '{"name":"hlg.null"}' Spa:String:JSON >/dev/null 2>&1
sleep 1
pw-cli ls Node | grep node.name
