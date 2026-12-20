"""Print RVAs of public symbols in a PDB: pdbsyms.py FILE.pdb REGEX"""
import re, struct, sys

def streams(p):
    bs, _, _, dl, _, bm = struct.unpack_from('<6I', p, 32)
    pages = lambda n: (n + bs - 1) // bs
    read = lambda ids, n: b''.join(p[i * bs:(i + 1) * bs] for i in ids)[:n]
    k = pages(dl)
    d = read(struct.unpack_from(f'<{k}I', p, bm * bs), dl)
    n = struct.unpack_from('<I', d)[0]
    sizes = [0 if s == 0xffffffff else s for s in struct.unpack_from(f'<{n}I', d, 4)]
    o, ids = 4 + 4 * n, []
    for s in sizes:
        ids.append(struct.unpack_from(f'<{pages(s)}I', d, o)); o += 4 * pages(s)
    return lambda i: read(ids[i], sizes[i])

def publics(path):
    st = streams(open(path, 'rb').read())
    dbi = st(3)
    symrec = struct.unpack_from('<H', dbi, 20)[0]
    sub = struct.unpack_from('<5i', dbi, 24)        # modinfo, contrib, secmap, files, tsm
    _, dbg, ec = struct.unpack_from('<I2i', dbi, 44)
    o = 64 + sum(sub) + ec
    sechdr = struct.unpack_from('<H', dbi, o + 10)[0]
    h = st(sechdr)
    va = [struct.unpack_from('<I', h, i + 12)[0] for i in range(0, len(h), 40)]
    r, o = st(symrec), 0
    while o + 4 <= len(r):
        ln, kind = struct.unpack_from('<HH', r, o)
        if kind == 0x110e:                          # S_PUB32
            _, off, seg = struct.unpack_from('<IIH', r, o + 4)
            if 0 < seg <= len(va):
                yield r[o + 14:r.index(b'\0', o + 14)].decode('latin1'), va[seg - 1] + off
        o += ln + 2

if __name__ == '__main__':
    rx = re.compile(sys.argv[2])
    for n, a in sorted(publics(sys.argv[1])):
        if rx.search(n): print(f'{a:#010x} {n}')
