#!/usr/bin/env python3
"""Apply human-readable edits to My Hero Academia: All's Justice DB JSON files.

  dbedit.py apply EDITS.txt --db VANILLA_DB --out OUT [--changes FILE] [--locale DIR] [--check]
  dbedit.py show FILE.json PATH --db VANILLA_DB [--locale DIR]

Every edit names the vanilla value it expects. If your vanilla export holds something else, nothing is written.
Edited files go to OUT/HeroGame/Content/DB/..., ready for pakbuild. Python 3.8+, standard library only.
See README.md for the edit file syntax.
"""
import argparse, importlib.util, json, os, re, sys, unicodedata

HERE = os.path.dirname(os.path.abspath(__file__))


class EditError(Exception):
    pass


def die(msg):
    sys.exit('dbedit: error: ' + msg)


# ---------- locale (optional) ----------

def load_locale(path):
    """Load ajlocale.py from a folder or file. Returns the module or None."""
    cands = [path] if path else [os.path.join(HERE, '..', '..', 'locale')]
    for c in cands:
        f = c if c.endswith('.py') else os.path.join(c, 'ajlocale.py')
        if os.path.isfile(f):
            spec = importlib.util.spec_from_file_location('ajlocale', f)
            mod = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(mod)
            return mod
    if path:
        die(f'--locale {path}: no ajlocale.py there')
    return None


def norm(s):
    return unicodedata.normalize('NFKC', s).strip().casefold()


# ---------- edit file parsing ----------

def tokens(s):
    """Split on whitespace, keeping "quoted strings" (with \\" and \\\\ escapes) as one token."""
    out, i = [], 0
    while i < len(s):
        if s[i].isspace():
            i += 1
            continue
        if s[i] == '"':
            j, buf = i + 1, []
            while j < len(s) and s[j] != '"':
                if s[j] == '\\' and j + 1 < len(s):
                    j += 1
                buf.append(s[j])
                j += 1
            if j >= len(s):
                raise EditError('unclosed quote')
            out.append((''.join(buf), True, i, j + 1))
            i = j + 1
        else:
            j = i
            while j < len(s) and not s[j].isspace():
                j += 1
            out.append((s[i:j], False, i, j))
            i = j
    return out


def parse_path(p):
    """Path text -> list of segments. A segment is ('key', [names]) or ('index', [ints] or None for all).
    Separators: '.', '[N]'. Use "..." around a key that holds '.', '[' or '{'. {a,b} = several keys."""
    segs, i, n = [], 0, len(p)
    while i < n:
        c = p[i]
        if c == '.':
            i += 1
            continue
        if c == '[':
            j = p.find(']', i)
            if j < 0:
                raise EditError(f'unclosed [ in {p!r}')
            body = p[i + 1:j].strip()
            if body == '*':
                segs.append(('index', None))
            else:
                try:
                    segs.append(('index', [int(x) for x in body.split(',')]))
                except ValueError:
                    raise EditError(f'bad index [{body}] in {p!r}')
            i = j + 1
            continue
        if c == '"':
            j, buf = i + 1, []
            while j < n and p[j] != '"':
                if p[j] == '\\' and j + 1 < n:
                    j += 1
                buf.append(p[j])
                j += 1
            if j >= n:
                raise EditError(f'unclosed quote in {p!r}')
            segs.append(('key', [''.join(buf)]))
            i = j + 1
            continue
        if c == '{':
            j = p.find('}', i)
            if j < 0:
                raise EditError(f'unclosed {{ in {p!r}')
            segs.append(('key', [x.strip() for x in p[i + 1:j].split(',')]))
            i = j + 1
            continue
        j = i
        while j < n and p[j] not in '.[':
            j += 1
        segs.append(('key', [p[i:j].strip()]))
        i = j
    if not segs:
        raise EditError('empty key path')
    return segs


def clean_rel(f):
    f = f.replace('\\', '/').lstrip('/')
    for pre in ('HeroGame/Content/DB/', 'Content/DB/', 'DB/'):
        if f.startswith(pre):
            f = f[len(pre):]
    if '..' in f.split('/'):
        raise EditError(f'.. not allowed in file path {f!r}')
    return f


def parse_edits(text, name='edits'):
    """Returns a list of items: ('head', text) | ('note', text) | ('edit', file, path_text, old, new, lineno)."""
    items, cur = [], None
    for no, raw in enumerate(text.splitlines(), 1):
        line = raw.strip()
        where = f'{name}:{no}'
        if not line or line.startswith('#'):
            continue
        try:
            if line.startswith('=='):
                items.append(('head', line.strip('= ').strip()))
                continue
            if line.startswith('*'):
                items.append(('note', line[1:].strip()))
                continue
            if line.startswith('@'):
                cur = clean_rel(line[1:].strip())
                if not cur.lower().endswith('.json'):
                    raise EditError(f'@ needs a .json file, got {cur!r}')
                continue
            toks = tokens(line)
            arrows = [k for k, t in enumerate(toks) if t[0] == '->' and not t[1]]
            if len(arrows) != 1:
                raise EditError('expected one "->" (write PATH OLD -> NEW)')
            a = arrows[0]
            if a < 2 or a != len(toks) - 2:
                raise EditError('expected PATH OLD -> NEW, with exactly one value after "->" (quote values with spaces)')
            old, new = toks[a - 1], toks[a + 1]
            head = toks[:a - 1]
            f = cur
            if not head[0][1] and head[0][0].lower().endswith('.json') and len(head) > 1:
                f = clean_rel(head[0][0])
                head = head[1:]
            if f is None:
                raise EditError('no file: start the line with FILE.json or put "@ FILE.json" above it')
            path_text = line[head[0][2]:head[-1][3]].strip()
            items.append(('edit', f, path_text, old, new, where))
        except EditError as e:
            raise EditError(f'{where}: {e}\n  {raw}')
    return items


# ---------- JSON handling ----------

def nodup(pairs):
    keys = [k for k, _ in pairs]
    dup = {k for k in keys if keys.count(k) > 1}
    if dup:
        raise EditError(f'duplicate keys {sorted(dup)}: refusing to rewrite this file')
    return dict(pairs)


class DBFile:
    def __init__(self, path):
        raw = open(path, 'rb').read()
        self.bom = raw.startswith(b'\xef\xbb\xbf')
        text = raw.decode('utf-8-sig')
        self.crlf = '\r\n' in text
        self.final_nl = text.endswith('\n')
        m = re.search(r'\n([ \t]+)\S', text)  # keep the file's indent: a tab or N spaces (2 if unknown)
        self.indent = 2 if not m else '\t' if m.group(1).startswith('\t') else len(m.group(1))
        self.data = json.loads(text, object_pairs_hook=nodup)

    def dump(self):
        s = json.dumps(self.data, ensure_ascii=False, indent=self.indent)
        if self.final_nl:
            s += '\n'
        if self.crlf:
            s = s.replace('\n', '\r\n')
        return (b'\xef\xbb\xbf' if self.bom else b'') + s.encode('utf-8')


def fmt_path(parts):
    out = ''
    for p in parts:
        if isinstance(p, int):
            out += f'[{p}]'
        else:
            q = f'"{p}"' if any(c in p for c in '.[]{}"') else p
            out += ('.' if out else '') + q
    return out


def find_key(node, name, loc):
    """Find a dict key by exact name, then NFKC/case-insensitive match, then English name from the locale."""
    if name in node:
        return name
    n = norm(name)
    hits = [k for k in node if norm(k) == n]
    if not hits and loc:
        hits = [k for k in node if norm(loc.tr_key(k)) == n]
    if len(hits) == 1:
        return hits[0]
    if len(hits) > 1:
        raise EditError(f'{name!r} matches several keys: {hits}')
    return None


def resolve(data, segs, loc):
    """Expand a parsed path into concrete paths (lists of str/int) that exist in data."""
    paths = [([], data)]
    for kind, vals in segs:
        nxt = []
        for parts, node in paths:
            here = fmt_path(parts) or '(top)'
            if kind == 'index':
                if not isinstance(node, list):
                    raise EditError(f'{here} is not a list, cannot use [..]')
                idx = range(len(node)) if vals is None else vals
                for i in idx:
                    if not -len(node) <= i < len(node):
                        raise EditError(f'{here} has {len(node)} entries, no [{i}]')
                    i = i % len(node)
                    nxt.append((parts + [i], node[i]))
            else:
                if not isinstance(node, dict):
                    raise EditError(f'{here} is a {type(node).__name__}, not an object; key {vals[0]!r} needs one')
                for v in vals:
                    k = find_key(node, v, loc)
                    if k is None:
                        some = ', '.join(list(node)[:12])
                        hint = '' if loc else ' (English names need the locale: --locale)'
                        raise EditError(f'no key {v!r} under {here}{hint}. Keys there: {some}'
                                        + (' ...' if len(node) > 12 else ''))
                    nxt.append((parts + [k], node[k]))
        paths = nxt
    return [p for p, _ in paths]


def get_at(data, parts):
    node = data
    for p in parts[:-1]:
        node = node[p]
    return node, parts[-1]


def show(v):
    return json.dumps(v, ensure_ascii=False) if not isinstance(v, str) else v


def matches(cur, old, quoted):
    """Does the current JSON value equal the expected old value text?"""
    if isinstance(cur, str):
        return cur == old
    if quoted:
        return False
    if isinstance(cur, bool):
        return old.lower() == str(cur).lower()
    if cur is None:
        return old.lower() == 'null'
    if isinstance(cur, (int, float)):
        try:
            return float(old) == float(cur)
        except ValueError:
            return False
    try:
        return json.loads(old) == cur
    except ValueError:
        return False


def convert(cur, new, quoted):
    """New value text -> JSON value of the same type as the current value."""
    if isinstance(cur, str):
        return new
    if quoted:
        raise EditError(f'the value is a {type(cur).__name__}, but the new value is quoted text')
    if isinstance(cur, bool):
        if new.lower() not in ('true', 'false'):
            raise EditError(f'the value is true/false, got {new!r}')
        return new.lower() == 'true'
    if isinstance(cur, (int, float)):
        try:
            return int(new) if re.fullmatch(r'-?\d+', new) and isinstance(cur, int) else float(new)
        except ValueError:
            raise EditError(f'the value is a number, got {new!r}')
    try:
        return json.loads(new)
    except ValueError:
        raise EditError(f'cannot read {new!r} as JSON')


# ---------- commands ----------

def find_db(d):
    for c in (os.path.join(d, 'HeroGame', 'Content', 'DB'), os.path.join(d, 'Content', 'DB'), os.path.join(d, 'DB')):
        if os.path.isdir(c):
            return c
    return d


def english(loc, parts):
    if not loc:
        return None
    t = fmt_path(parts)
    e = '.'.join(loc.tr_key(p) if isinstance(p, str) else f'[{p}]' for p in parts).replace('.[', '[')
    return e if e != t else None


def cmd_apply(a):
    loc = load_locale(a.locale)
    db = find_db(a.db)
    try:
        items = parse_edits(open(a.edits, encoding='utf-8-sig').read(), os.path.basename(a.edits))
    except EditError as e:
        die(str(e))
    files, done, errors, report = {}, {}, [], []
    last_file = None
    for it in items:
        if it[0] == 'head':
            report += ['', it[1], '-' * len(it[1])]
            last_file = None
            continue
        if it[0] == 'note':
            report.append(f'  * {it[1]}')
            continue
        _, rel, path_text, (old, oq, *_), (new, nq, *_), where = it
        try:
            if rel not in files:
                src = os.path.join(db, *rel.split('/'))
                if not os.path.isfile(src):
                    raise EditError(f'{rel}: not in your vanilla export ({src})')
                try:
                    files[rel] = DBFile(src)
                except ValueError as e:
                    raise EditError(f'{rel}: not valid JSON: {e}')
            jf = files[rel]
            for parts in resolve(jf.data, parse_path(path_text), loc):
                key = (rel, tuple(parts))
                if key in done:
                    raise EditError(f'{fmt_path(parts)} is already edited at {done[key]}')
                node, k = get_at(jf.data, parts)
                cur = node[k]
                if isinstance(cur, (dict, list)):
                    raise EditError(f'{fmt_path(parts)} is {"an object" if isinstance(cur, dict) else "a list"}, '
                                    'not a single value')
                if not matches(cur, old, oq):
                    exp = json.dumps(old, ensure_ascii=False) if oq else old
                    raise EditError(f'{fmt_path(parts)}: expected {exp}, vanilla has '
                                    f'{json.dumps(cur, ensure_ascii=False)}')
                node[k] = convert(cur, new, nq)
                done[key] = where
                if rel != last_file:
                    report.append(rel)
                    last_file = rel
                en = english(loc, parts)
                report.append(f'  {fmt_path(parts)}: {show(cur)} -> {show(node[k])}' + (f'   ({en})' if en else ''))
        except EditError as e:
            errors.append(f'{where}: {e}')
    if errors:
        print(f'dbedit: {len(errors)} problem(s), nothing written:', file=sys.stderr)
        for e in errors:
            print('  ' + e, file=sys.stderr)
        sys.exit(1)
    while report and report[0] == '':
        report.pop(0)
    text = '\n'.join(report) + '\n'
    print(text, end='')
    if a.changes:
        open(a.changes, 'w', encoding='utf-8').write(text)
    if a.check:
        print(f'check only: {len(done)} values in {len(files)} files match vanilla. Nothing written')
        return
    for rel, jf in sorted(files.items()):
        dst = os.path.join(a.out, 'HeroGame', 'Content', 'DB', *rel.split('/'))
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        open(dst, 'wb').write(jf.dump())
    print(f'{len(done)} values changed in {len(files)} files -> {os.path.join(a.out, "HeroGame", "Content", "DB")}')


def cmd_show(a):
    loc = load_locale(a.locale)
    rel = clean_rel(a.file)
    src = os.path.join(find_db(a.db), *rel.split('/'))
    try:
        jf = DBFile(src)
        for parts in resolve(jf.data, parse_path(a.path), loc):
            node, k = get_at(jf.data, parts)
            v = node[k]
            en = english(loc, parts)
            val = show(v) if not isinstance(v, (dict, list)) else json.dumps(v, ensure_ascii=False)[:200]
            print(f'{fmt_path(parts)} = {val}' + (f'   ({en})' if en else ''))
    except (EditError, OSError) as e:
        die(str(e))


def main(argv=None):
    ap = argparse.ArgumentParser(prog='dbedit', description=__doc__.split('\n')[0])
    sub = ap.add_subparsers(dest='cmd', required=True)
    p = sub.add_parser('apply', help='check and apply an edit file')
    p.add_argument('edits', help='edit file (UTF-8 text)')
    p.add_argument('--db', required=True, help='your vanilla export: its DB folder, or a folder holding HeroGame/Content/DB')
    p.add_argument('--out', help='output folder; files go to OUT/HeroGame/Content/DB/...')
    p.add_argument('--changes', metavar='FILE', help='also write the changes list here')
    p.add_argument('--locale', metavar='DIR', help='folder with ajlocale.py, for English key names '
                   '(default: ../../locale next to this tool, if present)')
    p.add_argument('--check', action='store_true', help='only check the old values; write nothing')
    s = sub.add_parser('show', help='print values at a path, to write edits')
    s.add_argument('file', help='DB file, relative to DB/')
    s.add_argument('path', help='key path, e.g. "Health.ゲージ最大量" or "{a,b}.Group_Basic.DamageValue"')
    s.add_argument('--db', required=True)
    s.add_argument('--locale', metavar='DIR')
    a = ap.parse_args(argv)
    if a.cmd == 'apply' and not a.check and not a.out:
        ap.error('apply needs --out (or --check)')
    {'apply': cmd_apply, 'show': cmd_show}[a.cmd](a)


if __name__ == '__main__':
    main()
