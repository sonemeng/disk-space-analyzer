import io, re, sys

APP='src/App.vue'
TV='src/views/ToolsView.vue'

def find_def(text, name):
    """返回 (start, end) —— 定义在 text 中的字符区间（含结尾换行）。"""
    pat = re.compile(r'^(?:export\s+)?(?:const|let|var|function|async\s+function|interface|type)\s+' + re.escape(name) + r'\b', re.M)
    m = pat.search(text)
    if not m:
        return None
    start = m.start()
    i = m.end()
    # 跳过可能的泛型/参数，直到遇到 { 或 = 或 ; 或行尾
    depth = 0
    seen_open = False
    while i < len(text):
        ch = text[i]
        if ch in '([{':
            depth += 1
            seen_open = True
        elif ch in ')]}':
            depth -= 1
            if depth == 0 and seen_open:
                # 定义结束：吃掉行尾
                j = text.find('\n', i)
                return start, (len(text) if j < 0 else j + 1)
        elif ch == '\n':
            if depth == 0:
                # 单行定义（const X = 1 / type X = ...）
                return start, i + 1
        i += 1
    return start, len(text)

def move(names):
    app = io.open(APP, encoding='utf-8').read()
    tv = io.open(TV, encoding='utf-8').read()
    moved, missing = [], []
    for name in names:
        r = find_def(app, name)
        if not r:
            missing.append(name)
            continue
        a, b = r
        block = app[a:b]
        app = app[:a] + app[b:]
        # 插到 ToolsView 的 </script> 之前
        k = tv.rindex('</script>')
        tv = tv[:k] + block + '\n' + tv[k:]
        moved.append(name)
    io.open(APP,'w',encoding='utf-8').write(app)
    io.open(TV,'w',encoding='utf-8').write(tv)
    print('已搬:', len(moved))
    if missing:
        print('未找到:', ' '.join(missing))

if __name__ == '__main__':
    names = [x.strip() for x in io.open(sys.argv[1], encoding='utf-8') if x.strip()]
    move(names)
