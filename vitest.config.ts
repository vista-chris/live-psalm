import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    // The OBS bridge suite uses node:test and is run separately.
    include: ['tests/**/*.test.ts'],
    environment: 'node',
    testTimeout: 5000
  }
});
