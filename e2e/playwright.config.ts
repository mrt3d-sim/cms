import { defineConfig } from '@playwright/test';

const EDITOR = '**/editor.spec.ts';
/** Sets its own widths. */
const A11Y = '**/a11y.spec.ts';
const viewports = { laptop: [1280, 800], desktop: [1440, 900], phone: [390, 844] } as const;

export default defineConfig({
  testDir: 'tests',
  reporter: 'list',
  fullyParallel: true,
  forbidOnly: Boolean(process.env['CI']),
  globalSetup: './setup.ts',
  timeout: 30_000,
  use: { actionTimeout: 10_000, locale: 'id-ID', timezoneId: 'Asia/Jakarta', trace: 'retain-on-failure' },
  projects: [
    ...Object.entries(viewports).map(([name, [width, height]]) => ({
      name,
      testIgnore: name === 'laptop' ? EDITOR : [EDITOR, A11Y],
      use: { browserName: 'chromium' as const, viewport: { width, height } },
    })),
    // The only part that writes what a browser writes elsewhere, so it runs in a second one; its pictures are in `pictures/`.
    ...(['chromium', 'webkit'] as const).map((browserName) => ({
      name: `editor-${browserName}`,
      testMatch: EDITOR,
      use: { browserName, viewport: { width: 1280, height: 800 } },
    })),
  ],
});
