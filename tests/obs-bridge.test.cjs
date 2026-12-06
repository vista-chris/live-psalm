'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const http = require('node:http');

const { ObsBridge, hashObsAuth } = require('../electron/obs-bridge.cjs');

const WS_GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11';

function delay(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function waitFor(predicate, label, timeoutMs = 2000) {
  const deadline = Date.now() + timeoutMs;
  while (!predicate()) {
    if (Date.now() > deadline) {
      throw new Error(`Timed out waiting for ${label}`);
    }
    await delay(10);
  }
}

// Independent implementation of OBS's documented authentication formula.
function expectedObsAuth(password, salt, challenge) {
  const inner = crypto
    .createHash('sha256')
    .update(Buffer.from(password + salt, 'utf8'))
    .digest()
    .toString('base64');
  return crypto
    .createHash('sha256')
    .update(Buffer.from(inner + challenge, 'utf8'))
    .digest()
    .toString('base64');
}

function encodeFrame(opcode, payload, options = {}) {
  const { fin = true, mask = false } = options;
  const body = Buffer.isBuffer(payload) ? payload : Buffer.from(payload);
  const length = body.length;
  let header;

  if (length < 126) {
    header = Buffer.alloc(2);
    header[0] = (fin ? 0x80 : 0) | opcode;
    header[1] = (mask ? 0x80 : 0) | length;
  } else if (length <= 0xffff) {
    header = Buffer.alloc(4);
    header[0] = (fin ? 0x80 : 0) | opcode;
    header[1] = (mask ? 0x80 : 0) | 126;
    header.writeUInt16BE(length, 2);
  } else {
    header = Buffer.alloc(10);
    header[0] = (fin ? 0x80 : 0) | opcode;
    header[1] = (mask ? 0x80 : 0) | 127;
    header.writeBigUInt64BE(BigInt(length), 2);
  }

  if (!mask) return Buffer.concat([header, body]);

  const maskKey = crypto.randomBytes(4);
  const masked = Buffer.alloc(body.length);
  for (let i = 0; i < body.length; i += 1) {
    masked[i] = body[i] ^ maskKey[i & 3];
  }
  return Buffer.concat([header, maskKey, masked]);
}

function createFrameParser(onFrame) {
  let pending = Buffer.alloc(0);

  return (chunk) => {
    pending = Buffer.concat([pending, chunk]);

    while (pending.length >= 2) {
      const first = pending[0];
      const second = pending[1];
      const fin = (first & 0x80) !== 0;
      const opcode = first & 0x0f;
      const masked = (second & 0x80) !== 0;
      let length = second & 0x7f;
      let offset = 2;

      if (length === 126) {
        if (pending.length < 4) return;
        length = pending.readUInt16BE(2);
        offset = 4;
      } else if (length === 127) {
        if (pending.length < 10) return;
        length = Number(pending.readBigUInt64BE(2));
        offset = 10;
      }

      const maskOffset = offset;
      if (masked) offset += 4;
      if (pending.length < offset + length) return;

      let payload = Buffer.from(pending.subarray(offset, offset + length));
      if (masked) {
        const maskKey = pending.subarray(maskOffset, maskOffset + 4);
        for (let i = 0; i < payload.length; i += 1) {
          payload[i] ^= maskKey[i & 3];
        }
      }

      pending = pending.subarray(offset + length);
      onFrame({ fin, opcode, payload });
    }
  };
}

function startFakeObs(options = {}) {
  const state = {
    password: options.password || '',
    salt: options.salt || 'fake-salt',
    challenge: options.challenge || 'fake-challenge',
    onRequest: options.onRequest || null,
    sendIdentified: options.sendIdentified !== false,
    connections: [],
    messages: [],
    handshakeHeaders: [],
    authValid: options.password ? null : undefined,
    sockets: new Set(),
    closed: false,
  };

  const server = http.createServer((req, res) => {
    res.writeHead(426, { 'Content-Type': 'text/plain' });
    res.end('WebSocket upgrade required');
  });

  server.on('upgrade', (req, socket, head) => {
    if (req.headers.upgrade !== 'websocket') {
      socket.destroy();
      return;
    }

    const key = req.headers['sec-websocket-key'];
    const accept = crypto
      .createHash('sha1')
      .update(String(key) + WS_GUID, 'ascii')
      .digest('base64');
    const negotiatedProtocol =
      req.headers['sec-websocket-protocol'] === 'obswebsocket.json'
        ? 'obswebsocket.json'
        : '';

    const responseHeaders = [
      'HTTP/1.1 101 Switching Protocols',
      'Upgrade: websocket',
      'Connection: Upgrade',
      `Sec-WebSocket-Accept: ${accept}`,
      negotiatedProtocol ? `Sec-WebSocket-Protocol: ${negotiatedProtocol}` : null,
      '',
      '',
    ]
      .filter((line) => line !== null)
      .join('\r\n');

    state.handshakeHeaders.push(req.headers);
    state.sockets.add(socket);
    socket.on('close', () => state.sockets.delete(socket));
    socket.on('error', () => {});

    const connection = {
      socket,
      identify: null,
      socketMessages: [],
      close(code = 1000, reason = '') {
        if (!socket.destroyed) {
          sendFrame(connection, 0x8, closePayload(code, reason));
          socket.end();
        }
      },
      send(message) {
        sendFrame(connection, 0x1, Buffer.from(JSON.stringify(message)));
      },
    };
    state.connections.push(connection);

    function sendFrame(target, opcode, payload, frameOptions = {}) {
      if (target.socket.destroyed || !target.socket.writable) return;
      try {
        target.socket.write(encodeFrame(opcode, payload, frameOptions));
      } catch {
        // The test server is best-effort; the client may already be gone.
      }
    }

    const hello = {
      op: 0,
      d: {
        obsWebSocketVersion: '5.4.2',
        rpcVersion: 1,
      },
    };
    if (state.password) {
      hello.d.authentication = {
        challenge: state.challenge,
        salt: state.salt,
      };
    }

    // Send the 101 response and Hello together. This also exercises the client's
    // ability to parse a first frame that arrived with the HTTP headers.
    socket.write(
      Buffer.concat([
        Buffer.from(responseHeaders, 'latin1'),
        encodeFrame(0x1, Buffer.from(JSON.stringify(hello))),
      ])
    );

    const parse = createFrameParser((frame) => {
      if (frame.opcode === 0x8) {
        socket.end();
        return;
      }
      if (frame.opcode === 0x9) {
        sendFrame(connection, 0x0a, frame.payload);
        return;
      }
      if (frame.opcode !== 0x1 && frame.opcode !== 0x2) return;

      let message;
      try {
        message = JSON.parse(frame.payload.toString('utf8'));
      } catch {
        return;
      }

      connection.socketMessages.push(message);
      state.messages.push(message);

      if (message.op === 1) {
        connection.identify = message.d;
        if (state.password) {
          const expected = expectedObsAuth(
            state.password,
            state.salt,
            state.challenge
          );
          const received =
            message.d && typeof message.d === 'object'
              ? message.d.authentication
              : undefined;
          state.authValid = received === expected;
          if (!state.authValid) {
            connection.close(1008, 'authentication failed');
            return;
          }
        }
        if (state.sendIdentified) {
          connection.send({ op: 2, d: { negotiatedRpcVersion: 1 } });
        }
        return;
      }

      if (message.op === 6) {
        if (state.onRequest) {
          state.onRequest(message, connection, state);
        } else {
          connection.send({
            op: 7,
            d: {
              requestType: message.d.requestType,
              requestId: message.d.requestId,
              requestStatus: { result: true, code: 100, comment: 'ok' },
              responseData: {},
            },
          });
        }
      }
    });

    socket.on('data', parse);
    if (head && head.length > 0) parse(head);
  });

  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      server.removeListener('error', reject);
      server.on('error', () => {});
      const { port } = server.address();
      resolve({
        url: `ws://127.0.0.1:${port}`,
        port,
        state,
        get connections() {
          return state.connections;
        },
        get connectionCount() {
          return state.connections.length;
        },
        get messages() {
          return state.messages;
        },
        get handshakeHeaders() {
          return state.handshakeHeaders;
        },
        get authValid() {
          return state.authValid;
        },
        dropConnections() {
          for (const socket of [...state.sockets]) socket.destroy();
        },
        async close() {
          if (state.closed) return;
          state.closed = true;
          for (const socket of [...state.sockets]) socket.destroy();
          await new Promise((resolveClose) => server.close(() => resolveClose()));
        },
      });
    });
  });
}

function closePayload(code, reason) {
  const payload = Buffer.alloc(2 + Buffer.byteLength(reason));
  payload.writeUInt16BE(code, 0);
  payload.write(reason, 2, 'utf8');
  return payload;
}

function makeBridge(fake, options = {}) {
  const bridge = new ObsBridge({
    url: fake.url,
    autoReconnect: false,
    retryBaseMs: 20,
    retryMaxMs: 40,
    retryJitterMs: 0,
    connectTimeoutMs: 1000,
    ...options,
  });
  const errors = [];
  bridge.on('error', (error) => errors.push(error));
  return { bridge, errors };
}

function cleanup(t, bridge, fake) {
  t.after(async () => {
    await bridge.disconnect();
    await fake.close();
  });
}

test('hashObsAuth matches the documented OBS formula and is stable', () => {
  const password = 'hunter2';
  const salt = 'salt123';
  const challenge = 'challenge456';
  const expected = expectedObsAuth(password, salt, challenge);

  const actual = hashObsAuth(password, salt, challenge);
  assert.equal(actual, expected);
  assert.equal(actual, 'aI0prElVWyeMN25ZsAkh8ejfMb3X6Y7ijCfK2/uLqOk=');
  assert.match(actual, /^[A-Za-z0-9+/]{43}=$/);
  assert.equal(hashObsAuth(password, salt, challenge), actual);
  assert.notEqual(hashObsAuth('different', salt, challenge), actual);
});

test('connects and identifies without a password', async (t) => {
  const fake = await startFakeObs();
  const { bridge, errors } = makeBridge(fake);
  cleanup(t, bridge, fake);

  const states = [];
  bridge.on('state', (state) => states.push(state));

  const result = await bridge.connect();

  assert.deepEqual(result, { ok: true });
  assert.equal(bridge.state, 'connected');
  assert.deepEqual(states, ['connecting', 'authenticating', 'connected']);
  assert.deepEqual(errors, []);
  assert.equal(fake.connectionCount, 1);

  const identify = fake.connections[0].identify;
  assert.deepEqual(identify, { rpcVersion: 1 });
  assert.equal(
    fake.handshakeHeaders[0]['sec-websocket-protocol'],
    'obswebsocket.json'
  );
  assert.match(
    String(fake.handshakeHeaders[0]['sec-websocket-key']),
    /^[A-Za-z0-9+/]{22}==$/
  );
});

test('sends the exact OBS authentication response when a password is required', async (t) => {
  const params = {
    password: 'correct horse battery staple',
    salt: 'salt-from-obs',
    challenge: 'challenge-from-obs',
  };
  const fake = await startFakeObs(params);
  const { bridge, errors } = makeBridge(fake, { password: params.password });
  cleanup(t, bridge, fake);

  const result = await bridge.connect();

  assert.deepEqual(result, { ok: true });
  assert.equal(bridge.state, 'connected');
  assert.equal(fake.authValid, true);
  assert.deepEqual(errors, []);

  const identify = fake.connections[0].identify;
  assert.equal(identify.rpcVersion, 1);
  assert.equal(
    identify.authentication,
    expectedObsAuth(params.password, params.salt, params.challenge)
  );
});

test('fails clearly when OBS requires a password but none was supplied', async (t) => {
  const fake = await startFakeObs({
    password: 'required',
    salt: 'salt',
    challenge: 'challenge',
  });
  const { bridge } = makeBridge(fake);
  cleanup(t, bridge, fake);

  // connect() follows its declared contract: it resolves with ok:false on
  // failure. (The task's test checklist says "rejects"; the API signature and
  // its "resolves ... or failure" comment take precedence.)
  const result = await bridge.connect();

  assert.equal(result.ok, false);
  assert.match(result.error, /OBS requires a WebSocket password\./);
  assert.equal(bridge.state, 'error');
  assert.equal(fake.connections[0].identify, null);
  assert.equal(fake.authValid, null);
});

test('request resolves responseData and rejects failed request statuses', async (t) => {
  const fake = await startFakeObs({
    onRequest(message, connection) {
      const { requestType, requestId, requestData } = message.d;
      if (requestType === 'GetVersion') {
        connection.send({
          op: 7,
          d: {
            requestType,
            requestId,
            requestStatus: { result: true, code: 100, comment: 'ok' },
            responseData: {
              obsVersion: '30.0.0',
              echo: requestData,
            },
          },
        });
        return;
      }

      connection.send({
        op: 7,
        d: {
          requestType,
          requestId,
          requestStatus: {
            result: false,
            code: 600,
            comment: 'No source was found.',
          },
        },
      });
    },
  });
  const { bridge } = makeBridge(fake);
  cleanup(t, bridge, fake);

  await bridge.connect();

  const response = await bridge.request('GetVersion', { detail: true });
  assert.deepEqual(response, {
    obsVersion: '30.0.0',
    echo: { detail: true },
  });

  await assert.rejects(
    bridge.request('GetSource', { sourceName: 'missing' }),
    (error) => {
      assert.match(error.message, /code 600/);
      assert.match(error.message, /No source was found\./);
      assert.equal(error.code, 600);
      assert.equal(error.comment, 'No source was found.');
      return true;
    }
  );

  assert.deepEqual(
    fake.messages.filter((message) => message.op === 6).map((message) => message.d.requestType),
    ['GetVersion', 'GetSource']
  );
});

test('request times out, removes the pending entry, and ignores a late response', async (t) => {
  let lateTimer = null;
  let requestId = null;
  const fake = await startFakeObs({
    onRequest(message, connection) {
      requestId = message.d.requestId;
      lateTimer = setTimeout(() => {
        connection.send({
          op: 7,
          d: {
            requestType: message.d.requestType,
            requestId: message.d.requestId,
            requestStatus: { result: true, code: 100, comment: 'late' },
            responseData: { tooLate: true },
          },
        });
      }, 120);
    },
  });
  const { bridge } = makeBridge(fake);
  cleanup(t, bridge, fake);

  t.after(() => {
    if (lateTimer) clearTimeout(lateTimer);
  });

  await bridge.connect();

  let resolved = false;
  const pending = bridge
    .request('SlowRequest', {}, 40)
    .then((value) => {
      resolved = true;
      return value;
    });

  await assert.rejects(pending, /timed out after 40 ms/);
  await delay(180);

  assert.equal(resolved, false);
  assert.ok(requestId);
  assert.equal(bridge.state, 'connected');
});

test('disconnect rejects pending requests and stops automatic reconnection', async (t) => {
  const fake = await startFakeObs({
    // Deliberately never answer, leaving one pending request.
    onRequest() {},
  });
  const { bridge } = makeBridge(fake, {
    autoReconnect: true,
    retryBaseMs: 20,
    retryMaxMs: 40,
    retryJitterMs: 0,
  });
  cleanup(t, bridge, fake);

  await bridge.connect();
  assert.equal(fake.connectionCount, 1);

  const rejection = assert.rejects(
    bridge.request('NeverAnswered'),
    /OBS WebSocket was disconnected/
  );

  await bridge.disconnect();
  await rejection;

  assert.equal(bridge.state, 'disconnected');
  await delay(140);
  assert.equal(fake.connectionCount, 1);
});

test('reconnects automatically after an unexpected socket loss', async (t) => {
  const fake = await startFakeObs();
  const { bridge } = makeBridge(fake, {
    autoReconnect: true,
    retryBaseMs: 20,
    retryMaxMs: 40,
    retryJitterMs: 0,
  });
  cleanup(t, bridge, fake);

  await bridge.connect();
  assert.equal(fake.connectionCount, 1);

  fake.dropConnections();
  await waitFor(
    () => fake.connectionCount >= 2 && bridge.state === 'connected',
    'automatic reconnection'
  );

  assert.ok(fake.connectionCount >= 2);
  assert.equal(bridge.state, 'connected');
  assert.deepEqual(fake.connections.at(-1).identify, { rpcVersion: 1 });
});
