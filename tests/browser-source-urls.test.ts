import { describe, expect, it } from 'vitest';
import { resolveDirectMjpegUrls } from '../src/scene/mjpegStreams';

/**
 * Camera viewer pages wrap the real multipart stream, and capturing such a page
 * in a <webview> crashed the renderer.  These cases pin the URL shapes that must
 * be resolved to the native MJPEG path instead.
 */
describe('resolveDirectMjpegUrls', () => {
  it('resolves a /c/<key> viewer page to its stream URL', () => {
    expect(resolveDirectMjpegUrls('http://192.168.1.50:8080/c/hMLE7FMo')).toEqual([
      'http://192.168.1.50:8080/video?k=hMLE7FMo'
    ]);
  });

  it('keeps a direct MJPEG stream URL unchanged', () => {
    expect(resolveDirectMjpegUrls('http://192.168.1.50:8080/video?k=hMLE7FMo')).toEqual([
      'http://192.168.1.50:8080/video?k=hMLE7FMo'
    ]);
    expect(resolveDirectMjpegUrls('http://cam.local:8080/mjpegfeed')).toEqual([
      'http://cam.local:8080/mjpegfeed'
    ]);
  });

  it('passes NDI sources straight through', () => {
    expect(resolveDirectMjpegUrls('ndi://STUDIO%20CAM')).toEqual(['ndi://STUDIO%20CAM']);
  });

  it('maps the browserfs helper to both of its endpoints', () => {
    expect(resolveDirectMjpegUrls('http://host:9000/browserfs.html')).toEqual([
      'http://host:9000/video',
      'http://host:9000/videofeed'
    ]);
  });

  it('leaves an ordinary web page for the webview path', () => {
    expect(resolveDirectMjpegUrls('https://example.com/watch?v=1')).toEqual([]);
  });
});
