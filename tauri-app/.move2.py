import io, re
from importlib.machinery import SourceFileLoader
chunk_mod = SourceFileLoader('chunk', '.chunk.py').load_module()

APP='src/App.vue'
TV='src/views/ToolsView.vue'

def take(name):
    s = io.open(APP, encoding='utf-8').read()
    si = s.index('<script setup lang="ts">')
    ei = s.index('</script>')
    script = s[si:ei]
    pat = re.compile(r'^(?:export\s+)?(?:const|let|var|function|async\s+function|interface|type)\s+' + re.escape(name) + r'\b')
    for a, b in chunk_mod.top_level_chunks(script):
        body = script[a:b]
        if pat.match(body):
            new_script = script[:a] + script[b:]
            io.open(APP,'w',encoding='utf-8').write(s[:si] + new_script + s[ei:])
            return body
    return None

import sys
names = [x.strip() for x in io.open(sys.argv[1] if len(sys.argv)>1 else '.missing.txt', encoding='utf-8') if x.strip()]
tv = io.open(TV, encoding='utf-8').read()
moved, missing = 0, []
for name in names:
    body = take(name)
    if body is None:
        missing.append(name)
        continue
    k = tv.rindex('</script>')
    tv = tv[:k] + body + '\n' + tv[k:]
    moved += 1
io.open(TV,'w',encoding='utf-8').write(tv)
print('已搬:', moved, '未找到:', missing)
