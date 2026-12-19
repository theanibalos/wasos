#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
umask 077
ca=$(mktemp)
trap 'rm -f "$ca"' EXIT
ssh -F /dev/null -o BatchMode=yes -o StrictHostKeyChecking=yes root@192.168.1.86 cat /etc/pve/pve-root-ca.pem > "$ca"
export SSL_CERT_FILE="$ca"
terraform "$@"
