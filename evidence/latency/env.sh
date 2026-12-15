# source me: isolated PipeWire env under /tmp/hlg/lat
ISO=/tmp/hlg/lat
export PYTHONUSERBASE=$(python3 -m site --user-base)
export XDG_RUNTIME_DIR=$ISO/run PIPEWIRE_RUNTIME_DIR=$ISO/run PULSE_RUNTIME_PATH=$ISO/run/pulse
export HOME=$ISO/home XDG_CONFIG_HOME=$ISO/home/.config XDG_STATE_HOME=$ISO/home/.state XDG_DATA_HOME=$ISO/home/.local/share
export XDG_CACHE_HOME=$ISO/home/.cache DBUS_SESSION_BUS_ADDRESS=disabled:
unset PIPEWIRE_NODE PULSE_SINK PULSE_SERVER PIPEWIRE_REMOTE PIPEWIRE_CONFIG_DIR PIPEWIRE_LATENCY PULSE_LATENCY_MSEC WAYLAND_DISPLAY
