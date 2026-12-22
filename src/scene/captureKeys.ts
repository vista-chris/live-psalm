/** Stable logical keys for persistent camera, capture-device and desktop sources. */
export function collectSceneCaptureKeys(
  scenes: {
    elements: {
      type: string;
      visible?: boolean;
      deviceId?: string;
      sourceId?: string;
    }[];
  }[]
): Set<string> {
  const keys = new Set<string>();
  for (const scene of scenes) {
    for (const element of scene.elements) {
      if (element.visible === false) continue;
      if (element.type === 'camera') {
        keys.add(`camera:${element.deviceId || 'default'}`);
      } else if (element.type === 'videoDevice') {
        keys.add(`video:${element.deviceId || 'default'}`);
      } else if ((element.type === 'display' || element.type === 'window') && element.sourceId) {
        keys.add(`desktop:${element.sourceId}`);
      }
    }
  }
  return keys;
}

export function isPersistentCaptureKey(key: string): boolean {
  return key.startsWith('camera:') || key.startsWith('video:') || key.startsWith('desktop:');
}
