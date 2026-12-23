import { DISCLAIMER_ID, HERO, expect, field, fillSignIn, hydrated, pick, publish, ready, shared, test } from '../cms.ts';

const EDIT = `${HERO}/edit`;

/** Gives an account another role, as the admin pages will through `auth`. */
const setRole = (login: string, role: string): string => `
  UPDATE auth.user_roles SET role_code = '${role}' WHERE user_id = (SELECT id FROM auth.users WHERE login = '${login}');
  UPDATE auth.users SET security_version = security_version + 1 WHERE login = '${login}'`;

test('a page asks to sign in at auth, comes back to the same address, and the way out ends it', async ({ page, cms }) => {
  for (const old of ['/', '/sign-in']) {
    await page.goto(old);
    await expect(page).toHaveURL((url) => url.origin === cms.auth && url.pathname === '/sign-in');
  }
  const path = '/admin/releases/1?against=drafts';
  await page.goto(path);
  await expect(page).toHaveURL((url) => url.origin === cms.auth);
  await fillSignIn(page, 'owner', 'not what was set');
  await expect(page.getByRole('alert')).toBeVisible();
  await fillSignIn(page, 'owner');
  await expect(page).toHaveURL(cms.origin + path);
  await expect(page.getByTestId('disclaimer')).toHaveText(DISCLAIMER_ID, { useInnerText: true });

  await hydrated(page);
  await page.locator('.account-button').click();
  const account = page.locator('.account-menu');
  await expect(account).toContainText('owner');
  await expect(account).toContainText('Pemilik');
  await expect(account.getByRole('menuitem', { name: 'Akun saya' })).toHaveAttribute(
    'href',
    `${cms.auth}/account?return_to=${encodeURIComponent(`${cms.origin}/admin`)}`,
  );
  await account.getByRole('menuitem', { name: 'Keluar' }).click();
  await expect(page).toHaveURL((url) => url.origin === cms.auth && url.pathname === '/signed-out');
  expect((await page.context().cookies()).filter((c) => c.name === 'mrt3d_access')).toEqual([]);
  await page.goto('/admin');
  await expect(page).toHaveURL((url) => url.origin === cms.auth && url.pathname === '/sign-in');
});

test('the sign-in page has the language and the theme of the visitor, and so has the page after signing out', async ({ page, cms }) => {
  const html = page.locator('html');
  const shows = async (theme: string, lang: string): Promise<void> => {
    await expect(html).toHaveAttribute('data-theme', theme);
    await expect(html).toHaveAttribute('lang', lang);
  };
  // As the landing page and the dashboard link to the admin. No page of this service is shown on the way.
  await page.goto('/admin?theme=dark&lang=en');
  await expect(page).toHaveURL((url) => url.origin === cms.auth && url.pathname === '/sign-in');
  await shows('dark', 'en');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Sign in', { useInnerText: true });
  await fillSignIn(page, 'owner');
  await expect(page).toHaveURL(`${cms.origin}/admin/content`);
  await shows('dark', 'en');

  await hydrated(page);
  await pick(page, 'theme', 'Light');
  await pick(page, 'lang', 'Bahasa Indonesia');
  expect(await shared(page)).toBe('theme=light&lang=id');
  // Without the cookie only the address of the form can carry them.
  await page.context().clearCookies({ name: 'mrt3d_prefs' });
  await page.locator('.account-button').click();
  await page.getByRole('menuitem', { name: 'Keluar' }).click();
  await expect(page).toHaveURL((url) => url.origin === cms.auth && url.pathname === '/signed-out');
  await shows('light', 'id');

  // The button of the page that has nobody signed in.
  await page.goto('/admin?resumed=1&theme=dark&lang=en');
  await hydrated(page);
  await page.context().clearCookies({ name: 'mrt3d_prefs' });
  await page.locator('main .btn-primary').click();
  await expect(page).toHaveURL((url) => url.origin === cms.auth && url.pathname === '/sign-in');
  await shows('dark', 'en');
});

test('an access token that is over is replaced without a question', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.context().clearCookies({ name: 'mrt3d_access' });
  await page.goto('/admin/releases');
  await expect(page).toHaveURL(`${cms.origin}/admin/releases`);
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(/Rilis/);
  expect((await page.context().cookies()).map((c) => c.name)).toContain('mrt3d_access');
});

test('an open page keeps the session alive', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.clock.install();
  await page.goto(EDIT);
  await hydrated(page);
  await field(page, 'hero.title', 'id').fill('Lama diketik');
  const answered = page.waitForResponse(`${cms.auth}/v1/session/refresh`);
  await page.clock.fastForward('06:00');
  expect((await answered).ok()).toBe(true);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await expect(field(page, 'hero.title', 'id')).toHaveValue('Lama diketik');
});

test('an account without rights sees why, and can sign out', async ({ cms }) => {
  const page = await cms.signIn('operator');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(/Akun Anda tidak boleh membuka halaman ini/);
  await expect(page.locator('.rail-item')).toHaveCount(0);
  await page.locator('main').getByRole('button', { name: 'Keluar' }).click();
  await expect(page).toHaveURL((url) => url.origin === cms.auth && url.pathname === '/signed-out');

  const viewer = await cms.signIn('viewer');
  await viewer.goto(EDIT);
  await expect(viewer.getByText('Akun Anda hanya boleh membaca dokumen ini.')).toBeVisible();
  await expect(viewer.getByRole('button', { name: 'Simpan draf' })).toHaveCount(0);
});

test('publishing is refused as soon as the right is gone, and when auth does not answer', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await page.goto(EDIT);
  await field(page, 'hero.title', 'id').fill('Judul baru');
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  const send = async (): Promise<void> => {
    await page.goto('/admin/publish');
    await publish(page, 2);
  };
  const releases = (): string => cms.sql('SELECT max(id) FROM cms.releases');

  cms.authContainer('pause');
  await send();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(/Layanan masuk tidak menjawab/);
  expect(releases()).toBe('1');
  cms.authContainer('unpause');
  await ready(cms.auth);

  // The page still has the button: its token is from before.
  await page.goto('/admin/publish');
  await hydrated(page);
  // There is always an owner.
  cms.sql(setRole('viewer', 'owner'));
  cms.sql(setRole('owner', 'editor'));
  await publish(page, 2);
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(/Akun Anda tidak boleh melakukan ini/);
  expect(releases()).toBe('1');

  cms.sql(setRole('owner', 'owner'));
  await send();
  await expect(page.locator('.toast')).toContainText('Rilis 2 sudah terbit.');
});
