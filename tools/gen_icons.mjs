#!/usr/bin/env node
// Generator for crates/app/src/ui/icon_data.rs.
//
// Requirements:
//   - Node.js 18 or newer (uses the built-in global fetch API).
//   - The npm package `svgpath` for SVG path flattening.
//     Install it without changing package files:
//       npm install --no-save svgpath
//
// Run from the repository root:
//   node tools/gen_icons.mjs
//
// Output:
//   crates/app/src/ui/icon_data.rs
//
// Sources:
//   https://api.iconify.design/lucide.json?icons=<slugs>
//   https://api.iconify.design/tabler.json?icons=<slugs>
//
// The embedded icon-name-to-slug mapping below is the in-repo source of truth
// for which Lucide and Tabler icon each runtime Icon variant uses. The generated
// file holds normalized 0..1 pointer polylines; Lucide is ISC-licensed, Tabler
// is MIT-licensed, and their notices live in NOTICE at the repository root.
// This generator does not pin an upstream icon-set version: each run fetches
// the Iconify API data current at that time. After regenerating, format the
// output with rustfmt (for example `cargo fmt --all`) before committing; the
// script emits compact arrays.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import svgpath from 'svgpath';

// [Rust variant, manifest key, Lucide slug, Tabler slug]
const icons = [
  ['Overview','overview','layout-dashboard','layout-dashboard'],
  ['Cpu','cpu','cpu','cpu'],
  ['Memory','memory','memory-stick','memory'],
  ['Gpu','gpu','monitor','device-desktop'],
  ['Npu','npu','brain-circuit','brain'],
  ['Storage','storage','hard-drive','server'],
  ['Battery','battery','battery','battery'],
  ['Cleanup','cleanup','sparkles','sparkles'],
  ['Activity','activity','activity','activity'],
  ['Settings','settings','settings','settings'],
  ['Search','search','search','search'],
  ['Plus','plus','plus','plus'],
  ['Minus','minus','minus','minus'],
  ['Check','check','check','check'],
  ['Cross','cross','x','x'],
  ['Alert','alert','triangle-exclamation-point','alert-triangle'],
  ['Bell','bell','bell','bell'],
  ['Clock','clock','clock','clock'],
  ['Play','play','play','player-play'],
  ['Download','download','download','download'],
  ['Upload','upload','upload','upload'],
  ['Copy','copy','copy','copy'],
  ['Trash','trash','trash','trash'],
  ['Calendar','calendar','calendar','calendar'],
  ['Palette','palette','palette','palette'],
  ['Rail','rail','panel-right','layout-sidebar-right'],
  ['Shield','shield','shield','shield'],
  ['Info','info','info','info-circle'],
  ['Music','music','music','music'],
  ['Save','save','save','device-floppy'],
  ['Sliders','sliders','sliders-horizontal','adjustments-horizontal'],
  ['ChevronLeft','chevronleft','chevron-left','chevron-left'],
  ['ChevronRight','chevronright','chevron-right','chevron-right'],
  ['ArrowUp','arrowup','arrow-up','arrow-up'],
  ['ArrowDown','arrowdown','arrow-down','arrow-down'],
  ['Brand','brand','orbit','hexagon-letter-n'],
  ['Stop','stop','square','player-stop'],
  ['Restart','restart','rotate-cw','rotate-clockwise'],
  ['RestartExplorer','restartexplorer','rotate-ccw','refresh'],
];

function parseAttrs(tag) {
  const out = {};
  for (const m of tag.matchAll(/([a-zA-Z:-]+)="([^"]*)"/g)) out[m[1]] = m[2];
  return out;
}
function nums(s) {
  return (s.match(/-?\d*\.?\d+(?:e[-+]?\d+)?/gi) || []).map(Number);
}
function addCircle(paths, cx, cy, r) {
  const pts = [];
  const steps = 32;
  for (let i = 0; i < steps; i++) {
    const a = i / steps * Math.PI * 2;
    pts.push([cx + Math.cos(a) * r, cy + Math.sin(a) * r]);
  }
  paths.push({ points: pts, closed: true });
}
function addRect(paths, x, y, w, h, rx, ry) {
  const pts = [];
  rx = Math.min(rx || 0, w / 2);
  ry = Math.min(ry || 0, h / 2);
  const corner = (cx, cy, start, end) => {
    const steps = 6;
    for (let i = 0; i <= steps; i++) {
      const a = start + (end - start) * i / steps;
      pts.push([cx + Math.cos(a) * rx, cy + Math.sin(a) * ry]);
    }
  };
  if (rx > 0 || ry > 0) {
    corner(x + w - rx, y + ry, -Math.PI/2, 0);
    corner(x + w - rx, y + h - ry, 0, Math.PI/2);
    corner(x + rx, y + h - ry, Math.PI/2, Math.PI);
    corner(x + rx, y + ry, Math.PI, Math.PI*1.5);
  } else {
    pts.push([x,y],[x+w,y],[x+w,y+h],[x,y+h]);
  }
  paths.push({ points: pts, closed: true });
}
function flattenPath(d) {
  let p;
  try {
    p = svgpath(d).abs().unarc().unshort().toString();
  } catch (e) {
    console.error('svgpath parse failed', d, e);
    return [];
  }
  const tokens = p.match(/[a-zA-Z]|-?\d*\.?\d+(?:e[-+]?\d+)?/gi) || [];
  const paths = [];
  let i = 0, cur = null, closed = false, x = 0, y = 0, sx = 0, sy = 0;
  let cmd = '';
  const flush = () => {
    if (cur && cur.length > 1) paths.push({ points: cur, closed });
    cur = null; closed = false;
  };
  const next = () => Number(tokens[i++]);
  const readArgs = (count) => { const a = []; for (let k = 0; k < count; k++) a.push(next()); return a; };
  while (i < tokens.length) {
    if (/^[a-zA-Z]$/.test(tokens[i])) cmd = tokens[i++];
    const rel = cmd === cmd.toLowerCase();
    const c = cmd.toUpperCase();
    if (c === 'M') {
      flush();
      const [ax, ay] = readArgs(2);
      x = rel ? x + ax : ax; y = rel ? y + ay : ay;
      sx = x; sy = y;
      cur = [[x, y]];
      cmd = rel ? 'l' : 'L';
    } else if (c === 'L') {
      const [ax, ay] = readArgs(2);
      x = rel ? x + ax : ax; y = rel ? y + ay : ay;
      if (!cur) cur = [[x, y]]; else cur.push([x, y]);
    } else if (c === 'H') {
      const [ax] = readArgs(1); x = rel ? x + ax : ax;
      if (!cur) cur = [[x, y]]; else cur.push([x, y]);
    } else if (c === 'V') {
      const [ay] = readArgs(1); y = rel ? y + ay : ay;
      if (!cur) cur = [[x, y]]; else cur.push([x, y]);
    } else if (c === 'C') {
      const [x1,y1,x2,y2,ax,ay] = readArgs(6);
      const bx = rel ? x + ax : ax, by = rel ? y + ay : ay;
      const cx1 = rel ? x + x1 : x1, cy1 = rel ? y + y1 : y1;
      const cx2 = rel ? x + x2 : x2, cy2 = rel ? y + y2 : y2;
      const steps = 12;
      for (let s = 1; s <= steps; s++) {
        const t = s / steps, u = 1 - t;
        const px = u*u*u*x + 3*u*u*t*cx1 + 3*u*t*t*cx2 + t*t*t*bx;
        const py = u*u*u*y + 3*u*u*t*cy1 + 3*u*t*t*cy2 + t*t*t*by;
        cur.push([px, py]);
      }
      x = bx; y = by;
    } else if (c === 'Q') {
      const [x1,y1,ax,ay] = readArgs(4);
      const bx = rel ? x + ax : ax, by = rel ? y + ay : ay;
      const cx1 = rel ? x + x1 : x1, cy1 = rel ? y + y1 : y1;
      const steps = 10;
      for (let s = 1; s <= steps; s++) {
        const t = s / steps, u = 1 - t;
        cur.push([u*u*x + 2*u*t*cx1 + t*t*bx, u*u*y + 2*u*t*cy1 + t*t*by]);
      }
      x = bx; y = by;
    } else if (c === 'A') {
      const [rx,ry,rot,large,sweep,ax,ay] = readArgs(7);
      // Skipped arcs should have been converted by unarc; if present, line to end.
      x = rel ? x + ax : ax; y = rel ? y + ay : ay;
      if (!cur) cur = [[x, y]]; else cur.push([x, y]);
    } else if (c === 'Z') {
      closed = true;
      if (cur && cur.length > 1) {
        const [fx, fy] = cur[0];
        x = fx; y = fy;
      }
      flush();
      cmd = '';
    } else if (c === 'S' || c === 'T') {
      console.error('unhandled command after unshort', c, p);
      break;
    } else {
      console.error('unhandled command', c, p);
      break;
    }
  }
  flush();
  return paths;
}
function parseBody(body) {
  const paths = [];
  const shapeRe = /<(path|circle|rect|line|polyline|polygon)\b[^>]*\/?>/g;
  let m;
  while ((m = shapeRe.exec(body))) {
    const tagName = m[1];
    const tag = m[0];
    const attrs = parseAttrs(tag);
    if (tagName === 'path' && attrs.d) {
      paths.push(...flattenPath(attrs.d));
    } else if (tagName === 'circle') {
      addCircle(paths, Number(attrs.cx || 0), Number(attrs.cy || 0), Number(attrs.r || 0));
    } else if (tagName === 'rect') {
      addRect(paths, Number(attrs.x || 0), Number(attrs.y || 0), Number(attrs.width || 0), Number(attrs.height || 0), Number(attrs.rx || attrs.ry || 0), Number(attrs.ry || attrs.rx || 0));
    } else if (tagName === 'line') {
      paths.push({ points: [[Number(attrs.x1), Number(attrs.y1)], [Number(attrs.x2), Number(attrs.y2)]], closed: false });
    } else if (tagName === 'polyline' || tagName === 'polygon') {
      const ns = nums(attrs.points || '');
      const pts = [];
      for (let k = 0; k + 1 < ns.length; k += 2) pts.push([ns[k], ns[k+1]]);
      paths.push({ points: pts, closed: tagName === 'polygon' });
    }
  }
  return paths;
}

const sets = {};
for (const [prefix, index] of [['lucide', 2], ['tabler', 3]]) {
  const names = [...new Set(icons.map(row => row[index]))];
  const url = `https://api.iconify.design/${prefix}.json?icons=${names.join(',')}`;
  console.log('fetch', url);
  const res = await fetch(url);
  if (!res.ok) throw new Error(`Iconify request failed: ${res.status} ${url}`);
  const data = await res.json();
  sets[prefix] = data;
  const missing = names.filter(n => !data.icons || !data.icons[n]);
  if (missing.length) throw new Error(`missing ${prefix} icons: ${missing.join(', ')}`);
}
let out = `// Generated icon geometry for the bundled open-source icon packs.\n`;
out += `// Lucide: ISC License (https://lucide.dev). Tabler Icons: MIT License (https://tabler.io/icons).\n`;
out += `// Generated by tools/gen_icons.mjs from the official Iconify SVG data\n`;
out += `// (https://api.iconify.design/lucide.json and tabler.json); the embedded\n`;
out += `// icon-name-to-slug mapping lives in tools/gen_icons.mjs. The Lucide ISC and\n`;
out += `// Feather MIT notices for the Lucide geometry and the Tabler MIT notice live\n`;
out += `// in NOTICE at the repo root.\n`;
out += `// Coordinates are normalized 0..1 pointer polylines. Do not edit by hand.\n`;
out += `//\n`;
out += `// Generated coordinates repeatedly land on values such as 0.785 and 0.707,\n`;
out += `// which Clippy mistakes for approximations of FRAC_PI_4 and FRAC_1_SQRT_2.\n`;
out += `// They are icon geometry, not mathematical constants. Rust has no narrower\n`;
out += `// scope for a literal-level lint than this module, and attaching the allow to\n`;
out += `// each of the many generated statics would bury the data.\n\n`;
out += `#![allow(clippy::approx_constant)]\n\n`;
out += `pub struct IconPath {\n    pub points: &'static [f32],\n    pub closed: bool,\n}\n\n`;
out += `impl IconPath {\n    pub const fn new(points: &'static [f32], closed: bool) -> Self {\n        Self { points, closed }\n    }\n}\n\n`;
for (const [prefix, index] of [['lucide', 2], ['tabler', 3]]) {
  const data = sets[prefix];
  const tableName = prefix === 'lucide' ? 'LUCIDE' : 'TABLER';
  for (const row of icons) {
    const [variant, key, lname, tname] = row;
    const name = index === 2 ? lname : tname;
    const icon = data.icons[name];
    if (!icon) throw new Error(`missing ${prefix} ${name}`);
    const body = typeof icon.body === 'string' ? icon.body : '';
    const paths = parseBody(body);
    out += `pub(crate) static ${tableName}_${variant.toUpperCase()}: &[IconPath] = &[\n`;
    for (const path of paths) {
      const flat = [];
      for (const [px, py] of path.points) {
        flat.push((px / 24).toFixed(3), (py / 24).toFixed(3));
      }
      out += `    IconPath::new(&[${flat.join(',')}], ${path.closed}),\n`;
    }
    out += `];\n`;
  }
  out += `\n`;
}
for (const prefix of ['lucide', 'tabler']) {
  const tableName = prefix === 'lucide' ? 'LUCIDE' : 'TABLER';
  out += `pub static ${tableName}: [&[IconPath]; ${icons.length}] = [\n`;
  for (const row of icons) out += `    ${tableName}_${row[0].toUpperCase()},\n`;
  out += `];\n\n`;
}
const outPath = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  '..',
  'crates',
  'app',
  'src',
  'ui',
  'icon_data.rs',
);
fs.writeFileSync(outPath, out);
console.log('wrote', outPath, 'bytes', out.length);
