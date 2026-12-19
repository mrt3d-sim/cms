import { DISCLAIMER_ID, expect, field, fillSignIn, hydrated, openTools, ready, test } from '../cms.ts';

const HERO = '/admin/documents/hero';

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

  await openTools(page);
  const account = page.locator('.account');
  await expect(account).toContainText('owner');
  await expect(account.getByRole('link', { name: 'Akun' })).toHaveAttribute(
    'href',
    `${cms.auth}/account?return_to=${encodeURIComponent(`${cms.origin}/admin`)}`,
  );
  await account.getByRole('button', { name: 'Keluar' }).click();
  await expect(page).toHaveURL((url) => url.origin === cms.auth && url.pathname === '/signed-out');
  expect((await page.context().cookies()).filter((c) => c.name === 'mrt3d_access')).toEqual([]);
  await page.goto('/admin');
  await expect(page).toHaveURL((url) => url.origin === cms.auth && url.pathname === '/sign-in');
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
  await page.goto(HERO);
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
  await expect(page.locator('nav .header-control')).toHaveCount(0);
  await page.locator('main').getByRole('button', { name: 'Keluar' }).click();
  await expect(page).toHaveURL((url) => url.origin === cms.auth && url.pathname === '/signed-out');

  const viewer = await cms.signIn('viewer');
  await viewer.goto(HERO);
  await expect(viewer.getByText('Akun Anda hanya boleh membaca dokumen ini.')).toBeVisible();
  await expect(viewer.getByRole('button', { name: 'Simpan draf' })).toHaveCount(0);
});

test('publishing is refused as soon as the right is gone, and when auth does not answer', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await page.goto(HERO);
  await field(page, 'hero.title', 'id').fill('Judul baru');
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  const publish = async (): Promise<void> => {
    await page.goto('/admin/publish');
    await page.getByRole('checkbox').check();
    await page.getByRole('button', { name: 'Terbitkan rilis 2' }).click();
  };
  const releases = (): string => cms.sql('SELECT max(id) FROM cms.releases');

  cms.authContainer('pause');
  await publish();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(/Layanan masuk tidak menjawab/);
  expect(releases()).toBe('1');
  cms.authContainer('unpause');
  await ready(cms.auth);

  // The page still has the button: its token is from before.
  await page.goto('/admin/publish');
  await page.getByRole('checkbox').check();
  // There is always an owner.
  cms.sql(setRole('viewer', 'owner'));
  cms.sql(setRole('owner', 'editor'));
  await page.getByRole('button', { name: 'Terbitkan rilis 2' }).click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(/Akun Anda tidak boleh melakukan ini/);
  expect(releases()).toBe('1');

  cms.sql(setRole('owner', 'owner'));
  await publish();
  await expect(page.getByText('Rilis 2 sudah terbit.')).toBeVisible();
});

test('the accounts from before auth are copied and can sign in', async ({ page, cms }) => {
  cms.sql(`
    INSERT INTO cms.users (login, role, hash) SELECT 'old', 'editor', credential_hash FROM auth.users WHERE login = 'editor'`);
  cms.authCommand('user', 'import-cms');
  await page.goto('/admin');
  await fillSignIn(page, 'old');
  await expect(page).toHaveURL(`${cms.origin}/admin`);
  await openTools(page);
  await expect(page.locator('.account')).toContainText('old');
  await page.goto(HERO);
  await expect(page.getByRole('button', { name: 'Simpan draf' })).toBeVisible();
});
