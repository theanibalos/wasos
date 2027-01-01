#!/bin/sh
# Ejecutar con el binario de pruebas de wasos-https. Solo consultas de ruta, sin TCP.
set -eu
"$1" --list | grep -Fx "route::linux::kernel_routes: test"
WASOS_ROUTE_CASE=uplink "$1" --exact route::linux::kernel_routes
unshare -Urn sh -eus -- "$1" <<'LAB'
check() {
    WASOS_ROUTE_CASE="$1" "$bin" --exact route::linux::kernel_routes
}
bin=$1
ip link set lo up
ip link add lab type dummy
ip link set lab up
ip addr add 192.0.2.2/24 dev lab
ip -6 addr add 2001:db8::2/64 dev lab nodad
ip route add default via 192.0.2.1
ip -6 route add default via 2001:db8::1
check default
ip addr add 93.184.216.1/24 dev lab
ip -6 addr add 2606:4700:4700::2/64 dev lab nodad
check internal
ip addr del 93.184.216.1/24 dev lab
ip -6 addr del 2606:4700:4700::2/64 dev lab
check default
ip addr add 93.184.216.34/32 dev lab
ip -6 addr add 2606:4700:4700::1111/128 dev lab nodad
check internal
ip addr del 93.184.216.34/32 dev lab
ip -6 addr del 2606:4700:4700::1111/128 dev lab
check default
ip link add vpn type dummy
ip link set vpn up
ip addr add 198.51.100.2/24 dev vpn
ip -6 addr add 2001:db8:1::2/64 dev vpn nodad
ip rule add pref 100 lookup 100
ip -6 rule add pref 100 lookup 100
ip route add default via 198.51.100.1 dev vpn table 100
ip -6 route add default via 2001:db8:1::1 dev vpn table 100
check internal
LAB
