# Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.
# Runs "cargo test" and shows the reasons for failures in the summary of the run.
set -o pipefail
cargo test --locked "$@" 2>&1 | tee test.log && exit 0
grep -E "panicked at|^error|FAILED|did not happen" -A3 test.log | head -40 | tr -d '\r' |
  sed ':a;N;$!ba;s/%/%25/g;s/\n/%0A/g;s/^/::error::/'
exit 1
