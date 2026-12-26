"""Medians and ranges of `name key=value ...` lines, one row per name."""
import statistics as st, sys
rows, keys = {}, []
for line in open(sys.argv[1]):
    name, *pairs = line.split()
    for p in pairs:
        k, v = p.split("=")
        rows.setdefault(name, {}).setdefault(k, []).append(float(v))
        if k not in keys: keys.append(k)
def cell(v):
    if not v: return "-"
    f = lambda x: f"{x:.0f}" if abs(x) >= 100 else f"{x:.3g}"
    return f(st.median(v)) + (f" ({f(min(v))}-{f(max(v))})" if len(v) > 1 else "")
table = [["", *keys]] + [[n, *(cell(r.get(k)) for k in keys)] for n, r in rows.items()]
w = [max(len(r[i]) for r in table) for i in range(len(table[0]))]
for r in table: print("  ".join(c.ljust(n) for c, n in zip(r, w)).rstrip())
