import io, re

def top_level_chunks(text):
    """按「顶层语句」切块。返回 [(start_char, end_char)]。

    逐字符扫描，跳过字符串/模板串/注释，维护括号深度；
    深度回到 0 且当前行结束时即为一个顶层语句的边界。
    """
    i, n = 0, len(text)
    depth = 0
    start = 0
    out = []
    state = None  # None | "'" | '"' | '`' | '//' | '/*'
    while i < n:
        ch = text[i]
        nxt = text[i+1] if i+1 < n else ''
        if state is None:
            if ch in '\'"`':
                state = ch
            elif ch == '/' and nxt == '/':
                state = '//'
                i += 1
            elif ch == '/' and nxt == '*':
                state = '/*'
                i += 1
            elif ch in '([{':
                depth += 1
            elif ch in ')]}':
                depth -= 1
            elif ch == '\n' and depth == 0:
                out.append((start, i+1))
                start = i+1
        elif state in ('\'', '"', '`'):
            if ch == '\\':
                i += 1
            elif ch == state:
                state = None
        elif state == '//':
            if ch == '\n':
                state = None
                if depth == 0:
                    out.append((start, i+1))
                    start = i+1
        elif state == '/*':
            if ch == '*' and nxt == '/':
                state = None
                i += 1
        i += 1
    if start < n:
        out.append((start, n))
    return out

if __name__ == '__main__':
    s = io.open('src/App.vue', encoding='utf-8').read()
    script = s[s.index('<script setup lang="ts">'):s.index('</script>')]
    chunks = top_level_chunks(script)
    print('顶层语句块数:', len(chunks))
    # 抽检 10 个，打印首行，确认切分没把函数切碎
    for a, b in chunks[:6] + chunks[-4:]:
        first = script[a:b].split('\n')[0][:70]
        print(f'  {script.count(chr(10), 0, a)+1:5d}  {first}')
