/*
 * Headless smoke test for the packaged renderer.
 *
 * Starts nothing itself: it attaches to an Electron instance launched with
 * --remote-debugging-port and checks the things the security migration could
 * silently break:
 *   - the React app mounted and rendered
 *   - the preload bridge exists and window.require does NOT
 *   - a normal IPC round-trip works
 *   - the LAN pairing information contains tokens
 *
 * Usage: node tests/electron-smoke.mjs [port]
 */
const port = Number(process.argv[2] || 9333);
const deadline = Date.now() + 30_000;

async function findTarget() {
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/json/list`);
      const targets = await response.json();
      const page = targets.find(
        (target) => target.type === 'page' && !String(target.url).startsWith('devtools://')
      );
      if (page && page.webSocketDebuggerUrl) return page;
    } catch {
      /* browser not up yet */
    }
    await new Promise((resolve) => setTimeout(resolve, 300));
  }
  throw new Error('Timed out waiting for the Electron debugging target.');
}

function createClient(wsUrl) {
  const socket = new WebSocket(wsUrl);
  let nextId = 1;
  const pending = new Map();
  const events = [];

  const ready = new Promise((resolve, reject) => {
    socket.addEventListener('open', () => resolve());
    socket.addEventListener('error', (event) => reject(new Error(`WebSocket error: ${event.message || 'unknown'}`)));
  });

  socket.addEventListener('message', (event) => {
    const message = JSON.parse(event.data);
    if (message.id && pending.has(message.id)) {
      const { resolve, reject } = pending.get(message.id);
      pending.delete(message.id);
      if (message.error) reject(new Error(message.error.message));
      else resolve(message.result);
    } else if (message.method) {
      events.push(message);
    }
  });

  const send = (method, params = {}) =>
    new Promise((resolve, reject) => {
      const id = nextId++;
      pending.set(id, { resolve, reject });
      socket.send(JSON.stringify({ id, method, params }));
      setTimeout(() => {
        if (pending.has(id)) {
          pending.delete(id);
          reject(new Error(`CDP timeout: ${method}`));
        }
      }, 8000);
    });

  return { socket, ready, send, events };
}

const target = await findTarget();
const client = createClient(target.webSocketDebuggerUrl);
await client.ready;
await client.send('Runtime.enable');
await client.send('Log.enable');

async function evaluate(expression, awaitPromise = false) {
  const result = await client.send('Runtime.evaluate', {
    expression,
    awaitPromise,
    returnByValue: true,
    userGesture: false
  });
  if (result.exceptionDetails) {
    return { error: result.exceptionDetails.text };
  }
  return { value: result.result?.value };
}

const checks = [];
function record(name, ok, detail) {
  checks.push({ name, ok, detail });
}

const title = await evaluate('document.title');
const rootChildren = await evaluate("document.getElementById('root')?.children.length ?? 0");
const hasBridge = await evaluate('typeof window.livePsalms');
const hasRequire = await evaluate('typeof window.require');
const bridgeKeys = await evaluate('Object.keys(window.livePsalms?.ipc || {}).sort().join(",")');
const ipcRoundTrip = await evaluate(
  "window.livePsalms.ipc.invoke('get-network-port').then(p => ({port: p}))",
  true
);
const pairing = await evaluate(
  "window.livePsalms.ipc.invoke('get-pairing-info').then(info => ({hasAudience: !!info?.displays?.audience, hasToken: /token=/.test(info?.displays?.audience || '')}))",
  true
);
const blockedChannel = await evaluate(
  "window.livePsalms.ipc.invoke('not-a-real-channel').then(() => 'resolved').catch(e => 'blocked')",
  true
);

record('page loaded', Boolean(title.value), title.value);
record('React app mounted', Number(rootChildren.value) > 0, `#root children = ${rootChildren.value}`);
record('preload bridge present', hasBridge.value === 'object', hasBridge.value);
record('window.require removed', hasRequire.value === 'undefined', hasRequire.value);
record(
  'bridge exposes send/invoke/on/removeListener',
  bridgeKeys.value === 'invoke,on,removeListener,send',
  bridgeKeys.value
);
record('IPC round-trip', ipcRoundTrip.value?.port > 0, JSON.stringify(ipcRoundTrip.value || ipcRoundTrip.error));
record(
  'pairing info contains tokenised display link',
  pairing.value?.hasAudience && pairing.value?.hasToken,
  JSON.stringify(pairing.value || pairing.error)
);
record('unknown IPC channel is blocked', blockedChannel.value === 'blocked', blockedChannel.value);

// Library tabs: a hidden Radix panel that also carries a display utility
// (the Bible tab uses `flex`) used to keep occupying layout space, which left
// a blank half-panel above Ticker, Media and Themes. Check every tab.
const tabLayouts = [];
for (const tabName of ['Songs', 'Bible', 'Ticker', 'Media', 'Themes']) {
  await evaluate(`(() => {
    const tab = [...document.querySelectorAll('[role="tab"]')].find(t => t.textContent.trim() === ${JSON.stringify(tabName)});
    if (!tab) return false;
    tab.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, button: 0 }));
    tab.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, button: 0 }));
    tab.dispatchEvent(new MouseEvent('mouseup', { bubbles: true, button: 0 }));
    tab.click();
    return true;
  })()`);
  await new Promise((resolve) => setTimeout(resolve, 250));
  const layout = await evaluate(`(() => {
    const panels = [...document.querySelectorAll('[role="tabpanel"]')];
    const active = panels.find(p => !p.hidden);
    const root = panels[0]?.parentElement;
    if (!active || !root) return null;
    const header = root.firstElementChild;
    const headerRect = header.getBoundingClientRect();
    const rootRect = root.getBoundingClientRect();
    const activeRect = active.getBoundingClientRect();
    return {
      inactiveHidden: panels.filter(p => p !== active).every(p => getComputedStyle(p).display === 'none'),
      activeTop: Math.abs(activeRect.y - (rootRect.y + headerRect.height)) < 8,
      activeHeight: Math.abs(activeRect.height - (rootRect.height - headerRect.height)) < 20,
      height: Math.round(activeRect.height)
    };
  })()`);
  if (layout?.value) tabLayouts.push({ tab: tabName, ...layout.value });
}
record(
  'every inactive tab panel is display:none',
  tabLayouts.length === 5 && tabLayouts.every((layout) => layout.inactiveHidden),
  tabLayouts.map((layout) => `${layout.tab}:${layout.inactiveHidden}`).join(' ')
);
record(
  'active tab fills the library panel',
  tabLayouts.length === 5 && tabLayouts.every((layout) => layout.activeTop && layout.activeHeight),
  tabLayouts.map((layout) => `${layout.tab}:${layout.height}px`).join(' ')
);

const rendererErrors = client.events
  .filter((event) => event.method === 'Log.entryAdded' && event.params?.entry?.level === 'error')
  // Network resource failures (a placeholder image CDN answering 403, an
  // offline thumbnail) are not renderer exceptions; keep JavaScript errors
  // and unhandled rejections in the check.
  .filter((event) => event.params.entry.source !== 'network')
  .map((event) => event.params.entry.text)
  .filter((text) => !/Autofill|DevTools|Electron Security Warning|Failed to load resource/i.test(text));

record('no renderer console errors', rendererErrors.length === 0, rendererErrors.slice(0, 3).join(' | '));

for (const check of checks) {
  console.log(`${check.ok ? '  ok  ' : '  FAIL'} ${check.name}${check.detail ? `  (${check.detail})` : ''}`);
}

client.socket.close();
const failed = checks.filter((check) => !check.ok);
console.log(`\n${checks.length - failed.length}/${checks.length} checks passed`);
process.exit(failed.length === 0 ? 0 : 1);
