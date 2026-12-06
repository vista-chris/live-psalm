'use strict';

/**
 * A very small OBS Studio WebSocket v5 client.
 *
 * Electron 32 ships Node 20 where a global WebSocket is not guaranteed, so this
 * module implements the small part of RFC 6455 that OBS needs using only Node's
 * `net`, `tls`, and `crypto` modules.
 *
 * Constructor options:
 *   url              OBS WebSocket URL (ws:// or wss://). Default ws://127.0.0.1:4455
 *   password         OBS WebSocket password. Default ''
 *   autoReconnect    Reconnect after an unexpected close. Default true
 *   retryBaseMs      First reconnect delay. Default 1000
 *   retryMaxMs       Maximum base reconnect delay (jitter is added after this cap).
 *                    Default 30000
 *   retryJitterMs    Maximum extra random delay in ms. Default 250
 *   connectTimeoutMs TCP + WebSocket + OBS Hello/Identify timeout. Default 10000
 *   requestTimeoutMs Default per-request timeout. Default 5000
 *
 * The bridge is an EventEmitter emitting: state, error, log, and event.
 */

const { EventEmitter } = require('node:events');
const crypto = require('node:crypto');
const net = require('node:net');
const tls = require('node:tls');

const WS_GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11';
const WS_SUBPROTOCOL = 'obswebsocket.json';
const MAX_HANDSHAKE_BYTES = 64 * 1024;
const MAX_MESSAGE_BYTES = 64 * 1024 * 1024;
const noop = () => {};

/**
 * OBS WebSocket v5 authentication:
 *   base64(sha256(base64(sha256(password + salt)) + challenge))
 */
function hashObsAuth(password, salt, challenge) {
  const inner = crypto
    .createHash('sha256')
    .update(String(password) + String(salt), 'utf8')
    .digest('base64');
  return crypto
    .createHash('sha256')
    .update(inner + String(challenge), 'utf8')
    .digest('base64');
}

class ObsBridge extends EventEmitter {
  constructor(options = {}) {
    super();

    const {
      url = 'ws://127.0.0.1:4455',
      password = '',
      autoReconnect = true,
      retryBaseMs = 1000,
      retryMaxMs = 30000,
      retryJitterMs = 250,
      connectTimeoutMs = 10000,
      requestTimeoutMs = 5000,
    } = options || {};

    this._url = String(url);
    this._password = password == null ? '' : String(password);
    this.autoReconnect = autoReconnect !== false;
    this.retryBaseMs = positiveNumber(retryBaseMs, 1000);
    this.retryMaxMs = positiveNumber(retryMaxMs, 30000);
    this.retryJitterMs = nonNegativeNumber(retryJitterMs, 250);
    this.connectTimeoutMs = positiveNumber(connectTimeoutMs, 10000);
    this.requestTimeoutMs = positiveNumber(requestTimeoutMs, 5000);

    this._state = 'disconnected';
    this._lastError = '';
    this._socket = null;
    this._socketHandlers = null;
    this._handshakeComplete = false;
    this._helloReceived = false;
    this._wsKey = null;
    this._wsAccept = null;
    this._rxBuffer = Buffer.alloc(0);
    this._fragments = null;
    this._connectTimer = null;
    this._reconnectTimer = null;
    this._retryAttempt = 0;
    this._manualDisconnect = true; // no reconnect until connect() is called

    this._pendingRequests = new Map();
    this._requestCounter = 0;

    this._connectPromise = null;
    this._resolveConnect = null;

    // EventEmitter treats an unhandled 'error' event as a throw. The bridge emits
    // errors for the consumer, but a consumer that only listens for 'state' must
    // not crash the Electron main process.
    this.on('error', noop);
  }

  get state() {
    return this._state;
  }

  get lastError() {
    return this._lastError;
  }

  /**
   * Connect and resolve once OBS sends Identified (op 2). Failure resolves with
   * {ok:false,error}, as declared by the public API.
   */
  connect() {
    if (
      this._state === 'connected' &&
      this._socket &&
      !this._socket.destroyed &&
      this._socket.writable &&
      !this._socket.writableEnded &&
      this._handshakeComplete
    ) {
      return Promise.resolve({ ok: true });
    }

    this._manualDisconnect = false;
    this._clearReconnectTimer();

    // A stale destroyed socket should never prevent a new attempt.
    if (this._socket && this._socket.destroyed) {
      this._detachSocket(this._socket);
    }

    if (!this._connectPromise) {
      this._connectPromise = new Promise((resolve) => {
        this._resolveConnect = resolve;
      });
    }

    // Keep a local reference: a synchronous failure (for example an invalid
    // URL) settles and clears _connectPromise inside _beginAttempt().
    const connectPromise = this._connectPromise;

    if (!this._socket) {
      this._retryAttempt = 0;
      this._beginAttempt();
    }

    return connectPromise;
  }

  /**
   * Explicitly stop reconnecting and tear down the current connection.
   * Pending requests are rejected instead of being left unresolved.
   */
  async disconnect() {
    this._manualDisconnect = true;
    this._clearReconnectTimer();
    this._clearConnectTimer();

    const socket = this._socket;
    this._rejectPending('OBS WebSocket was disconnected.');
    this._settleConnect(false, 'OBS WebSocket was disconnected.');

    if (socket) {
      this._detachSocket(socket);
    }

    this._retryAttempt = 0;
    this._setState('disconnected');
    this._log('Disconnected from OBS WebSocket.');
  }

  /**
   * Send an OBS request (op 6) and resolve its responseData. Failures reject with
   * an Error carrying OBS's request status code and comment.
   */
  request(requestType, requestData = {}, timeoutMs = this.requestTimeoutMs) {
    if (typeof requestType !== 'string' || requestType.length === 0) {
      return Promise.reject(new TypeError('requestType must be a non-empty string.'));
    }
    if (
      this._state !== 'connected' ||
      !this._socket ||
      this._socket.destroyed ||
      !this._handshakeComplete
    ) {
      return Promise.reject(new Error('OBS WebSocket is not connected.'));
    }

    const timeout = nonNegativeNumber(timeoutMs, this.requestTimeoutMs);

    return new Promise((resolve, reject) => {
      this._requestCounter += 1;
      const requestId = `obs-${this._requestCounter}-${crypto
        .randomBytes(6)
        .toString('hex')}`;

      const timer = setTimeout(() => {
        const pending = this._pendingRequests.get(requestId);
        if (!pending) return;
        this._pendingRequests.delete(requestId);
        reject(
          new Error(
            `OBS request "${requestType}" timed out after ${timeout} ms.`
          )
        );
      }, timeout);
      if (typeof timer.unref === 'function') timer.unref();

      this._pendingRequests.set(requestId, {
        requestType,
        resolve,
        reject,
        timer,
      });

      const message = {
        op: 6,
        d: {
          requestType,
          requestId,
          requestData: requestData === undefined ? {} : requestData,
        },
      };

      let sent = false;
      try {
        sent = this._sendJson(message);
      } catch (error) {
        sent = false;
        this._removePending(requestId);
        reject(
          new Error(
            `OBS request "${requestType}" could not be encoded: ${error.message}`
          )
        );
        return;
      }

      if (!sent) {
        this._removePending(requestId);
        reject(
          new Error(
            `OBS request "${requestType}" could not be sent: WebSocket is not writable.`
          )
        );
        return;
      }

      this._log(`Sent request "${requestType}" (${requestId}).`);
    });
  }

  // ---------------------------------------------------------------------------
  // Connection and reconnect lifecycle
  // ---------------------------------------------------------------------------

  _beginAttempt() {
    if (this._manualDisconnect || this._socket) return;

    this._clearConnectTimer();
    this._setState('connecting');
    this._rxBuffer = Buffer.alloc(0);
    this._fragments = null;
    this._handshakeComplete = false;
    this._helloReceived = false;
    this._wsKey = null;
    this._wsAccept = null;

    let target;
    try {
      target = this._parseUrl();
    } catch (error) {
      this._fail(error, { retry: false });
      return;
    }

    let socket;
    try {
      if (target.secure) {
        socket = tls.connect({
          host: target.hostname,
          port: target.port,
          servername: target.servername,
        });
      } else {
        socket = net.connect({
          host: target.hostname,
          port: target.port,
        });
      }
    } catch (error) {
      this._fail(error, { retry: true });
      return;
    }

    this._socket = socket;
    this._handshakeComplete = false;
    socket.setNoDelay(true);

    const handlers = {
      socket,
      data: (chunk) => this._onSocketData(socket, chunk),
      error: (error) => this._onSocketError(socket, error),
      close: () => this._onSocketClose(socket),
      ready: () => {
        if (this._socket !== socket) return;
        this._sendHandshake(socket, target);
      },
    };
    this._socketHandlers = handlers;

    socket.on('data', handlers.data);
    socket.on('error', handlers.error);
    socket.on('close', handlers.close);
    socket.once(target.secure ? 'secureConnect' : 'connect', handlers.ready);

    this._connectTimer = setTimeout(() => {
      if (this._socket !== socket) return;
      this._fail(new Error('Timed out connecting to OBS WebSocket.'), {
        retry: true,
      });
    }, this.connectTimeoutMs);
    if (typeof this._connectTimer.unref === 'function') {
      this._connectTimer.unref();
    }

    this._log(`Connecting to ${target.display}...`);
  }

  _parseUrl() {
    let parsed;
    try {
      parsed = new URL(this._url);
    } catch (error) {
      throw new Error(`Invalid OBS WebSocket URL "${this._url}": ${error.message}`);
    }

    if (parsed.protocol !== 'ws:' && parsed.protocol !== 'wss:') {
      throw new Error(
        `Unsupported OBS WebSocket URL protocol "${parsed.protocol}" (use ws: or wss:).`
      );
    }

    let hostname = parsed.hostname;
    if (hostname.startsWith('[') && hostname.endsWith(']')) {
      hostname = hostname.slice(1, -1);
    }
    if (!hostname) {
      throw new Error('The OBS WebSocket URL must include a hostname.');
    }

    const secure = parsed.protocol === 'wss:';
    const port = parsed.port
      ? Number(parsed.port)
      : secure
        ? 443
        : 80;
    if (!Number.isInteger(port) || port < 1 || port > 65535) {
      throw new Error(`Invalid port in OBS WebSocket URL "${this._url}".`);
    }

    const path = `${parsed.pathname || '/'}${parsed.search}`;
    const hostHeader = parsed.host || hostname;
    return {
      secure,
      hostname,
      port,
      path,
      hostHeader,
      servername: secure && net.isIP(hostname) === 0 ? hostname : undefined,
      display: `${secure ? 'wss' : 'ws'}://${hostHeader}${path}`,
    };
  }

  _sendHandshake(socket, target) {
    if (
      this._socket !== socket ||
      socket.destroyed ||
      !socket.writable ||
      socket.writableEnded ||
      this._wsKey
    ) {
      return;
    }

    this._wsKey = crypto.randomBytes(16).toString('base64');
    this._wsAccept = crypto
      .createHash('sha1')
      .update(this._wsKey + WS_GUID, 'ascii')
      .digest('base64');

    const request = [
      `GET ${target.path} HTTP/1.1`,
      `Host: ${target.hostHeader}`,
      'Upgrade: websocket',
      'Connection: Upgrade',
      `Sec-WebSocket-Key: ${this._wsKey}`,
      'Sec-WebSocket-Version: 13',
      `Sec-WebSocket-Protocol: ${WS_SUBPROTOCOL}`,
      '',
      '',
    ].join('\r\n');

    try {
      socket.write(request, 'utf8');
    } catch (error) {
      this._fail(error, { retry: true });
      return;
    }

    this._log('Sent WebSocket upgrade request.');
  }

  _onSocketData(socket, chunk) {
    if (this._socket !== socket || socket.destroyed) return;

    const incoming = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);

    if (!this._handshakeComplete) {
      this._rxBuffer = Buffer.concat([this._rxBuffer, incoming]);
      const headerEnd = this._rxBuffer.indexOf('\r\n\r\n');

      if (headerEnd === -1) {
        if (this._rxBuffer.length > MAX_HANDSHAKE_BYTES) {
          this._fail(
            new Error('OBS WebSocket handshake response headers were too large.'),
            { retry: true }
          );
        }
        return;
      }

      const headerText = this._rxBuffer
        .subarray(0, headerEnd)
        .toString('latin1');
      const rest = this._rxBuffer.subarray(headerEnd + 4);
      this._rxBuffer = Buffer.alloc(0);

      const handshakeError = this._validateHandshake(headerText);
      if (handshakeError) {
        this._fail(handshakeError, { retry: true });
        return;
      }

      this._handshakeComplete = true;
      this._log('WebSocket handshake accepted.');

      if (rest.length > 0) {
        this._rxBuffer = Buffer.from(rest);
        this._parseFrames(socket);
      }
      return;
    }

    this._rxBuffer = Buffer.concat([this._rxBuffer, incoming]);
    this._parseFrames(socket);
  }

  _validateHandshake(headerText) {
    const lines = headerText.split('\r\n');
    const status = /^HTTP\/1\.1\s+(\d{3})(?:\s|$)/.exec(lines[0] || '');

    if (!status) {
      return new Error(
        `OBS WebSocket handshake failed: invalid HTTP status line "${lines[0] || ''}".`
      );
    }
    if (status[1] !== '101') {
      return new Error(
        `OBS WebSocket handshake failed: expected HTTP 101, received ${status[1]}.`
      );
    }

    const headers = new Map();
    for (let i = 1; i < lines.length; i += 1) {
      const line = lines[i];
      if (!line) continue;
      const colon = line.indexOf(':');
      if (colon === -1) continue;
      headers.set(
        line.slice(0, colon).trim().toLowerCase(),
        line.slice(colon + 1).trim()
      );
    }

    const upgrade = (headers.get('upgrade') || '').toLowerCase();
    if (upgrade !== 'websocket') {
      return new Error(
        'OBS WebSocket handshake failed: missing "Upgrade: websocket" response header.'
      );
    }

    const connectionTokens = (headers.get('connection') || '')
      .toLowerCase()
      .split(',')
      .map((token) => token.trim());
    if (!connectionTokens.includes('upgrade')) {
      return new Error(
        'OBS WebSocket handshake failed: missing "Connection: Upgrade" response header.'
      );
    }

    // OBS must prove it used our random key. This prevents accepting a response
    // that was not created for this request.
    const accept = headers.get('sec-websocket-accept');
    if (!accept) {
      return new Error(
        'OBS WebSocket handshake failed: missing Sec-WebSocket-Accept header.'
      );
    }
    if (accept !== this._wsAccept) {
      return new Error(
        'OBS WebSocket handshake failed: invalid Sec-WebSocket-Accept value.'
      );
    }

    const protocol = headers.get('sec-websocket-protocol');
    if (protocol) {
      const protocols = protocol
        .split(',')
        .map((value) => value.trim())
        .filter(Boolean);
      if (!protocols.includes(WS_SUBPROTOCOL)) {
        return new Error(
          `OBS WebSocket handshake failed: server selected unexpected subprotocol "${protocol}".`
        );
      }
    } else {
      // A strict server should echo the subprotocol. Tolerate a missing echo so a
      // minimal OBS-compatible endpoint still works, while still sending it.
      this._log('Warning: OBS did not echo Sec-WebSocket-Protocol.');
    }

    return null;
  }

  _onSocketError(socket, error) {
    if (this._socket !== socket) return;
    const wrapped = new Error(
      `OBS WebSocket socket error: ${error && error.message ? error.message : String(error)}`
    );
    wrapped.cause = error;
    this._fail(wrapped, { retry: true });
  }

  _onSocketClose(socket) {
    if (this._socket !== socket) return;
    this._fail(new Error('OBS WebSocket connection closed unexpectedly.'), {
      retry: true,
    });
  }

  _fail(error, options = {}) {
    const { retry = true } = options;
    const failure = error instanceof Error ? error : new Error(String(error));
    const message = failure.message || 'Unknown OBS WebSocket error.';
    const socket = this._socket;

    this._lastError = message;
    this._clearConnectTimer();
    this._rejectPending(`OBS WebSocket connection failed: ${message}`);
    this._settleConnect(false, message);

    if (socket) {
      this._detachSocket(socket);
    } else {
      this._rxBuffer = Buffer.alloc(0);
      this._fragments = null;
      this._handshakeComplete = false;
      this._helloReceived = false;
      this._wsKey = null;
      this._wsAccept = null;
    }

    this._log(`Connection failure: ${message}`);
    this._emitError(failure);
    this._setState('error');

    if (retry && !this._manualDisconnect && this.autoReconnect) {
      this._scheduleReconnect();
    }
  }

  _scheduleReconnect() {
    if (
      this._manualDisconnect ||
      !this.autoReconnect ||
      this._socket ||
      this._reconnectTimer
    ) {
      return;
    }

    const attempt = Math.min(this._retryAttempt, 30);
    this._retryAttempt += 1;

    const base = Math.min(
      this.retryMaxMs,
      this.retryBaseMs * Math.pow(2, attempt)
    );
    const jitter =
      this.retryJitterMs > 0
        ? Math.floor(Math.random() * (this.retryJitterMs + 1))
        : 0;
    const delay = Math.min(Number.MAX_SAFE_INTEGER, base + jitter);

    this._log(`Reconnecting in ${delay} ms.`);
    this._reconnectTimer = setTimeout(() => {
      this._reconnectTimer = null;
      if (!this._manualDisconnect) this._beginAttempt();
    }, delay);
    if (typeof this._reconnectTimer.unref === 'function') {
      this._reconnectTimer.unref();
    }
  }

  _detachSocket(socket) {
    if (!socket) return;

    const handlers = this._socketHandlers;
    if (handlers && handlers.socket === socket) {
      socket.removeListener('data', handlers.data);
      socket.removeListener('error', handlers.error);
      socket.removeListener('close', handlers.close);
      socket.removeListener('connect', handlers.ready);
      socket.removeListener('secureConnect', handlers.ready);
      this._socketHandlers = null;
    }

    if (this._socket === socket) this._socket = null;
    this._handshakeComplete = false;
    this._rxBuffer = Buffer.alloc(0);
    this._fragments = null;
    this._wsKey = null;
    this._wsAccept = null;
    this._clearConnectTimer();

    // A late error on a socket we are destroying must not become an unhandled
    // stream error. All functional listeners have been removed above.
    socket.on('error', noop);
    if (!socket.destroyed) socket.destroy();
  }

  _clearConnectTimer() {
    if (this._connectTimer) {
      clearTimeout(this._connectTimer);
      this._connectTimer = null;
    }
  }

  _clearReconnectTimer() {
    if (this._reconnectTimer) {
      clearTimeout(this._reconnectTimer);
      this._reconnectTimer = null;
    }
  }

  _settleConnect(ok, errorMessage) {
    const resolve = this._resolveConnect;
    this._resolveConnect = null;
    this._connectPromise = null;
    if (!resolve) return;

    if (ok) {
      resolve({ ok: true });
    } else {
      resolve({
        ok: false,
        error: errorMessage || 'OBS WebSocket connection failed.',
      });
    }
  }

  // ---------------------------------------------------------------------------
  // RFC 6455 framing
  // ---------------------------------------------------------------------------

  _parseFrames(socket) {
    while (this._socket === socket) {
      const buffer = this._rxBuffer;
      if (buffer.length < 2) return;

      const first = buffer[0];
      const second = buffer[1];
      const fin = (first & 0x80) !== 0;
      const rsv = first & 0x70;
      const opcode = first & 0x0f;
      const masked = (second & 0x80) !== 0;
      let length = second & 0x7f;
      let headerLength = 2;

      if (rsv !== 0) {
        this._protocolError('reserved frame bits were set.');
        return;
      }

      const isControl = (opcode & 0x08) !== 0;
      if (isControl && !fin) {
        this._protocolError('control frames may not be fragmented.');
        return;
      }

      if (length === 126) {
        if (buffer.length < 4) return;
        length = buffer.readUInt16BE(2);
        headerLength = 4;
      } else if (length === 127) {
        if (buffer.length < 10) return;
        const largeLength = buffer.readBigUInt64BE(2);
        if (
          largeLength > BigInt(Number.MAX_SAFE_INTEGER) ||
          largeLength > BigInt(MAX_MESSAGE_BYTES)
        ) {
          this._protocolError(`frame payload is too large (${largeLength} bytes).`);
          return;
        }
        length = Number(largeLength);
        headerLength = 10;
      }

      if (isControl && length > 125) {
        this._protocolError('control frame payload exceeds 125 bytes.');
        return;
      }
      if (length > MAX_MESSAGE_BYTES) {
        this._protocolError(`frame payload is too large (${length} bytes).`);
        return;
      }

      const maskOffset = headerLength;
      if (masked) headerLength += 4;
      if (buffer.length < headerLength + length) return;

      let payload = Buffer.from(
        buffer.subarray(headerLength, headerLength + length)
      );

      if (masked) {
        // OBS normally sends unmasked frames, but RFC 6455 permits either side
        // to mask; unmask before decoding the JSON payload.
        const mask = buffer.subarray(maskOffset, maskOffset + 4);
        for (let i = 0; i < payload.length; i += 1) {
          payload[i] ^= mask[i & 3];
        }
      }

      this._rxBuffer = buffer.subarray(headerLength + length);
      this._handleFrame(opcode, fin, payload);

      if (this._socket !== socket) return;
    }
  }

  _handleFrame(opcode, fin, payload) {
    if (opcode === 0x08) {
      this._handleCloseFrame(payload);
      return;
    }

    if (opcode === 0x09) {
      // Ping -> Pong with the same application data.
      if (!this._sendFrame(0x0a, payload)) {
        this._log('Could not reply to OBS WebSocket ping; socket is closing.');
      }
      return;
    }

    if (opcode === 0x0a) {
      return; // Pong; nothing to do.
    }

    if (opcode === 0x00) {
      const fragments = this._fragments;
      if (!fragments) {
        this._protocolError('received an unexpected continuation frame.');
        return;
      }

      fragments.length += payload.length;
      if (fragments.length > MAX_MESSAGE_BYTES) {
        this._protocolError('fragmented message is too large.');
        return;
      }
      fragments.chunks.push(payload);

      if (fin) {
        const message = Buffer.concat(fragments.chunks, fragments.length);
        const messageOpcode = fragments.opcode;
        this._fragments = null;
        this._handleMessage(messageOpcode, message);
      }
      return;
    }

    if (opcode === 0x01 || opcode === 0x02) {
      if (this._fragments) {
        this._protocolError(
          'received a new data frame before the fragmented message finished.'
        );
        return;
      }

      if (fin) {
        this._handleMessage(opcode, payload);
      } else {
        this._fragments = {
          opcode,
          chunks: [payload],
          length: payload.length,
        };
      }
      return;
    }

    this._protocolError(`unsupported WebSocket opcode 0x${opcode.toString(16)}.`);
  }

  _handleCloseFrame(payload) {
    let code = 1005;
    let reason = '';

    if (payload.length === 1) {
      this._protocolError('close frame had an invalid one-byte payload.');
      return;
    }
    if (payload.length >= 2) {
      code = payload.readUInt16BE(0);
      reason = payload.subarray(2).toString('utf8');
    }

    // Best-effort close reply before tearing the socket down.
    if (payload.length >= 2) {
      this._sendFrame(0x08, payload.subarray(0, Math.min(payload.length, 125)));
    } else {
      this._sendFrame(0x08, Buffer.alloc(0));
    }

    const suffix = reason
      ? ` (code ${code}: ${reason})`
      : code === 1005
        ? ''
        : ` (code ${code})`;
    this._fail(
      new Error(`OBS WebSocket closed the connection${suffix}.`),
      { retry: true }
    );
  }

  _sendFrame(opcode, payload = Buffer.alloc(0)) {
    const socket = this._socket;
    if (
      !this._handshakeComplete ||
      !socket ||
      socket !== this._socket ||
      socket.destroyed ||
      !socket.writable ||
      socket.writableEnded
    ) {
      return false;
    }

    const body = Buffer.isBuffer(payload) ? payload : Buffer.from(payload);
    if ((opcode & 0x08) !== 0 && body.length > 125) return false;

    const frame = encodeClientFrame(opcode, body);
    try {
      socket.write(frame);
      return true;
    } catch (error) {
      this._log(`WebSocket write failed: ${error.message}`);
      return false;
    }
  }

  _sendJson(message) {
    return this._sendFrame(0x01, Buffer.from(JSON.stringify(message), 'utf8'));
  }

  _protocolError(detail) {
    this._fail(
      new Error(`OBS WebSocket protocol error: ${detail}`),
      { retry: true }
    );
  }

  // ---------------------------------------------------------------------------
  // OBS WebSocket v5 messages
  // ---------------------------------------------------------------------------

  _handleMessage(opcode, payload) {
    let message;
    try {
      message = JSON.parse(payload.toString('utf8'));
    } catch (error) {
      this._emitError(
        new Error(`OBS WebSocket sent invalid JSON: ${error.message}`)
      );
      return;
    }

    if (!message || typeof message !== 'object' || typeof message.op !== 'number') {
      this._emitError(new Error('OBS WebSocket sent a malformed message.'));
      return;
    }

    switch (message.op) {
      case 0: // Hello
        this._handleHello(message);
        return;
      case 2: // Identified
        this._handleIdentified(message);
        return;
      case 5: // Event
        this._log(
          `OBS event: ${message.d && message.d.eventType ? message.d.eventType : 'unknown'}.`
        );
        this.emit('event', message);
        return;
      case 7: // RequestResponse
        this._handleRequestResponse(message);
        return;
      case 9: // RequestBatchResponse (not used by this bridge)
      case 8: // RequestBatch (server-to-client requests are not supported)
        this._log(`Ignoring OBS WebSocket op ${message.op}.`);
        return;
      default:
        this._log(`Ignoring unsupported OBS WebSocket op ${message.op}.`);
    }
  }

  _handleHello(message) {
    if (this._helloReceived) {
      this._log('Ignoring duplicate OBS Hello.');
      return;
    }
    this._helloReceived = true;

    const data = message.d && typeof message.d === 'object' ? message.d : {};
    this._setState('authenticating');

    const identify = { rpcVersion: 1 };

    if (data.authentication) {
      if (!this._password) {
        this._fail(new Error('OBS requires a WebSocket password.'), {
          retry: false,
        });
        return;
      }

      const salt = data.authentication.salt;
      const challenge = data.authentication.challenge;
      if (typeof salt !== 'string' || typeof challenge !== 'string') {
        this._fail(
          new Error(
            'OBS requested authentication but sent an invalid salt/challenge.'
          ),
          { retry: true }
        );
        return;
      }

      identify.authentication = hashObsAuth(
        this._password,
        salt,
        challenge
      );
      this._log('OBS requested authentication; sending challenge response.');
    }

    if (!this._sendJson({ op: 1, d: identify })) {
      this._fail(new Error('Could not send OBS Identify message.'), {
        retry: true,
      });
      return;
    }

    this._log('Sent Identify (op 1).');
  }

  _handleIdentified(message) {
    this._clearConnectTimer();
    this._retryAttempt = 0;
    this._setState('connected');
    this._settleConnect(true);

    const negotiated =
      message.d && message.d.negotiatedRpcVersion !== undefined
        ? message.d.negotiatedRpcVersion
        : 'unknown';
    this._log(`Identified with OBS (RPC version ${negotiated}).`);
  }

  _handleRequestResponse(message) {
    const data = message.d && typeof message.d === 'object' ? message.d : {};
    const pending = this._pendingRequests.get(data.requestId);

    if (!pending) {
      this._log(
        `Ignoring response for unknown or timed-out request ${String(data.requestId)}.`
      );
      return;
    }

    this._removePending(data.requestId);

    const status =
      data.requestStatus && typeof data.requestStatus === 'object'
        ? data.requestStatus
        : null;

    if (!status) {
      pending.reject(
        new Error(
          `OBS request "${pending.requestType}" failed: response had no requestStatus.`
        )
      );
      return;
    }

    if (status.result === true) {
      pending.resolve(data.responseData);
      return;
    }

    const code = status.code === undefined ? 'unknown' : status.code;
    const comment =
      status.comment !== undefined &&
      status.comment !== null &&
      String(status.comment).length > 0
        ? String(status.comment)
        : '(no comment)';
    const error = new Error(
      `OBS request "${pending.requestType}" failed with code ${code}: ${comment}`
    );
    error.code = status.code;
    error.comment = status.comment;
    error.requestType = pending.requestType;
    pending.reject(error);
  }

  _removePending(requestId) {
    const pending = this._pendingRequests.get(requestId);
    if (!pending) return null;
    this._pendingRequests.delete(requestId);
    clearTimeout(pending.timer);
    return pending;
  }

  _rejectPending(reason) {
    for (const [requestId, pending] of this._pendingRequests) {
      this._pendingRequests.delete(requestId);
      clearTimeout(pending.timer);
      const error = new Error(
        `OBS request "${pending.requestType}" failed: ${reason}`
      );
      error.requestType = pending.requestType;
      pending.reject(error);
    }
  }

  _emitError(error) {
    this._lastError = error.message;
    // The constructor installs a no-op listener so normal use cannot throw. This
    // guard also covers a consumer that removes every listener and then closes.
    if (this.listenerCount('error') > 0) {
      this.emit('error', error);
    }
  }

  _setState(nextState) {
    if (this._state === nextState) return;
    this._state = nextState;
    this.emit('state', nextState);
  }

  _log(message) {
    this.emit('log', message);
  }
}

function positiveNumber(value, fallback) {
  const number = Number(value);
  return Number.isFinite(number) && number > 0 ? number : fallback;
}

function nonNegativeNumber(value, fallback) {
  const number = Number(value);
  return Number.isFinite(number) && number >= 0 ? number : fallback;
}

/**
 * Encode one masked client-to-server RFC 6455 frame. Outgoing OBS messages are
 * small JSON documents, so they are always sent as a single FIN frame.
 */
function encodeClientFrame(opcode, payload) {
  const length = payload.length;
  let header;
  let maskOffset;

  if (length < 126) {
    header = Buffer.allocUnsafe(6);
    header[0] = 0x80 | opcode;
    header[1] = 0x80 | length;
    maskOffset = 2;
  } else if (length <= 0xffff) {
    header = Buffer.allocUnsafe(8);
    header[0] = 0x80 | opcode;
    header[1] = 0x80 | 126;
    header.writeUInt16BE(length, 2);
    maskOffset = 4;
  } else {
    header = Buffer.allocUnsafe(14);
    header[0] = 0x80 | opcode;
    header[1] = 0x80 | 127;
    header.writeBigUInt64BE(BigInt(length), 2);
    maskOffset = 10;
  }

  const mask = crypto.randomBytes(4);
  mask.copy(header, maskOffset);

  const masked = Buffer.allocUnsafe(length);
  for (let i = 0; i < length; i += 1) {
    masked[i] = payload[i] ^ mask[i & 3];
  }

  return Buffer.concat([header, masked], header.length + masked.length);
}

// `ObsBridge` is the module's main export. The named hash helper is exported for
// tests and for applications that need to verify OBS's challenge algorithm.
module.exports = { ObsBridge, hashObsAuth };
module.exports.ObsBridge = ObsBridge;
