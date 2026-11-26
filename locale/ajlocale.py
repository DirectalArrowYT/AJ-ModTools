#!/usr/bin/env python3
"""English for the Japanese in All's Justice's Lua scripts and DB json files.

The locale files hold English only, keyed by a fingerprint of the Japanese text (lines.tsv), plus a glossary of short
terms used in parameter names (terms.tsv). Run the tool on your own export of the game:

  ajlocale.py annotate <export>/HeroGame/Content <out>   copy Script/ and DB/ to <out> with English added
  ajlocale.py lookup "Melee.空中[0].追従終了後のホーミング性能.最終速度（垂直）"
  ajlocale.py missing <export>/HeroGame/Content          list Japanese text that has no English yet (TSV)

annotate writes:
  - .lua files with "-- EN: ..." after each Japanese comment, and the English name of each Japanese parameter key;
  - .en.json next to each DB .json, with keys and Japanese values in English (for reading; the game reads the original).
"""
import hashlib, json, os, re, sys, unicodedata

HERE = os.path.dirname(os.path.abspath(__file__))
JP = re.compile(r'[぀-ヿ㐀-鿿＀-￯]')
SPLIT = re.compile(r'(\.|\[\d*\])')


def norm(s):
    return unicodedata.normalize('NFKC', s).strip()


def fp(s):
    """Fingerprint of a Japanese text: first 16 hex digits of SHA-1 of the NFKC-normalised text."""
    return hashlib.sha1(norm(s).encode('utf-8')).hexdigest()[:16]


def load_tsv(name):
    d = {}
    p = os.path.join(HERE, name)
    if os.path.exists(p):
        for line in open(p, encoding='utf-8'):
            if line.startswith('#') or '\t' not in line:
                continue
            k, v = line.rstrip('\n').split('\t', 1)
            if v:
                d[k] = v
    return d


TERMS = {norm(k): v for k, v in load_tsv('terms.tsv').items()}
LINES = load_tsv('lines.tsv')


def has_jp(s):
    return bool(JP.search(s))


def tr_text(s):
    """English for a whole Japanese text (comment, value or term), or None."""
    n = norm(s)
    return TERMS.get(n) or LINES.get(fp(n))


def tr_key(key):
    """English for a dotted parameter key; each Japanese segment is translated on its own."""
    if not has_jp(key):
        return key
    whole = tr_text(key)
    if whole:
        return whole
    out = []
    for part in SPLIT.split(key):
        if has_jp(part):
            out.append(tr_text(part) or part)
        else:
            out.append(part)
    return ''.join(out)


STR = re.compile(r'"((?:[^"\\]|\\.)*)"')


def split_comment(line):
    """Split a Lua line into code and comment (outside string literals)."""
    i, q = 0, None
    while i < len(line):
        c = line[i]
        if q:
            if c == '\\':
                i += 1
            elif c == q:
                q = None
        elif c in '"\'':
            q = c
        elif line.startswith('--', i):
            return line[:i], line[i:]
        i += 1
    return line, ''


def comment_text(comment):
    return comment.lstrip('-').strip()


def annotate_lua(src, dst):
    out = []
    for line in open(src, encoding='utf-8', errors='replace'):
        line = line.rstrip('\n')
        code, comment = split_comment(line)
        notes = []
        for m in STR.findall(code):
            if has_jp(m):
                notes.append(tr_key(m))
        if comment and has_jp(comment):
            en = tr_text(comment_text(comment))
            if en:
                notes.append(en)
        out.append(line + ('  -- EN: ' + ' | '.join(notes) if notes else ''))
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    open(dst, 'w', encoding='utf-8').write('\n'.join(out) + '\n')


def tr_json(o):
    if isinstance(o, dict):
        return {tr_key(k): tr_json(v) for k, v in o.items()}
    if isinstance(o, list):
        return [tr_json(v) for v in o]
    if isinstance(o, str) and has_jp(o):
        return tr_text(o) or tr_key(o)
    return o


def walk(root, ext):
    for r, _, fs in os.walk(root):
        for f in sorted(fs):
            if f.endswith(ext) and not f.endswith('.en.json'):
                yield os.path.join(r, f)


def annotate(content, out):
    n = 0
    for sub, ext in (('Script', '.lua'), ('DB', '.json')):
        base = os.path.join(content, sub)
        for p in walk(base, ext):
            rel = os.path.relpath(p, content)
            if ext == '.lua':
                annotate_lua(p, os.path.join(out, rel))
            else:
                try:
                    data = json.load(open(p, encoding='utf-8-sig'))
                except ValueError:
                    continue
                dst = os.path.join(out, rel[:-5] + '.en.json')
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                json.dump(tr_json(data), open(dst, 'w', encoding='utf-8'), ensure_ascii=False, indent=2)
            n += 1
    print(f'{n} files written to {out}')


def collect(content):
    """Every Japanese text in the export: (kind, text) with kind term (key segment), line (comment) or value."""
    seen = {}

    def add(kind, s):
        s = norm(s)
        if has_jp(s) and s not in seen:
            seen[s] = kind

    def key(k):
        for part in SPLIT.split(k):
            add('term', part)

    for p in walk(os.path.join(content, 'Script'), '.lua'):
        for line in open(p, encoding='utf-8', errors='replace'):
            code, comment = split_comment(line.rstrip('\n'))
            for m in STR.findall(code):
                key(m)
            if comment:
                add('line', comment_text(comment))

    def jw(o):
        if isinstance(o, dict):
            for k, v in o.items():
                key(k)
                jw(v)
        elif isinstance(o, list):
            for v in o:
                jw(v)
        elif isinstance(o, str):
            if len(norm(o)) <= 24 and '\n' not in o:
                add('term', o)
            else:
                add('line', o)

    for p in walk(os.path.join(content, 'DB'), '.json'):
        try:
            jw(json.load(open(p, encoding='utf-8-sig')))
        except ValueError:
            pass
    return seen


def missing(content):
    for s, kind in collect(content).items():
        if not tr_text(s):
            print(f'{kind}\t{fp(s)}\t{s}')


def main(a):
    if len(a) >= 3 and a[0] == 'annotate':
        annotate(a[1], a[2])
    elif len(a) >= 2 and a[0] == 'lookup':
        print(tr_key(' '.join(a[1:])))
    elif len(a) >= 2 and a[0] == 'missing':
        missing(a[1])
    else:
        print(__doc__)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
