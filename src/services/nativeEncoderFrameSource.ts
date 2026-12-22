import { getElectronIpc } from './electronBridge';

export interface NativeEncoderFrameSource {
  canvas: HTMLCanvasElement;
  stop: () => void;
}

/**
 * Pulls the native program texture's RGBA readback stream into a canvas that
 * WebCodecs can encode. The program is rendered once by the native renderer;
 * the encoder therefore no longer samples the Electron Broadcast canvas when
 * native projection is active. Falls back to the caller's canvas on failure.
 */
export async function startNativeEncoderFrameSource(
  fallbackCanvas?: HTMLCanvasElement
): Promise<NativeEncoderFrameSource | null> {
  const ipc = getElectronIpc();
  if (!ipc) return null;
  let result: { success?: boolean; url?: string } | null = null;
  try {
    result = await ipc.invoke('native-renderer-frame-url');
  } catch {
    return null;
  }
  if (!result?.success || !result.url) return null;
  const canvas = document.createElement('canvas');
  const context = canvas.getContext('2d', { willReadFrequently: true });
  if (!context) return null;
  const controller = new AbortController();
  let stopped = false;
  let fallbackTimer: number | null = null;
  const startFallback = () => {
    if (stopped || !fallbackCanvas || fallbackTimer !== null) return;
    if (canvas.width === 0 || canvas.height === 0) {
      canvas.width = fallbackCanvas.width;
      canvas.height = fallbackCanvas.height;
    }
    const copy = () => {
      try {
        if (fallbackCanvas.width > 0 && fallbackCanvas.height > 0) {
          context.drawImage(fallbackCanvas, 0, 0, canvas.width, canvas.height);
        }
      } catch {}
    };
    copy();
    fallbackTimer = window.setInterval(copy, 1000 / 30);
  };
  const consume = async () => {
    const response = await fetch(result!.url!, { signal: controller.signal });
    const reader = response.body?.getReader();
    if (!reader) return;
    let buffer = new Uint8Array(0);
    const append = (chunk: Uint8Array) => {
      const joined = new Uint8Array(buffer.length + chunk.length);
      joined.set(buffer, 0);
      joined.set(chunk, buffer.length);
      buffer = joined;
    };
    while (!stopped) {
      const { done, value } = await reader.read();
      if (done || !value) break;
      append(value);
      while (buffer.length >= 24) {
        if (buffer[0] !== 0x4c || buffer[1] !== 0x50 || buffer[2] !== 0x52 || buffer[3] !== 0x31) {
          return;
        }
        const view = new DataView(buffer.buffer, buffer.byteOffset, buffer.byteLength);
        const width = view.getUint32(4, true);
        const height = view.getUint32(8, true);
        const format = view.getUint32(12, true);
        const payloadLength = view.getUint32(16, true);
        if (format !== 1 || width === 0 || height === 0 || width > 8192 || height > 8192 ||
            payloadLength !== width * height * 4) return;
        if (buffer.length < 24 + payloadLength) break;
        if (canvas.width !== width || canvas.height !== height) {
          canvas.width = width;
          canvas.height = height;
        }
        const pixels = new Uint8ClampedArray(payloadLength);
        pixels.set(buffer.subarray(24, 24 + payloadLength));
        context.putImageData(new ImageData(pixels, width, height), 0, 0);
        buffer = buffer.subarray(24 + payloadLength);
      }
    }
  };
  void consume().catch(() => {}).finally(() => startFallback());
  return {
    canvas,
    stop: () => {
      stopped = true;
      controller.abort();
      if (fallbackTimer !== null) {
        window.clearInterval(fallbackTimer);
        fallbackTimer = null;
      }
    }
  };
}
