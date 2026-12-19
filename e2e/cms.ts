import { type BrowserContextOptions, type Page, test as base, expect } from '@playwright/test';
import { DATABASE, NETWORK, TEMPLATE, docker, dsn } from './docker.ts';

export { expect };

export const DISCLAIMER_ID = 'Konsep/demo — bukan produk resmi MRT Jakarta; data disimulasikan.';
export const DISCLAIMER_EN = 'Concept/demo — not an official MRT Jakarta product; data simulated.';

export interface Cms {
  origin: string;
  /** A page in its own browser context, signed in through the form. */
  signIn(login: 'owner' | 'editor', options?: BrowserContextOptions): Promise<Page>;
  /** One statement on the database of this test. */
  sql(statement: string): string;
  /** Another command of `docker` on the container of the service. */
  container(command: string, ...args: string[]): string;
}

interface Options {
  /** The database to copy. */
  template: string;
  /** Variables of the service, as NAME=value. */
  variables: string[];
}

/** Every test has its own service with its own copy of the database, so the tests can run at the same time. */
export const test = base.extend<{ cms: Cms } & Options>({
  template: [TEMPLATE, { option: true }],
  variables: async ({}, use) => use([]),
  cms: async ({ browser, viewport, template, variables }, use, info) => {
    const port = 18200 + info.parallelIndex;
    const origin = `http://localhost:${port}`;
    const database = `test_${info.parallelIndex}`;
    const name = `cms-e2e-${info.parallelIndex}`;
    const psql = (db: string, statement: string): string =>
      docker(['exec', DATABASE, 'psql', '-h', 'localhost', '-U', 'mrt3d', '-d', db, '-Atc', statement]);
    const remove = (): void => {
      docker(['rm', '-f', name]);
      psql('postgres', `DROP DATABASE IF EXISTS ${database} WITH (FORCE)`);
    };

    remove();
    psql('postgres', `CREATE DATABASE ${database} TEMPLATE ${template} STRATEGY FILE_COPY`);
    const all = [`CMS_POSTGRES_DSN=${dsn(database)}`, `CMS_PUBLIC_ORIGIN=${origin}`, ...variables];
    const env = all.flatMap((variable) => ['-e', variable]);
    // Docker Desktop knows this name by itself, Docker on Linux does not.
    env.push('--add-host', 'host.docker.internal:host-gateway');
    const publish = ['-p', `127.0.0.1:${port}:8082`];
    docker(['run', '-d', '--name', name, '--label', NETWORK, '--network', NETWORK, ...publish, ...env, 'cms']);
    await expect.poll(() => fetch(`${origin}/readyz`).then((r) => r.status, () => 0)).toBe(200);

    const contexts: { close(): Promise<void> }[] = [];
    await use({
      origin,
      async signIn(login, options) {
        const context = await browser.newContext({ baseURL: origin, viewport, ...options });
        contexts.push(context);
        const page = await context.newPage();
        await page.goto('/sign-in');
        await fillSignIn(page, login);
        await page.waitForURL('**/admin');
        return page;
      },
      sql: (statement) => psql(database, statement),
      container: (command, ...args) => docker([command, ...args, name]),
    });
    for (const context of contexts) await context.close();
    remove();
  },
  baseURL: async ({ cms }, use) => use(cms.origin),
});

export function passphrase(): string {
  const phrase = process.env['CMS_E2E_PHRASE'];
  if (!phrase) throw new Error('setup.ts has not run');
  return phrase;
}

export async function fillSignIn(page: Page, login: string, phrase = passphrase()): Promise<void> {
  await page.locator('#login').fill(login);
  await page.locator('#passphrase').fill(phrase);
  await page.keyboard.press('Enter');
}

/** The field of a text: `hero.title` in `id` or `en`. */
export const field = (page: Page, key: string, language: 'id' | 'en') => page.locator(`[id="${key}.${language}"]`);

/** The islands run: only then does a menu know what is chosen. */
export async function hydrated(page: Page): Promise<void> {
  await expect(page.locator('.menu-item[aria-checked=true]')).toHaveCount(2);
}

/** Below 800 px the navigation, the menus and the account are in a panel behind the menu button. */
export async function openTools(page: Page): Promise<void> {
  const toggle = page.locator('.header-toggle');
  if ((await toggle.isVisible()) && !(await page.locator('.header-tools').isVisible())) await toggle.click();
}

/** Every address of the interface that a signed-in owner can open. */
export const PAGES = [
  '/admin',
  '/admin/documents/hero',
  '/admin/documents/station.BHI',
  '/admin/publish',
  '/admin/releases',
  '/admin/releases/1',
  '/admin/releases/1?against=drafts',
  '/admin/releases/1/restore',
  '/admin/nope',
] as const;
