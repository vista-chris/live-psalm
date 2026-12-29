import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { acquireMjpegStream } from '../src/scene/mjpegStreams';

const sharedIpc = {
  invoke: vi.fn(),
  send: vi.fn(),
  on: vi.fn(),
  removeListener: vi.fn()
};

let streamUrl = 'http://127.0.0.1:5555/videofeed';
let createdImages: any[] = [];
let canvasContexts: any[] = [];
let ndiStateListener: ((payload: any) => void) | null = null;

function makeRawFrame(width: number, height: number, seed: number): Uint8Array {
  const payloadLength = width * height * 4;
  const bytes = new Uint8Array(24 + payloadLength);
  bytes.set([0x4c, 0x50, 0x52, 0x31], 0); // LPR1
  const view = new DataView(bytes.buffer);
  view.setUint32(4, width, true);
  view.setUint32(8, height, true);
  view.setUint32(12, 1, true);
  view.setUint32(16, payloadLength, true);
  view.setUint32(20, 1, true);
  for (let i = 0; i < payloadLength; i++) {
    bytes[24 + i] = (seed + i * 13) & 0xff;
  }
  return bytes;
}

function splitChunks(parts: Uint8Array[], pieceSize: number): Uint8Array[] {
  const total = parts.reduce((sum, part) => sum + part.byteLength, 0);
  const joined = new Uint8Array(total);
  let offset = 0;
  for (const part of parts) {
    joined.set(part, offset);
    offset += part.byteLength;
  }
  const chunks: Uint8Array[] = [];
  for (let i = 0; i < joined.byteLength; i += pieceSize) {
    chunks.push(joined.slice(i, i + pieceSize));
  }
  return chunks;
}

function streamResponse(status: number, chunks: Uint8Array[]): Response {
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(chunk);
      controller.close();
    }
  });
  return { ok: status >= 200 && status < 300, status, body } as Response;
}

class MockImageData {
  data: Uint8ClampedArray;
  width: number;
  height: number;

  constructor(data: Uint8ClampedArray | number, width?: number, height?: number) {
    if (typeof data === 'number') {
      this.width = data;
      this.height = width ?? 0;
      this.data = new Uint8ClampedArray(this.width * this.height * 4);
    } else {
      this.data = data;
      this.width = width ?? 0;
      this.height = height ?? 0;
    }
  }
}

async function settle(): Promise<void> {
  for (let i = 0; i < 200; i++) await Promise.resolve();
}

function installDom() {
  createdImages = [];
  canvasContexts = [];
  vi.stubGlobal('document', {
    createElement(tag: string) {
      if (tag === 'canvas') {
        const context = { putImageData: vi.fn() };
        canvasContexts.push(context);
        return {
          width: 0,
          height: 0,
          getContext: () => context
        };
      }
      const img: any = {
        style: {},
        src: '',
        onload: null,
        onerror: null,
        remove: vi.fn()
      };
      createdImages.push(img);
      return img;
    },
    body: {
      appendChild: vi.fn()
    }
  });
  vi.stubGlobal('ImageData', MockImageData);
  vi.stubGlobal('window', { livePsalms: { ipc: sharedIpc } });
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  streamUrl = 'http://127.0.0.1:5555/videofeed';
  sharedIpc.invoke.mockImplementation(async (channel: string) => {
    if (channel === 'mjpeg-start') return { native: true, streamUrl };
    return null;
  });
  sharedIpc.on.mockImplementation((channel: string, listener: (payload: any) => void) => {
    if (channel === 'ndi-receiver-state') ndiStateListener = listener;
  });
  installDom();
});

afterEach(() => {
  vi.clearAllTimers();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('NDI raw stream pump', () => {
  it('reuses ImageData/payload buffers and copies chunks split across frame boundaries', async () => {
    const first = makeRawFrame(6, 4, 7);
    const second = makeRawFrame(6, 4, 91);
    const fetchMock = vi.fn(async () =>
      streamResponse(200, splitChunks([first, second], 17))
    );
    vi.stubGlobal('fetch', fetchMock);

    const frames: any[] = [];
    const errors: any[] = [];
    const unsubscribe = acquireMjpegStream(
      ['ndi://raw-reuse'],
      source => frames.push(source),
      message => errors.push(message)
    );
    await settle();

    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(String(fetchMock.mock.calls[0][0])).toBe('http://127.0.0.1:5555/raw');
    expect(frames).toHaveLength(2);
    expect(errors).toEqual([]);
    expect(canvasContexts).toHaveLength(1);
    const putCalls = canvasContexts[0].putImageData.mock.calls;
    expect(putCalls).toHaveLength(2);
    expect(putCalls[0][0]).toBe(putCalls[1][0]);
    expect(putCalls[1][0].width).toBe(6);
    expect(putCalls[1][0].height).toBe(4);
    expect(Array.from(putCalls[1][0].data)).toEqual(Array.from(second.subarray(24)));

    unsubscribe();
  });

  it('retries /raw with backoff after clean EOF instead of falling back to MJPEG', async () => {
    const frame = makeRawFrame(4, 2, 3);
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(streamResponse(200, splitChunks([frame], 9)))
      .mockResolvedValueOnce(streamResponse(200, splitChunks([frame], 9)));
    vi.stubGlobal('fetch', fetchMock);

    const frames: any[] = [];
    const errors: any[] = [];
    const unsubscribe = acquireMjpegStream(
      ['ndi://raw-retry'],
      source => frames.push(source),
      message => errors.push(message)
    );
    await settle();

    expect(frames).toHaveLength(1);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(createdImages).toHaveLength(0);

    await vi.advanceTimersByTimeAsync(249);
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(1);
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(frames).toHaveLength(2);
    expect(createdImages).toHaveLength(0);
    expect(errors).toEqual([]);

    unsubscribe();
  });

  it('stops retrying when the stream is disposed during backoff', async () => {
    const fetchMock = vi.fn(async () => streamResponse(200, []));
    vi.stubGlobal('fetch', fetchMock);

    const unsubscribe = acquireMjpegStream(
      ['ndi://raw-dispose'],
      () => {},
      () => {}
    );
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(1);

    unsubscribe();
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it('replaces a retrying raw pump when the receiver emits a new ready URL', async () => {
    const frame = makeRawFrame(4, 2, 21);
    const fetchMock = vi.fn(async (input: string) => {
      const url = String(input);
      if (url.includes(':5555/')) return streamResponse(200, []);
      if (url.includes(':6666/')) return streamResponse(200, splitChunks([frame], 7));
      throw new Error(`unexpected URL ${url}`);
    });
    vi.stubGlobal('fetch', fetchMock);

    const frames: any[] = [];
    const unsubscribe = acquireMjpegStream(
      ['ndi://raw-ready-recover'],
      source => frames.push(source),
      () => {}
    );
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(String(fetchMock.mock.calls[0][0])).toBe('http://127.0.0.1:5555/raw');
    expect(ndiStateListener).toBeTypeOf('function');

    ndiStateListener!({
      key: 'ndi://raw-ready-recover',
      state: 'ready',
      streamUrl: 'http://127.0.0.1:6666/videofeed'
    });
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(String(fetchMock.mock.calls[1][0])).toBe('http://127.0.0.1:6666/raw');
    expect(frames).toHaveLength(1);

    await vi.advanceTimersByTimeAsync(1000);
    await settle();
    const oldUrlCalls = fetchMock.mock.calls.filter(call =>
      String(call[0]).includes(':5555/')
    );
    expect(oldUrlCalls).toHaveLength(1);
    expect(frames.length).toBeGreaterThanOrEqual(1);

    unsubscribe();
  });

  it('falls back to legacy MJPEG for a definitive 404 response', async () => {
    const fetchMock = vi.fn(async () => streamResponse(404, []));
    vi.stubGlobal('fetch', fetchMock);

    const unsubscribe = acquireMjpegStream(
      ['ndi://raw-missing'],
      () => {},
      () => {}
    );
    await settle();

    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(createdImages).toHaveLength(1);
    expect(createdImages[0].src).toBe('http://127.0.0.1:5555/videofeed');

    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(1);

    unsubscribe();
  });

  it('reconnects after a transient fetch error with growing backoff', async () => {
    const frame = makeRawFrame(4, 2, 11);
    const fetchMock = vi
      .fn()
      .mockRejectedValueOnce(new TypeError('network down'))
      .mockRejectedValueOnce(new TypeError('still down'))
      .mockResolvedValueOnce(streamResponse(200, splitChunks([frame], 11)));
    vi.stubGlobal('fetch', fetchMock);

    const frames: any[] = [];
    const unsubscribe = acquireMjpegStream(
      ['ndi://raw-network-retry'],
      source => frames.push(source),
      () => {}
    );
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(250);
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(frames).toHaveLength(0);

    await vi.advanceTimersByTimeAsync(499);
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(1);
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(frames).toHaveLength(1);
    expect(createdImages).toHaveLength(0);

    unsubscribe();
  });
});
