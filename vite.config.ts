import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import fs from 'fs';
import path from 'path';
import os from 'os';
import { execFile } from 'child_process';
import { createRequire } from 'module';

const sseClients = new Set<any>();
const cachedPayloads = new Map<string, any>();

// Keep the build's temporary files inside the repository on Windows.
//
// A real-time AV scanner opens a newly written file in %TEMP% for a moment.
// esbuild writes large transform buffers to `os.tmpdir()` and deletes them
// immediately, so that scan turns the delete into "remove ...: Access is
// denied" and aborts the production build after the chunk has been generated.
// Pinning the temp directory to the repo avoids the interaction and keeps
// build scratch data out of the system temp directory.
if (process.platform === 'win32') {
  const buildTemp = path.join(process.cwd(), 'build', 'tmp');
  fs.mkdirSync(buildTemp, { recursive: true });
  process.env.TEMP = buildTemp;
  process.env.TMP = buildTemp;
}

// OBS Studio bridge: the same implementation the packaged app uses
// (electron/obs-service.cjs), so authentication, reconnection, response
// validation and source de-duplication behave identically in both places.
const requireCjs = createRequire(import.meta.url);
const { ObsService } = requireCjs('./electron/obs-service.cjs');

let obsService: any = null;

function getObsService() {
  if (!obsService) {
    obsService = new ObsService({
      configPath: path.join(os.homedir(), '.live-psalms', 'obs-connection-dev.json'),
      overlayUrl: () => {
        const host = getLocalIps()[0] || '127.0.0.1';
        return `http://${host}:3000/?output=obs`;
      }
    });
  }
  return obsService;
}

function getObsOutputDir() {
  const docsDir = path.join(os.homedir(), 'Documents');
  const base = fs.existsSync(docsDir) ? docsDir : os.homedir();
  const outDir = path.join(base, 'LivePsalms-OBS');
  if (!fs.existsSync(outDir)) {
    try { fs.mkdirSync(outDir, { recursive: true }); } catch (e) {}
  }
  return outDir;
}

function getLocalIps() {
  const interfaces = os.networkInterfaces();
  const ips: string[] = [];
  for (const name of Object.keys(interfaces)) {
    for (const net of interfaces[name] || []) {
      if (net.family === 'IPv4' && !net.internal) {
        ips.push(net.address);
      }
    }
  }
  return ips.length > 0 ? ips : ['127.0.0.1'];
}

function writeObsDirectFiles(data: any = {}) {
  try {
    const outDir = getObsOutputDir();
    const isHidden = data.isBlack || data.isClear;
    const slideTitle = isHidden ? '' : (data.title || '');
    const slideContent = isHidden ? '' : (data.content || '');
    const slideSubtitle = isHidden ? '' : (data.subtitle || '');
    const tickerText = isHidden ? '' : (data.ticker || '');
    const combinedSlide = [slideTitle, slideContent, slideSubtitle].filter(Boolean).join('\n');

    fs.writeFileSync(path.join(outDir, 'live_title.txt'), slideTitle, 'utf-8');
    fs.writeFileSync(path.join(outDir, 'live_slide.txt'), slideContent, 'utf-8');
    fs.writeFileSync(path.join(outDir, 'live_subtitle.txt'), slideSubtitle, 'utf-8');
    fs.writeFileSync(path.join(outDir, 'live_combined.txt'), combinedSlide, 'utf-8');
    fs.writeFileSync(path.join(outDir, 'lower_third.txt'), tickerText, 'utf-8');
    fs.writeFileSync(path.join(outDir, 'obs_state.json'), JSON.stringify({
      title: slideTitle,
      content: slideContent,
      subtitle: slideSubtitle,
      ticker: tickerText,
      updatedAt: Date.now()
    }, null, 2), 'utf-8');
    return outDir;
  } catch (e) {
    return getObsOutputDir();
  }
}

export default defineConfig({
  base: './',
  plugins: [
    react(),
    {
      name: 'live-psalms-obs-and-sse-bridge',
      configureServer(server) {
        // Initialize OBS directory & empty files on startup, then try OBS in
        // the background once.  Never block the dev server on it.
        writeObsDirectFiles({});
        setTimeout(() => {
          try {
            getObsService().autoConnect();
          } catch {
            /* OBS is optional */
          }
        }, 1000);

        server.middlewares.use((req, res, next) => {
          const url = req.url?.split('?')[0] || '';

          if (url === '/api/obs/connect' && req.method === 'POST') {
            let body = '';
            req.on('data', chunk => { body += chunk; });
            req.on('end', async () => {
              let targetUrl = 'ws://127.0.0.1:4455';
              let password = '';
              try {
                const parsed = JSON.parse(body || '{}');
                if (parsed.url) targetUrl = String(parsed.url).replace(/192\.168\.\d+\.\d+/, '127.0.0.1');
                if (typeof parsed.password === 'string') password = parsed.password;
              } catch (e) {}
              try {
                const result = await getObsService().connect({ url: targetUrl, password, persist: true });
                res.writeHead(200, { 'Content-Type': 'application/json' });
                res.end(JSON.stringify(result));
              } catch (error: any) {
                res.writeHead(200, { 'Content-Type': 'application/json' });
                res.end(JSON.stringify({ connected: false, error: error?.message || 'OBS connection failed.' }));
              }
            });
            return;
          }

          if (url === '/api/obs/disconnect' && req.method === 'POST') {
            getObsService()
              .disconnect()
              .catch(() => {})
              .finally(() => {
                res.writeHead(200, { 'Content-Type': 'application/json' });
                res.end(JSON.stringify({ connected: false }));
              });
            return;
          }

          if (url === '/api/system/displays' && req.method === 'GET') {
            if (process.platform === 'linux') {
              execFile('xrandr', ['--listactivemonitors'], { timeout: 2500 }, (err, stdout = '') => {
                const parsed: any[] = [];
                if (!err && stdout) {
                  for (const line of stdout.split('\n')) {
                    const m = line.match(/^\s*\d+:\s+(\+\*?|\*?)\S+\s+(\d+)(?:\/\d+)?x(\d+)(?:\/\d+)?\+(\-?\d+)\+(\-?\d+)\s+(.+)$/);
                    if (!m) continue;
                    const isPrim = m[1].includes('*');
                    const w = parseInt(m[2], 10);
                    const h = parseInt(m[3], 10);
                    const x = parseInt(m[4], 10);
                    const y = parseInt(m[5], 10);
                    const name = m[6].trim();
                    parsed.push({
                      id: `xrandr-${parsed.length + 1}`,
                      index: parsed.length + 1,
                      label: `${name} (${isPrim ? 'Primary' : 'External'})`,
                      isPrimary: isPrim,
                      bounds: { x, y, width: w, height: h },
                      resolution: `${w}x${h}`
                    });
                  }
                }
                res.writeHead(200, { 'Content-Type': 'application/json' });
                res.end(JSON.stringify({ displays: parsed }));
              });
              return;
            }
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ displays: [] }));
            return;
          }

          if (url === '/api/system/native-engine' && req.method === 'GET') {
            const bin = path.resolve(__dirname, 'native', process.platform === 'win32' ? 'live_psalms_engine.exe' : 'live_psalms_engine');
            if (!fs.existsSync(bin)) {
              res.writeHead(200, { 'Content-Type': 'application/json' });
              res.end(JSON.stringify({ available: false, engine: 'ffmpeg-fallback' }));
              return;
            }
            execFile(bin, ['--status'], { timeout: 2500 }, (err, stdout = '') => {
              res.writeHead(200, { 'Content-Type': 'application/json' });
              if (!err && stdout.trim()) {
                res.end(stdout.trim());
              } else {
                res.end(JSON.stringify({ available: false, engine: 'ffmpeg-fallback' }));
              }
            });
            return;
          }

          if (url === '/api/system/native-benchmark' && (req.method === 'POST' || req.method === 'GET')) {
            const bin = path.resolve(__dirname, 'native', process.platform === 'win32' ? 'live_psalms_engine.exe' : 'live_psalms_engine');
            if (!fs.existsSync(bin)) {
              res.writeHead(200, { 'Content-Type': 'application/json' });
              res.end(JSON.stringify({ ok: false, error: 'Native C engine binary not built (run: npm run build:native)' }));
              return;
            }
            execFile(bin, ['--benchmark', '1920', '1080', '60'], { timeout: 10000 }, (err, stdout = '') => {
              res.writeHead(200, { 'Content-Type': 'application/json' });
              if (!err && stdout.trim()) {
                res.end(stdout.trim());
              } else {
                res.end(JSON.stringify({ ok: false, error: err?.message || 'Benchmark failed' }));
              }
            });
            return;
          }

          if (url === '/api/events' && req.method === 'GET') {
            res.writeHead(200, {
              'Content-Type': 'text/event-stream',
              'Cache-Control': 'no-cache',
              'Connection': 'keep-alive',
              'Access-Control-Allow-Origin': '*'
            });
            sseClients.add(res);
            for (const payload of cachedPayloads.values()) {
              res.write(`data: ${JSON.stringify(payload)}\n\n`);
            }
            req.on('close', () => sseClients.delete(res));
            return;
          }

          if (url === '/api/broadcast' && req.method === 'POST') {
            let body = '';
            req.on('data', chunk => { body += chunk; });
            req.on('end', () => {
              try {
                const payload = JSON.parse(body);
                if (payload && payload.type) {
                  if (payload.type === 'MEDIA_CMD_PLAY') {
                    cachedPayloads.delete('MEDIA_CMD_STOP');
                    cachedPayloads.delete('MEDIA_CMD_PAUSE');
                    cachedPayloads.set('MEDIA_CMD_PLAY', payload);
                  } else if (payload.type === 'MEDIA_CMD_STOP') {
                    cachedPayloads.delete('MEDIA_CMD_PLAY');
                    cachedPayloads.delete('MEDIA_CMD_RESUME');
                    cachedPayloads.set('MEDIA_CMD_STOP', payload);
                  } else if (payload.type === 'MEDIA_CMD_PAUSE') {
                    cachedPayloads.delete('MEDIA_CMD_RESUME');
                    cachedPayloads.set('MEDIA_CMD_PAUSE', payload);
                  } else if (payload.type === 'MEDIA_CMD_RESUME') {
                    cachedPayloads.delete('MEDIA_CMD_PAUSE');
                    cachedPayloads.set('MEDIA_CMD_RESUME', payload);
                  } else if (payload.type === 'LIVE_SLIDE_CHANGE') {
                    const s = payload.liveSlide;
                    const isPureVideo = s && s.backgroundType === 'video' && !s.content;
                    if (!isPureVideo) {
                      cachedPayloads.delete('MEDIA_CMD_PLAY');
                    }
                    cachedPayloads.set('LIVE_SLIDE_CHANGE', payload);
                  } else if (payload.type !== 'REQUEST_INITIAL_STATE' && payload.type !== 'MEDIA_STATUS') {
                    cachedPayloads.set(payload.type, payload);
                  }
                  const msg = `data: ${JSON.stringify(payload)}\n\n`;
                  for (const client of sseClients) {
                    try { client.write(msg); } catch (e) { sseClients.delete(client); }
                  }
                }
              } catch (e) {}
              res.writeHead(200, { 'Content-Type': 'application/json' });
              res.end(JSON.stringify({ ok: true }));
            });
            return;
          }

          if (url === '/api/obs/sync' && req.method === 'POST') {
            let body = '';
            req.on('data', chunk => { body += chunk; });
            req.on('end', async () => {
              let dir = getObsOutputDir();
              let obsConnected = false;
              try {
                const data = JSON.parse(body);
                dir = writeObsDirectFiles(data);
                const result = await getObsService().push(data);
                obsConnected = Boolean(result?.connected);
              } catch (e) {}
              res.writeHead(200, { 'Content-Type': 'application/json' });
              res.end(JSON.stringify({ ok: true, dir, obsConnected }));
            });
            return;
          }

          if (url === '/api/media/upload' && req.method === 'POST') {
            const queryStr = req.url?.split('?')[1] || '';
            const params = new URLSearchParams(queryStr);
            const rawName = params.get('name') || `media-${Date.now()}.mp4`;
            const safeName = `${Date.now()}-${rawName.replace(/[^a-zA-Z0-9._-]/g, '_')}`;
            const mediaDir = path.join(getObsOutputDir(), 'media');
            if (!fs.existsSync(mediaDir)) {
              try { fs.mkdirSync(mediaDir, { recursive: true }); } catch (e) {}
            }
            const filePath = path.join(mediaDir, safeName);
            const writeStream = fs.createWriteStream(filePath);
            req.pipe(writeStream);
            writeStream.on('finish', () => {
              res.writeHead(200, { 'Content-Type': 'application/json' });
              res.end(JSON.stringify({ ok: true, url: `/api/media/${encodeURIComponent(safeName)}`, filename: safeName }));
            });
            writeStream.on('error', (err) => {
              res.writeHead(500, { 'Content-Type': 'application/json' });
              res.end(JSON.stringify({ ok: false, error: err.message }));
            });
            return;
          }

          if (url.startsWith('/api/media/') && req.method === 'GET') {
            const filename = decodeURIComponent(url.replace('/api/media/', ''));
            const safeFilename = path.basename(filename);
            const mediaDir = path.join(getObsOutputDir(), 'media');
            const filePath = path.join(mediaDir, safeFilename);
            if (!fs.existsSync(filePath)) {
              res.writeHead(404);
              res.end('Not found');
              return;
            }
            const stat = fs.statSync(filePath);
            const ext = path.extname(safeFilename).toLowerCase();
            const mimeMap: Record<string, string> = {
              '.mp4': 'video/mp4',
              '.webm': 'video/webm',
              '.mov': 'video/quicktime',
              '.mkv': 'video/x-matroska',
              '.png': 'image/png',
              '.jpg': 'image/jpeg',
              '.jpeg': 'image/jpeg',
              '.webp': 'image/webp',
              '.gif': 'image/gif'
            };
            const contentType = mimeMap[ext] || 'application/octet-stream';
            const range = req.headers.range;
            if (range) {
              const parts = range.replace(/bytes=/, '').split('-');
              const start = parseInt(parts[0], 10);
              const end = parts[1] ? parseInt(parts[1], 10) : stat.size - 1;
              const chunkSize = end - start + 1;
              res.writeHead(206, {
                'Content-Range': `bytes ${start}-${end}/${stat.size}`,
                'Accept-Ranges': 'bytes',
                'Content-Length': chunkSize,
                'Content-Type': contentType,
                'Access-Control-Allow-Origin': '*'
              });
              fs.createReadStream(filePath, { start, end }).pipe(res);
            } else {
              res.writeHead(200, {
                'Content-Length': stat.size,
                'Accept-Ranges': 'bytes',
                'Content-Type': contentType,
                'Access-Control-Allow-Origin': '*'
              });
              fs.createReadStream(filePath).pipe(res);
            }
            return;
          }

          if (url === '/api/obs/info' && req.method === 'GET') {
            const status = getObsService().status();
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({
              obsOutputDir: getObsOutputDir(),
              networkIps: getLocalIps(),
              obsConnected: Boolean(status?.connected),
              obsState: status?.state,
              obsError: status?.error || null
            }));
            return;
          }

          if (url === '/api/obs/state' && req.method === 'GET') {
            const statePath = path.join(getObsOutputDir(), 'obs_state.json');
            let jsonStr = JSON.stringify({ title: '', content: '', subtitle: '', ticker: '' });
            if (fs.existsSync(statePath)) {
              try { jsonStr = fs.readFileSync(statePath, 'utf-8'); } catch (e) {}
            }
            res.writeHead(200, {
              'Content-Type': 'application/json',
              'Cache-Control': 'no-cache',
              'Access-Control-Allow-Origin': '*'
            });
            res.end(jsonStr);
            return;
          }

          next();
        });
      }
    }
  ],
  server: {
    port: 3000,
    host: true,
    watch: {
      // Editors write atomically through hidden temp directories; watching those
      // files crashes chokidar with EBUSY on Windows.
      ignored: [/[\\/]\.[^\\/]*\.tmpdir[\\/]/, '**/*.tmp']
    }
  }
});
