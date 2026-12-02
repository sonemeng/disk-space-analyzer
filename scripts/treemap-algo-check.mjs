// 与 TreemapChart.vue 相同的算法，用于校验面积守恒与重叠
function squarify(items, x, y, w, h) {
  const out = [];
  const total = items.reduce((s, i) => s + i.size, 0);
  if (total <= 0 || w <= 0 || h <= 0) return out;
  const scaled = items.map(item => ({ item, area: (item.size / total) * w * h }));
  let rest = scaled;
  let rect = { x, y, w, h };
  while (rest.length) {
    const shortSide = Math.min(rect.w, rect.h);
    let row = [];
    let best = Infinity;
    for (const entry of rest) {
      const cand = [...row, entry];
      const r = worstRatio(cand, shortSide);
      if (r > best) break;
      best = r;
      row = cand;
    }
    if (!row.length) row = [rest[0]];
    const rowArea = row.reduce((s, r) => s + r.area, 0);
    const vertical = rect.w >= rect.h;
    const thickness = vertical
      ? rowArea / Math.max(rect.h, Number.EPSILON)
      : rowArea / Math.max(rect.w, Number.EPSILON);
    let cursor = vertical ? rect.y : rect.x;
    for (const entry of row) {
      const span = entry.area / Math.max(thickness, Number.EPSILON);
      if (vertical) out.push({ item: entry.item, x: rect.x, y: cursor, w: thickness, h: span });
      else out.push({ item: entry.item, x: cursor, y: rect.y, w: span, h: thickness });
      cursor += span;
    }
    if (vertical) rect = { x: rect.x + thickness, y: rect.y, w: rect.w - thickness, h: rect.h };
    else rect = { x: rect.x, y: rect.y + thickness, w: rect.w, h: rect.h - thickness };
    rest = rest.slice(row.length);
  }
  return out;
}

function worstRatio(row, side) {
  if (!row.length || side <= 0) return Infinity;
  const sum = row.reduce((s, r) => s + r.area, 0);
  const max = Math.max(...row.map(r => r.area));
  const min = Math.min(...row.map(r => r.area));
  if (sum <= 0 || min <= 0) return Infinity;
  return Math.max((side * side * max) / (sum * sum), (sum * sum) / (side * side * min));
}

const MB = 1024 * 1024;
const data = [500, 300, 120, 80, 40, 20, 10, 5, 3, 1].map((v, i) => ({
  name: 'd' + i,
  path: 'p' + i,
  size: v * MB,
}));

const cells = squarify(data, 0, 0, 100, 100);
const area = cells.reduce((s, c) => s + c.w * c.h, 0);
console.log('块数', cells.length, '总面积', area.toFixed(2), '(应≈10000)');

const overflow = cells.filter(c => c.x < -0.05 || c.y < -0.05 || c.x + c.w > 100.05 || c.y + c.h > 100.05);
console.log('越界块', overflow.length);

let overlaps = 0;
for (let i = 0; i < cells.length; i++) {
  for (let j = i + 1; j < cells.length; j++) {
    const a = cells[i];
    const b = cells[j];
    const ox = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
    const oy = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
    if (ox > 0.05 && oy > 0.05) overlaps++;
  }
}
console.log('重叠对', overlaps);

const totalBytes = data.reduce((s, d) => s + d.size, 0);
const maxCell = cells.reduce((m, c) => (c.w * c.h > m.w * m.h ? c : m), cells[0]);
const expectShare = (data[0].size / totalBytes) * 100;
const actualShare = (maxCell.w * maxCell.h) / 100;
console.log('最大块占比 实际', actualShare.toFixed(2) + '%', '期望', expectShare.toFixed(2) + '%');
