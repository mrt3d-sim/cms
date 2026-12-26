import { type BrowserContextOptions, type Locator, type Page, test as base, expect } from '@playwright/test';
import { AUTH_IMAGE, BROKER, CMS_IMAGE, DATABASE, MAIL, NETWORK, PORT, TEMPLATE, docker, dsn } from './docker.ts';

export { expect };

export const DISCLAIMER_ID = 'Konsep/demo — bukan produk resmi MRT Jakarta; data disimulasikan.';
export const DISCLAIMER_EN = 'Concept/demo — not an official MRT Jakarta product; data simulated.';

/** The accounts, each with the role of that name. */
type Login = 'owner' | 'editor' | 'viewer' | 'operator';

export interface Cms {
  origin: string;
  /** The origin of `auth`. */
  auth: string;
  /** A page in its own browser context, signed in through the form of `auth`. `name`: when the account has another by now. */
  signIn(login: Login, options?: BrowserContextOptions, name?: string): Promise<Page>;
  /** One statement on the database of this test. */
  sql(statement: string): string;
  /** Another command of `docker` on the container of the service. */
  container(command: string, ...args: string[]): string;
  /** The same on the one of `auth`. */
  authContainer(command: string, ...args: string[]): string;
  /** A command of the program `auth` on the database of this test. */
  authCommand(...args: string[]): string;
}

interface Options {
  /** The database to copy. */
  template: string;
  /** Variables of the service, as NAME=value. */
  variables: string[];
  /** Whether `auth` has a mail server and tells the service about changed accounts. */
  connected: boolean;
}

/** Every test has its own two services with their own copy of the database, so the tests can run at the same time. */
export const test = base.extend<{ cms: Cms } & Options>({
  template: [TEMPLATE, { option: true }],
  variables: async ({}, use) => use([]),
  connected: [false, { option: true }],
  cms: [async ({ browser, viewport, template, variables, connected }, use, info) => {
    const port = PORT + info.parallelIndex;
    const origin = `http://localhost:${port}`;
    const database = `test_${info.parallelIndex}`;
    const name = `${NETWORK}-${info.parallelIndex}`;
    const authPort = port + 40;
    const auth = `http://localhost:${authPort}`;
    const authName = `${NETWORK}-auth-${info.parallelIndex}`;
    const psql = (db: string, statement: string): string =>
      docker(['exec', DATABASE, 'psql', '-h', 'localhost', '-U', 'mrt3d', '-d', db, '-Atc', statement]);
    const remove = (): void => {
      docker(['rm', '-f', name, authName]);
      psql('postgres', `DROP DATABASE IF EXISTS ${database} WITH (FORCE)`);
    };

    remove();
    psql('postgres', `CREATE DATABASE ${database} TEMPLATE ${template} STRATEGY FILE_COPY`);
    const run = (container: string, publish: string, image: string, variables: string[], ...more: string[]): void => {
      const env = variables.flatMap((variable) => ['-e', variable]);
      const own = ['--name', container, '--label', NETWORK, '--network', NETWORK, '-p', `127.0.0.1:${publish}`];
      docker(['run', '-d', ...own, ...more, ...env, image]);
    };
    const events = `amqp://${BROKER}:5672/${info.testId}`;
    if (connected) {
      const broker = (...args: string[]): string => docker(['exec', BROKER, 'rabbitmqctl', '-q', ...args]);
      broker('add_vhost', info.testId);
      broker('set_permissions', '-p', info.testId, 'guest', '.*', '.*', '.*');
    }
    run(authName, `${authPort}:8083`, AUTH_IMAGE, [
      // It makes its own signing key then (decision 243).
      'AUTH_DEV_MODE=true',
      `AUTH_POSTGRES_DSN=${dsn(database)}`,
      `AUTH_PUBLIC_ORIGIN=${auth}`,
      `AUTH_ALLOWED_ORIGINS=${origin}`,
      `AUTH_ADMIN_URL=${origin}/admin`,
      `AUTH_HOME_URL=${origin}/`,
      ...(connected ? [`AUTH_SMTP_URL=smtp://${MAIL}:1025`, `AUTH_AMQP_URL=${events}`] : []),
    ]);
    const own = [
      `CMS_POSTGRES_DSN=${dsn(database)}`,
      `CMS_PUBLIC_ORIGIN=${origin}`,
      // Stands for the landing page, so that a test can follow the link.
      `CMS_LANDING_URL=${origin}/healthz`,
      `CMS_AUTH_URL=${auth}`,
      `CMS_AUTH_JWKS_URL=http://${authName}:8083/.well-known/jwks.json`,
      `CMS_AUTH_GRPC_URL=http://${authName}:9083`,
      ...(connected ? [`CMS_AMQP_URL=${events}`] : []),
    ];
    // Docker Desktop knows this name by itself, Docker on Linux does not.
    const host = ['--add-host', 'host.docker.internal:host-gateway'];
    run(name, `${port}:8082`, CMS_IMAGE, [...own, ...variables], ...host);
    for (const service of [auth, origin]) await ready(service);

    const contexts: { close(): Promise<void> }[] = [];
    await use({
      origin,
      auth,
      async signIn(login, options, name = login) {
        const context = await browser.newContext({ baseURL: origin, viewport, ...options });
        contexts.push(context);
        const page = await context.newPage();
        await page.goto('/admin');
        await fillSignIn(page, name);
        await page.waitForURL((url) => url.origin === origin && url.pathname.startsWith('/admin'));
        return page;
      },
      sql: (statement) => psql(database, statement),
      container: (command, ...args) => docker([command, ...args, name]),
      authContainer: (command, ...args) => docker([command, ...args, authName]),
      authCommand: (...args) => docker(['exec', authName, '/auth', ...args]),
    });
    for (const context of contexts) await context.close();
    remove();
    // Of its own, because containers start slowly on a busy machine.
  }, { timeout: 90_000 }],
  baseURL: async ({ cms }, use) => use(cms.origin),
});

export async function ready(service: string): Promise<void> {
  // Docker may accept a connection before the service listens, and then never answer it.
  const status = (): Promise<number> =>
    fetch(`${service}/readyz`, { signal: AbortSignal.timeout(1000) }).then((r) => r.status, () => 0);
  await expect.poll(status, { timeout: 40_000 }).toBe(200);
}

/** The form of `auth`. */
export async function fillSignIn(page: Page, login: string, input = process.env['CMS_E2E_INPUT']): Promise<void> {
  if (!input) throw new Error('setup.ts has not run');
  await page.locator('#login').fill(login);
  await page.locator('input[autocomplete^="current-"]').fill(input);
  await page.keyboard.press('Enter');
}

/** The field of a text: `hero.title` in `id` or `en`. */
export const field = (page: Page, key: string, language: 'id' | 'en') => page.locator(`[id="${key}.${language}"]`);

/** The islands run. */
export async function hydrated(page: Page): Promise<void> {
  await expect(page.locator('html')).toHaveClass(/live/);
}

/** Chooses in the listbox that stands in the place of a native select. */
export async function choose(page: Page, button: Locator, option: string): Promise<void> {
  await button.click();
  await page.getByRole('option', { name: option, exact: true }).click();
}

/** Publishes on the page for it: with scripts a dialog asks, without them a box is ticked. */
export async function publish(page: Page, release: number, javaScriptEnabled = true): Promise<void> {
  const name = `Terbitkan rilis ${release}`;
  if (javaScriptEnabled) {
    await hydrated(page);
    await page.getByRole('button', { name }).click();
    await page.getByRole('dialog').getByRole('button', { name }).click();
  } else {
    await page.getByRole('checkbox').check();
    await page.getByRole('button', { name }).click();
  }
}

/** Below 600 px the menus are in a panel behind the menu button. */
export async function openTools(page: Page): Promise<void> {
  const toggle = page.locator('.header-toggle');
  if ((await toggle.isVisible()) && !(await page.locator('.header-tools').isVisible())) await toggle.click();
}

/** Chooses in the language or the theme menu. */
export async function pick(page: Page, menu: 'lang' | 'theme', item: string): Promise<void> {
  await openTools(page);
  await page.locator(`.${menu}-button`).click();
  await page.getByRole('menuitemradio', { name: item, exact: true }).click();
  await expect(page.locator(`.${menu}-button`)).toHaveAttribute('aria-expanded', 'false');
}

/** The cookie with the choices that all apps share (decision 580). */
export const shared = async (page: Page): Promise<string | undefined> =>
  (await page.context().cookies()).find((cookie) => cookie.name === 'mrt3d_prefs')?.value;
export const share = (page: Page, cms: Cms, value: string): Promise<void> =>
  page.context().addCookies([{ name: 'mrt3d_prefs', value, url: cms.origin }]);

/** What somebody cannot read: text outside of the window or of the control that it stands in. Runs in the page. */
export const lost = (within: string): string[] => {
  const found = document.documentElement.scrollWidth > innerWidth ? ['the page is too wide'] : [];
  for (const root of document.querySelectorAll(within)) {
    const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    while (walk.nextNode()) {
      const [text, parent] = [walk.currentNode, walk.currentNode.parentElement!];
      if (!text.nodeValue!.trim() || !parent.checkVisibility() || parent.closest('svg, .tip, .sr-only, .skip-link, textarea, .table-scroll')) continue;
      // Below 600 px the names of the choices in the header show, else they are for screen readers.
      if (innerWidth >= 600 && parent.closest('.tool-label, .control-label')) continue;
      const range = document.createRange();
      range.selectNodeContents(text);
      const box = (parent.closest('.btn, .chip, .disclaimer, .rail-item, .header-control, .menu') ?? document.body).getBoundingClientRect();
      for (const { left, right, top, bottom } of range.getClientRects()) {
        if (left < box.left - 1 || right > box.right + 1 || top < box.top - 1 || bottom > box.bottom + 1) found.push(text.nodeValue!.trim());
      }
    }
  }
  return found;
};

/** Running text, in whatever element, wider than the 39em that keep a line at 70 characters (a11y.css). Runs in the page. */
export const wide = (): string[] => {
  const display = (element: Element): string => getComputedStyle(element).display;
  return [...document.querySelectorAll<HTMLElement>('main :not(h4, .row-name, table *)')]
    .filter((one) => one.clientWidth > 39 * parseFloat(getComputedStyle(one).fontSize) + 1 && one.innerText.length > 70)
    .filter((one) => [...one.children].every((child) => /^(inline|none)/.test(display(child))))
    .map((one) => one.innerText);
};

export const HERO = '/admin/content/hero';
export const ABOUT = '/admin/content/page.about';
export const STATION = '/admin/station-facts/BHI';

/** Every address of the interface that a signed-in owner can open. */
export const PAGES = [
  '/admin/content',
  HERO,
  `${HERO}/edit`,
  ...['navbar', 'story_order', 'app_links', 'footer', 'page.about', 'page.accessibility'].flatMap((d) => [`/admin/content/${d}`, `/admin/content/${d}/edit`]),
  '/admin/station-facts',
  STATION,
  `${STATION}/edit`,
  '/admin/publish',
  '/admin/releases',
  '/admin/releases/1',
  '/admin/releases/1?against=drafts',
  '/admin/releases/1/restore',
  '/admin/revisions',
  '/admin/revisions?author=nobody',
  '/admin/revisions/hero/1',
  '/admin/revisions/station.BHI/1',
  '/admin/feedback',
  '/admin/access',
  '/admin/users',
  '/admin/users?q=nobody',
  '/admin/users/new',
  '/admin/roles',
  '/admin/roles/new',
  '/admin/roles/owner',
  '/admin/roles/editor',
  '/admin/roles/editor/edit',
  '/admin/roles/editor/delete',
  '/admin/roles/matrix',
  '/admin/invitations',
  '/admin/invitations/new',
  '/admin/audit',
  '/admin/audit?kind=user',
  '/admin/nope',
] as const;

/** The address of an account. */
export const userPath = (cms: Cms, login: string): string =>
  `/admin/users/${cms.sql(`SELECT id FROM auth.users WHERE login = '${login}'`)}`;
