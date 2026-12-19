#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
umask 077
host=root@192.168.1.86
pve() {
    ssh -F /dev/null -o BatchMode=yes -o StrictHostKeyChecking=yes "$host" "$@"
}
ip=$(pve qm guest cmd 270 network-get-interfaces | python3 -c '
import json,sys,ipaddress
addresses = [a["ip-address"] for nic in json.load(sys.stdin) for a in nic.get("ip-addresses",[])
             if ipaddress.ip_address(a["ip-address"]) in ipaddress.ip_network("192.168.1.0/24")]
ip, = addresses
print(ip)')
key=$(pve qm guest exec 270 -- cat /etc/ssh/ssh_host_ed25519_key.pub | python3 -c '
import json, sys
key = json.load(sys.stdin)["out-data"].split()
assert key[0]=="ssh-ed25519"
print(*key[:2])')
printf '%s %s\n' "$ip" "$key" > known_hosts
printf '[builder]\n%s ansible_user=anibalos ansible_python_interpreter=/usr/bin/python3\n' "$ip" > inventory.ini
export ANSIBLE_LOCAL_TEMP=$(mktemp -d)
trap 'rm -rf "$ANSIBLE_LOCAL_TEMP"' EXIT
export ANSIBLE_SSH_ARGS="-F /dev/null -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$PWD/known_hosts"
ansible-playbook -i inventory.ini playbook.yml
