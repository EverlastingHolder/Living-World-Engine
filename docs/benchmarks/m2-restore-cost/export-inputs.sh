#!/bin/sh
# Usage: sh export-inputs.sh TEMP_ROOT (contains A, B, TA, TB from archived commits).
set -eu
T=$1
export CARGO_HOME=/tmp/lwe-m2-cases-cargo-home
python3 - "$T" <<'PY'
from pathlib import Path
import sys
t = Path(sys.argv[1])
for version in ('A','B'):
    examples = t/version/'crates/lwe-sim/examples'
    s = (examples/'restore_perf.rs').read_text()
    needle = '    let snapshot = encode_snapshot(&engine).unwrap();'
    assert s.count(needle) == 2
    parts = s.split(needle)
    s = parts[0]
    for kind, tail in zip(('queue', 'events'), parts[1:]):
        s += needle + '\n    std::fs::write(format!("{}/' + kind + '-{size}.json", std::env::var("LWE_EXPORT").unwrap()), &snapshot).unwrap();' + tail
    (examples/'restore_inputs.rs').write_text(s)
PY
for V in A B; do
  mkdir "$T/inputs-$V"
  (cd "$T/$V" && CARGO_TARGET_DIR="$T/T$V" cargo +1.96.1 build --locked --offline --release --example restore_inputs)
  LWE_EXPORT="$T/inputs-$V" "$T/T$V/release/examples/restore_inputs" > "$T/export-$V.stdout"
done
