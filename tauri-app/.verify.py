import io, re
from importlib.machinery import SourceFileLoader
chunk_mod = SourceFileLoader('chunk', '.chunk.py').load_module()

s = io.open('src/App.vue', encoding='utf-8').read()
si = s.index('<script setup lang="ts">')
ei = s.index('</script>')
script = s[si:ei]
chunks = chunk_mod.top_level_chunks(script)

names = [x.strip() for x in io.open('.missing.txt', encoding='utf-8') if x.strip()]
bad = []
for name in names:
    pat = re.compile(r'^(?:export\s+)?(?:const|let|var|function|async\s+function|interface|type)\s+' + re.escape(name) + r'\b')
    hit = None
    for a, b in chunks:
        body = script[a:b]
        if pat.match(body):
            hit = (a, b, body)
            break
    if hit is None:
        bad.append((name, 'NOT_FOUND', ''))
        continue
    a, b, body = hit
    depth = 0
    for ch in body:
        if ch in '([{': depth += 1
        elif ch in ')]}': depth -= 1
    stripped = body.rstrip()
    ok_end = stripped.endswith('}') or stripped.endswith(')') or stripped.endswith(';') or stripped.endswith(',')
    if depth != 0 or not ok_end:
        bad.append((name, f'depth={depth} end={stripped[-20:]!r}', body.split(chr(10))[0][:50]))

print('校验:', len(names), '项；可疑:', len(bad))
for x in bad:
    print('  ', x)
