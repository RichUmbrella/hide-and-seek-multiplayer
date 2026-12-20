#!/usr/bin/env python3
"""disasm.py EXE SYMS RVA...  Disassembles functions with names for calls and wide strings. SYMS is `pdbsyms.py PDB .` output."""
import bisect, re, struct, subprocess, sys
exe, syms, *rvas = sys.argv[1:]
d = open(exe, 'rb').read()
names = {}
for l in open(syms):
    a, n = l.split(' ', 1); names.setdefault(int(a, 16), n.strip())
keys = sorted(names)
pe = struct.unpack_from('<I', d, 0x3c)[0]; n = struct.unpack_from('<H', d, pe + 6)[0]; opt = struct.unpack_from('<H', d, pe + 20)[0]
base = struct.unpack_from('<Q', d, pe + 24 + 24)[0]
secs = [struct.unpack_from('<IIII', d, pe + 24 + opt + i * 40 + 8) for i in range(n)]
def off(r):
    for vs, va, rs, ro in secs:
        if va <= r < va + rs: return ro + r - va
def hint(r):
    if r in names: return names[r][:110]
    o = off(r)
    if o is None: return ''
    s = d[o:o + 120]
    w = s.decode('utf-16le', 'ignore').split('\0')[0]
    return repr(w) if len(w) > 1 and w.isascii() and w.isprintable() else ''
for r in rvas:
    r = int(r, 16); end = keys[bisect.bisect_right(keys, r)]
    print(f'== {names.get(r)}')
    out = subprocess.run(['objdump', '-d', '-M', 'intel', '--no-show-raw-insn', f'--start-address={base+r}', f'--stop-address={base+end}', exe], capture_output=True, text=True).stdout
    for l in out.splitlines():
        m = re.match(r'\s*([0-9a-f]+):\s+(.*)', l)
        if not m: continue
        t = re.search(r'(?:call|jmp|lea|mov|cmp).*?0x([0-9a-f]{9,})', m[2])
        h = hint(int(t[1], 16) - base) if t else ''
        print(f'{int(m[1],16)-base:x}: {re.sub(r" +"," ",m[2])}' + (f'   ; {h}' if h else ''))
