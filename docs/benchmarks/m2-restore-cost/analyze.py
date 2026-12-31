import hashlib, json, re, statistics, sys
from pathlib import Path
out, tmp = map(Path, sys.argv[1:])
def parse(run):
    result = {}
    assert (out/f'{run}.exit.txt').read_text().strip() == '0'
    for line in (out/f'{run}.raw.txt').read_text().splitlines()[1:]:
        m = re.fullmatch(r'restore_perf,kind=(\w+),size=(\d+),snapshot_bytes=(\d+),snapshot_sha256=([a-f0-9]+),warmups=2,repetitions=7,median_ns=(\d+),raw_ns=\[([\d,]+)\]', line)
        assert m, line
        kind, size, n, digest, med, raw = m.groups()
        samples = list(map(int,raw.split(',')))
        assert len(samples)==7 and statistics.median(samples)==int(med)
        result[kind,int(size)] = (int(n), digest, samples)
    assert len(result)==9
    return result
runs = {r:parse(r) for r in ('A1','B1','B2','A2')}
assert runs['A1'].keys()==runs['B1'].keys()==runs['B2'].keys()==runs['A2'].keys()
for v in ('A','B'):
    for key in runs[v+'1']:
        n,h,_ = runs[v+'1'][key]
        assert (n,h)==runs[v+'2'][key][:2]
        data=(tmp/f'inputs-{v}'/f"{key[0]}-{key[1] if key[0]=='queue' else key[1]//2}.json").read_bytes()
        assert len(data)==n and hashlib.sha256(data).hexdigest()==h
for key in runs['A1']:
    docs = [json.loads((tmp/f'inputs-{v}'/f"{key[0]}-{key[1] if key[0]=='queue' else key[1]//2}.json").read_bytes()) for v in ('A','B')]
    a,b = (d['bootstrap'] for d in docs)
    assert b['world'].pop('repair_calibrations') == {}
    assert a==b, key
    assert docs[0]['input_trace']==docs[1]['input_trace'], key
    expected = key[1] if key[0]=='queue' else key[1]//2+2
    assert all(len(d['input_trace'])==expected for d in docs)
print('Все 18 экспортов совпали с SHA-256 и размером timed-снимков; bootstrap и input_trace равны после удаления только пустого нового bootstrap.world.repair_calibrations из B.')
print()
print('| Нагрузка | A1 мс (min–max) | B1 мс (min–max) | B1/A1 | B2 мс (min–max) | A2 мс (min–max) | B2/A2 |')
print('|---|---:|---:|---:|---:|---:|---:|')
for key in runs['A1']:
    def fmt(run):
        s=runs[run][key][2]
        return f'{statistics.median(s)/1e6:.3f} ({min(s)/1e6:.3f}–{max(s)/1e6:.3f})'
    def ratio(x,y):
        return statistics.median(runs[x][key][2])/statistics.median(runs[y][key][2])
    print(f'| {key[0]} {key[1]} | {fmt("A1")} | {fmt("B1")} | {ratio("B1","A1"):.3f} | {fmt("B2")} | {fmt("A2")} | {ratio("B2","A2"):.3f} |')
print()
for r in runs:
    text=(out/f'{r}.stderr-time.txt').read_text()
    rss=re.search(r'(\d+)\s+maximum resident set size',text).group(1)
    print(f'{r}: RSS {rss} байт')
