#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
umask 077
terraform validate
bash terraform.sh plan -input=false -out=builder.plan
