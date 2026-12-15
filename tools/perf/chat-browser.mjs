#!/usr/bin/env node
// Measures the synthetic chat stream as a plain list in headless Chromium.
// It generates the same 10,000 mixed IRC lines as the Rust measurement
// (chat_column_stream_numbers), parses them, inserts one div per row, and
// prints parse, render, total time, heap use and DOM node count.
//
// This is a separate case, not an app-versus-site verdict: the browser case
// has no emote images, no link or mention work, no virtual list, and no GPU.

import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';

const BADGES = [
  '',
  'subscriber/12',
  'moderator/1',
  'vip/1',
  'subscriber/3,partner/1',
  'broadcaster/1',
];
const COLORS = ['#FF0000', '#00FF00', '#1E90FF', '#9146FF', '#FF7F50', '#00CED1'];
const LONG =
  'this round has gone on for so long that nobody remembers who picked the map first but the crowd is still loud and the play by play has not stopped once';

function pad4(value) {
  return String(value).padStart(4, '0');
}

function syntheticChatLines(count) {
  const lines = new Array(count);
  for (let index = 0; index < count; index += 1) {
    const login = `chatter${index % 97}`;
    const display = `Chatter${index % 97}`;
    const id = `m${index}`;
    const badges = BADGES[index % BADGES.length];
    const color = COLORS[index % COLORS.length];
    const channelEmote = (index * 37) % 964;
    const globalEmote = (index * 13) % 132;
    let text;
    let emotes = '';
    let extra = '';
    switch (index % 12) {
      case 0:
        text = 'that was a nice play';
        break;
      case 1:
        text = 'Kappa Hello Keepo';
        emotes = '25:0-4/1902:6-10/58765:12-16';
        break;
      case 2:
        text = `clutch E${pad4((index * 37) % 964)}`;
        break;
      case 3:
        text = `global G${pad4((index * 13) % 132)} chat`;
        break;
      case 4:
        text = `E${pad4(channelEmote)} E${pad4(channelEmote)} E${pad4(channelEmote)}`;
        break;
      case 5:
        text = `clip https://example.com/clip/${index} nice`;
        break;
      case 6:
        text = `@viewer look at E${pad4((index * 11) % 964)}`;
        break;
      case 7:
        text = `${LONG} E${pad4((index * 17) % 964)}`;
        break;
      case 8:
        text = `agreed G${pad4(globalEmote)} Kappa`;
        emotes = '58765:13-17';
        extra =
          `;reply-parent-display-name=Parent;reply-parent-msg-body=Hello\\\\sKappa` +
          `;reply-parent-msg-id=parent-${index};reply-parent-user-login=parent`;
        break;
      case 9:
        text = `E${pad4((index * 53) % 964)} G${pad4(globalEmote)} https://example.com/x`;
        break;
      case 10:
        text = 'GG Kappa E0555';
        emotes = '25:3-7';
        break;
      default:
        text = 'what did I miss in the last round of the tournament';
        break;
    }
    lines[index] =
      `@badges=${badges};color=${color};display-name=${display};emotes=${emotes};id=${id};` +
      `login=${login};mod=0;room-id=12345;tmi-sent-ts=${1760000000000 + index}${extra} ` +
      `:${login}!${login}@${login}.tmi.twitch.tv PRIVMSG #monstercat :${text}`;
  }
  return lines;
}

// Runs inside the Chromium page. Timing starts after the line array is in
// memory. Parse covers the IRC envelope and tags. Render covers building one
// plain div per row and forcing one style/layout pass with scrollHeight.
function pageMeasure(lines) {
  function unescapeTag(value) {
    let out = '';
    for (let i = 0; i < value.length; i += 1) {
      const ch = value[i];
      if (ch !== '\\') {
        out += ch;
        continue;
      }
      i += 1;
      if (i >= value.length) {
        out += '\\';
        break;
      }
      const next = value[i];
      if (next === 's') out += ' ';
      else if (next === ':') out += ';';
      else if (next === 'r') out += '\r';
      else if (next === 'n') out += '\n';
      else out += next;
    }
    return out;
  }

  function parseLine(line) {
    let rest = line.replace(/[\r\n]+$/, '');
    const tags = {};
    if (rest.charCodeAt(0) === 64) {
      const space = rest.indexOf(' ');
      if (space < 0) return null;
      const tagText = rest.slice(1, space);
      rest = rest.slice(space + 1);
      for (const pair of tagText.split(';')) {
        const eq = pair.indexOf('=');
        if (eq >= 0) tags[pair.slice(0, eq)] = unescapeTag(pair.slice(eq + 1));
      }
    }
    if (rest.charCodeAt(0) === 58) {
      const space = rest.indexOf(' ');
      if (space < 0) return null;
      rest = rest.slice(space + 1);
    }
    const space = rest.indexOf(' ');
    const command = (space < 0 ? rest : rest.slice(0, space)).toUpperCase();
    const tail = space < 0 ? '' : rest.slice(space + 1);
    const trailingAt = tail.indexOf(' :');
    const middle = trailingAt < 0 ? tail : tail.slice(0, trailingAt);
    const text = trailingAt < 0 ? '' : tail.slice(trailingAt + 2);
    let channel = '';
    for (const param of middle.split(/\s+/)) {
      if (param.startsWith('#')) {
        channel = param.slice(1);
        break;
      }
    }
    if (command !== 'PRIVMSG' || !text || !channel) return null;
    return {
      id: tags.id || '',
      login: tags.login || '',
      displayName: tags['display-name'] || tags.login || '',
      badges: tags.badges || '',
      color: tags.color || '',
      emotes: tags.emotes || '',
      replyParent: tags['reply-parent-msg-id'] || '',
      channel,
      text,
    };
  }

  const style = document.createElement('style');
  style.textContent =
    'html,body{margin:0;padding:0;height:100%;background:#111;color:#ddd;font:14px/20px sans-serif}' +
    '#list{height:100%;overflow:auto;padding:8px;box-sizing:border-box}' +
    '.row{white-space:pre-wrap;overflow-wrap:anywhere;min-height:20px}' +
    '.author{font-weight:600;color:#a98bff}';
  document.head.appendChild(style);
  const list = document.createElement('div');
  list.id = 'list';
  document.body.appendChild(list);

  const parseStarted = performance.now();
  const rows = new Array(lines.length);
  for (let i = 0; i < lines.length; i += 1) rows[i] = parseLine(lines[i]);
  const parseMs = performance.now() - parseStarted;

  const renderStarted = performance.now();
  const fragment = document.createDocumentFragment();
  for (let i = 0; i < rows.length; i += 1) {
    const row = rows[i];
    const div = document.createElement('div');
    div.className = 'row';
    const author = document.createElement('span');
    author.className = 'author';
    author.textContent = `${row ? row.displayName : '?'}: `;
    const text = document.createElement('span');
    text.textContent = row ? row.text : '';
    div.appendChild(author);
    div.appendChild(text);
    fragment.appendChild(div);
  }
  list.appendChild(fragment);
  const scrollHeight = list.scrollHeight;
  const renderMs = performance.now() - renderStarted;

  const totalMs = parseMs + renderMs;
  window.__spectateChatMeasure = { rows, list, scrollHeight };
  return {
    lines: lines.length,
    parsed: rows.filter(Boolean).length,
    rendered: list.children.length,
    parse_ms: parseMs,
    render_ms: renderMs,
    total_ms: totalMs,
    us_per_line: (totalMs * 1000) / lines.length,
    scroll_height: scrollHeight,
  };
}

class Cdp {
  constructor(url) {
    this.url = url;
    this.nextId = 1;
    this.pending = new Map();
  }

  open() {
    return new Promise((resolve, reject) => {
      this.ws = new WebSocket(this.url);
      this.ws.addEventListener('open', () => resolve(this));
      this.ws.addEventListener('error', (event) => reject(event.error || new Error('WebSocket error')));
      this.ws.addEventListener('message', (event) => {
        const message = JSON.parse(event.data);
        if (message.id && this.pending.has(message.id)) {
          const { resolve, reject } = this.pending.get(message.id);
          this.pending.delete(message.id);
          if (message.error) reject(new Error(message.error.message));
          else resolve(message.result);
        }
      });
    });
  }

  send(method, params = {}) {
    const id = this.nextId;
    this.nextId += 1;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  close() {
    if (this.ws) this.ws.close();
  }
}

function findChromium() {
  const candidates = [];
  if (process.env.SPECTATE_CHROMIUM) candidates.push(process.env.SPECTATE_CHROMIUM);
  const local = process.env.LOCALAPPDATA || join(homedir(), 'AppData', 'Local');
  const playwright = join(local, 'ms-playwright');
  if (existsSync(playwright)) {
    const dirs = readdirSync(playwright)
      .filter((name) => name.startsWith('chromium-'))
      .sort()
      .reverse();
    for (const dir of dirs) {
      candidates.push(join(playwright, dir, 'chrome-win64', 'chrome.exe'));
    }
  }
  const programFiles = process.env.PROGRAMFILES || 'C:\\Program Files';
  const programFilesX86 = process.env['PROGRAMFILES(X86)'] || 'C:\\Program Files (x86)';
  candidates.push(
    join(programFiles, 'Google', 'Chrome', 'Application', 'chrome.exe'),
    join(programFilesX86, 'Google', 'Chrome', 'Application', 'chrome.exe'),
    join(programFiles, 'Microsoft', 'Edge', 'Application', 'msedge.exe'),
    join(programFilesX86, 'Microsoft', 'Edge', 'Application', 'msedge.exe'),
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
    '/usr/bin/google-chrome',
  );
  return candidates.find((path) => existsSync(path));
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function launchChromium(exe) {
  const profile = mkdtempSync(join(tmpdir(), 'spectate-chat-browser-'));
  const args = [
    '--headless=new',
    '--disable-gpu',
    '--hide-scrollbars',
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-extensions',
    '--disable-background-networking',
    '--window-size=1280,720',
    `--user-data-dir=${profile}`,
    '--remote-debugging-port=0',
    'about:blank',
  ];
  const child = spawn(exe, args, { stdio: ['ignore', 'ignore', 'pipe'], windowsHide: true });
  let stderr = '';
  child.stderr.on('data', (chunk) => {
    stderr += String(chunk);
  });

  const portFile = join(profile, 'DevToolsActivePort');
  let port = null;
  for (let attempt = 0; attempt < 200; attempt += 1) {
    if (existsSync(portFile)) {
      const text = readFileSync(portFile, 'utf8').trim();
      port = Number.parseInt(text.split(/\r?\n/)[0], 10);
      if (Number.isInteger(port) && port > 0) break;
    }
    if (child.exitCode !== null) {
      throw new Error(`Chromium exited early (${child.exitCode}): ${stderr.trim()}`);
    }
    await sleep(50);
  }
  if (!port) {
    stopProcess(child);
    throw new Error(`Chromium did not open a debugging port: ${stderr.trim()}`);
  }

  let target = null;
  for (let attempt = 0; attempt < 100; attempt += 1) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/json/list`);
      const targets = await response.json();
      target = targets.find((entry) => entry.type === 'page' && entry.webSocketDebuggerUrl);
      if (target) break;
    } catch {
      // The HTTP endpoint can refuse while the browser is still starting.
    }
    await sleep(50);
  }
  if (!target) {
    stopProcess(child);
    throw new Error('Chromium opened no page target');
  }

  return {
    child,
    profile,
    wsUrl: target.webSocketDebuggerUrl,
    close() {
      stopProcess(child);
      try {
        rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
      } catch {
        // A temp profile left behind is harmless.
      }
    },
  };
}

function stopProcess(child) {
  if (child.exitCode !== null) return;
  if (process.platform === 'win32') {
    spawnSync('taskkill', ['/pid', String(child.pid), '/T', '/F'], {
      stdio: 'ignore',
      windowsHide: true,
    });
  } else {
    child.kill('SIGKILL');
  }
}

function metricsMap(metrics) {
  const map = {};
  for (const metric of metrics.metrics) map[metric.name] = metric.value;
  return map;
}

async function runOnce(chromiumPath, lines) {
  const browser = await launchChromium(chromiumPath);
  let cdp;
  try {
    cdp = await new Cdp(browser.wsUrl).open();
    await cdp.send('Runtime.enable');
    await cdp.send('Performance.enable');
    try {
      await cdp.send('HeapProfiler.collectGarbage');
    } catch {
      // Garbage collection is best effort.
    }
    const before = metricsMap(await cdp.send('Performance.getMetrics'));
    const expression = `(${pageMeasure.toString()})(${JSON.stringify(lines)})`;
    const evaluated = await cdp.send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (evaluated.exceptionDetails) {
      throw new Error(
        `Page measurement failed: ${evaluated.exceptionDetails.text || 'unknown error'}`,
      );
    }
    try {
      await cdp.send('HeapProfiler.collectGarbage');
    } catch {
      // Garbage collection is best effort.
    }
    const after = metricsMap(await cdp.send('Performance.getMetrics'));
    const result = evaluated.result.value;
    const heapBefore = before.JSHeapUsedSize || 0;
    const heapAfter = after.JSHeapUsedSize || 0;
    const deltaBytes = Math.max(0, heapAfter - heapBefore);
    return {
      ...result,
      heap_mb: heapAfter / 1048576,
      heap_delta_mb: deltaBytes / 1048576,
      bytes_per_row: result.lines ? deltaBytes / result.lines : 0,
      nodes: after.Nodes || 0,
    };
  } finally {
    if (cdp) cdp.close();
    browser.close();
  }
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  if (sorted.length % 2 === 1) return sorted[middle];
  return (sorted[middle - 1] + sorted[middle]) / 2;
}

function usage() {
  return [
    'Usage: node tools/perf/chat-browser.mjs [--lines N] [--runs N] [--json]',
    '',
    'Runs the synthetic IRC chat stream through a plain list in headless Chromium.',
    'SPECTATE_CHROMIUM can point at a Chromium or Chrome executable.',
  ].join('\n');
}

async function main() {
  let linesCount = 10000;
  let runs = 3;
  let json = false;
  const args = process.argv.slice(2);
  for (let i = 0; i < args.length; i += 1) {
    const arg = args[i];
    if (arg === '--help' || arg === '-h') {
      console.log(usage());
      return;
    }
    if (arg === '--json') {
      json = true;
      continue;
    }
    if (arg === '--lines' || arg === '--runs') {
      const value = Number.parseInt(args[i + 1] || '', 10);
      if (!Number.isInteger(value) || value <= 0) {
        console.error(`bad value for ${arg}`);
        process.exitCode = 2;
        return;
      }
      if (arg === '--lines') linesCount = value;
      else runs = value;
      i += 1;
      continue;
    }
    console.error(`unknown argument: ${arg}\n${usage()}`);
    process.exitCode = 2;
    return;
  }

  const chromiumPath = findChromium();
  if (!chromiumPath) {
    console.error('no Chromium or Chrome found; set SPECTATE_CHROMIUM');
    process.exitCode = 1;
    return;
  }

  const lines = syntheticChatLines(linesCount);
  const results = [];
  for (let run = 0; run < runs; run += 1) {
    results.push(await runOnce(chromiumPath, lines));
  }
  const summary = {
    chromium: chromiumPath,
    lines: linesCount,
    runs,
    parse_ms: median(results.map((r) => r.parse_ms)),
    render_ms: median(results.map((r) => r.render_ms)),
    total_ms: median(results.map((r) => r.total_ms)),
    us_per_line: median(results.map((r) => r.us_per_line)),
    heap_mb: median(results.map((r) => r.heap_mb)),
    heap_delta_mb: median(results.map((r) => r.heap_delta_mb)),
    bytes_per_row: median(results.map((r) => r.bytes_per_row)),
    nodes: median(results.map((r) => r.nodes)),
  };

  if (json) {
    console.log(JSON.stringify({ summary, results }, null, 2));
    return;
  }

  console.log(`chromium: ${chromiumPath}`);
  results.forEach((r, index) => {
    console.log(
      `run ${index + 1}: ${r.lines} lines, ${r.parsed} parsed, ${r.rendered} rows, ` +
        `parse ${r.parse_ms.toFixed(2)} ms, render ${r.render_ms.toFixed(2)} ms, ` +
        `total ${r.total_ms.toFixed(2)} ms, heap ${r.heap_mb.toFixed(2)} MB ` +
        `(delta ${r.heap_delta_mb.toFixed(2)} MB, ${Math.round(r.bytes_per_row)} B/row), ` +
        `nodes ${Math.round(r.nodes)}, scroll ${Math.round(r.scroll_height)} px`,
    );
  });
  console.log(
    `median: ${summary.lines} lines, parse ${summary.parse_ms.toFixed(2)} ms, ` +
      `render ${summary.render_ms.toFixed(2)} ms, total ${summary.total_ms.toFixed(2)} ms, ` +
      `${summary.us_per_line.toFixed(2)} us/line, heap ${summary.heap_mb.toFixed(2)} MB ` +
      `(delta ${summary.heap_delta_mb.toFixed(2)} MB, ${Math.round(summary.bytes_per_row)} B/row), ` +
      `nodes ${Math.round(summary.nodes)}`,
  );
}

main().catch((error) => {
  console.error(error.message || String(error));
  process.exitCode = 1;
});
