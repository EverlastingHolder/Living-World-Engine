"""Check saved LWE-11 output and calculate preregistered ratios."""
from pathlib import Path
import ast
import re
import statistics

directory = Path(__file__).parent / "results"
runs = {}
for run in ("A1", "B1", "B2", "A2"):
    rows = {}
    for line in (directory / f"{run}.txt").read_text().splitlines():
        match = re.fullmatch(
            r"mode=(immediate|scheduled),n=(\d+),records=(\d+),events=(\d+),trace=(\d+),"
            r"now=1,world_unchanged=true,sha256=([0-9a-f]{64}),raw_ns=(\[.*\]),"
            r"min_ns=(\d+),median_ns=(\d+),max_ns=(\d+)", line)
        assert match, line
        mode, n, records, events, trace, digest, raw, low, median, high = match.groups()
        n = int(n)
        assert (int(records), int(events), int(trace)) == (n, n, n + 1)
        samples = ast.literal_eval(raw)
        assert len(samples) == 5 and all(x > 0 for x in samples)
        assert (min(samples), statistics.median(samples), max(samples)) == tuple(map(int, (low, median, high)))
        assert (mode, n) not in rows
        rows[mode, n] = digest, int(median)
    assert set(rows) == {(m, n) for m in ("immediate", "scheduled") for n in (1000, 2000, 4000)}
    runs[run] = rows

for key in runs["A1"]:
    assert len({rows[key][0] for rows in runs.values()}) == 1, key
for order, a, b in (("A→B", "A1", "B1"), ("B→A", "A2", "B2")):
    immediate = runs[a]["immediate", 4000][1] / runs[b]["immediate", 4000][1]
    growth = runs[b]["immediate", 4000][1] / runs[b]["immediate", 2000][1]
    control = runs[b]["scheduled", 4000][1] / runs[a]["scheduled", 4000][1]
    print(f"{order}: immediate speedup={immediate:.3f}x, B growth={growth:.3f}x, scheduled B/A={control:.3f}x")
    assert immediate >= 2 and growth < 3
