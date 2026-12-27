declare const __APP_VERSION__: string | undefined;

export const APP_VERSION =
  typeof __APP_VERSION__ === 'string' && __APP_VERSION__ ? __APP_VERSION__ : '0.0.0';

export const APP_REPOSITORY = 'vista-chris/live-psalm';
export const APP_RELEASES_URL = `https://github.com/${APP_REPOSITORY}/releases`;
