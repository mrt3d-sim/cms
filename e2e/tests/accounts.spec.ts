import { randomBytes } from 'node:crypto';
import type { Page } from '@playwright/test';
import { HERO, expect, fillSignIn, hydrated, ready, test, userPath } from '../cms.ts';
import { MAILPIT } from '../docker.ts';

const MATRIX = '/admin/roles/matrix';
const title = (page: Page, text: string): Promise<void> =>
  expect(page.locator('h1')).toHaveText(text, { useInnerText: true });

/** The link in the one message to this address. */
async function mailedLink(email: string): Promise<string> {
  const read = async (): Promise<string> => {
    const response = await fetch(`${MAILPIT}/view/latest.txt?query=${encodeURIComponent(`to:${email}`)}`);
    return response.ok ? await response.text() : '';
  };
  await expect.poll(read).toContain('http');
  return /http\S+\/invitations\/\w+/.exec(await read())?.[0] ?? '';
}

test.describe('with mail and account events', () => {
  test.use({ connected: true });

  for (const javaScriptEnabled of [true, false]) {
    test(`an invited person signs in with the rights of the role (${javaScriptEnabled ? 'scripts' : 'no scripts'})`, async ({
      cms,
      browser,
    }, info) => {
      test.slow();
      const login = `uji-${info.project.name}-${javaScriptEnabled ? 'a' : 'b'}`;
      const owner = await cms.signIn('owner', { javaScriptEnabled });
      await owner.goto('/admin/invitations');
      await owner.locator('.page-head').getByRole('link', { name: 'Undang orang' }).click();
      await owner.locator('#email').fill(`${login}@example.org`);
      await owner.locator('#login').fill(login);
      // Without a role, and then nothing that was typed is gone.
      await owner.getByRole('button', { name: 'Buat undangan' }).click();
      await expect(owner.getByRole('alert')).toContainText('Pilih paling sedikit satu peran.');
      await owner.getByRole('checkbox', { name: 'viewer' }).check();
      await owner.getByRole('button', { name: 'Buat undangan' }).click();
      // `auth` may wait 8 s for the mail server, and the page 12 s for `auth`.
      const sent = owner.locator('.notice');
      await expect(sent).toContainText(`dikirim ke ${login}@example.org`, { timeout: 15_000 });
      const link = await owner.locator('#link').inputValue();
      expect(await mailedLink(`${login}@example.org`)).toBe(link);
      expect(owner.url()).toBe(`${cms.origin}/admin/invitations/new`);
      const copy = owner.getByRole('button', { name: 'Salin' });
      if (javaScriptEnabled) {
        await hydrated(owner);
        await owner.context().grantPermissions(['clipboard-read', 'clipboard-write']);
        await copy.click();
        await expect(owner.locator('.copy [role=status]')).toHaveText('Disalin.', { useInnerText: true });
        expect(await owner.evaluate(() => navigator.clipboard.readText())).toBe(link);
      } else {
        await expect(copy).toBeHidden();
      }

      const context = await browser.newContext({ javaScriptEnabled });
      const invited = await context.newPage();
      await invited.goto(link);
      const input = randomBytes(24).toString('base64url');
      await invited.locator('#display_name').fill('Uji Undangan');
      for (const field of await invited.locator('input[autocomplete^="new-"]').all()) await field.fill(input);
      await invited.keyboard.press('Enter');
      await invited.waitForURL(`${cms.origin}/admin/content`);
      await context.clearCookies();
      await invited.goto(`${cms.origin}${HERO}`);
      await fillSignIn(invited, login, input);
      await expect(invited).toHaveURL(`${cms.origin}${HERO}`);
      await expect(invited.getByRole('link', { name: 'Sunting' })).toHaveCount(0);
      for (const path of ['/admin/users', MATRIX, '/admin/audit']) {
        expect((await invited.goto(cms.origin + path))?.status(), path).toBe(403);
      }
      await context.close();

      await owner.goto('/admin/invitations');
      await expect(owner.getByRole('row', { name: login })).toContainText('Diterima');
      await owner.goto('/admin/audit?kind=invitation');
      await expect(owner.getByRole('row', { name: 'Undangan dibuat' })).toContainText('owner');
    });
  }

  test('a change of the matrix counts at once', async ({ cms }) => {
    const editor = await cms.signIn('editor');
    await editor.goto(MATRIX);
    await title(editor, 'Akun Anda tidak boleh membuka halaman ini');
    const owner = await cms.signIn('owner');
    await owner.goto(MATRIX);
    await owner.getByRole('button', { name: 'Tinjau perubahan' }).click();
    await expect(owner.locator('.notice')).toContainText('Tidak ada perubahan.');
    await owner.getByRole('checkbox', { name: 'editor: Peran, Lihat' }).check();
    await owner.getByRole('checkbox', { name: 'editor: Peran, Ubah' }).check();
    await owner.getByRole('checkbox', { name: 'editor: Revisi, Lihat' }).uncheck();
    await owner.getByRole('button', { name: 'Tinjau perubahan' }).click();
    await title(owner, 'Periksa perubahan');
    const row = owner.getByRole('row', { name: 'editor' });
    await expect(row).toContainText('Peran, Lihat');
    await expect(row).toContainText('Revisi, Lihat');
    await owner.getByRole('button', { name: 'Simpan perubahan' }).click();
    await expect(owner.locator('.notice')).toContainText('Akun yang terkena: 1');

    await expect(async () => {
      expect((await editor.goto(MATRIX))?.status()).toBe(200);
    }).toPass({ timeout: 5000 });
    expect((await editor.goto('/admin/revisions'))?.status()).toBe(403);
    // What the editor does not hold, the editor does not change. Taking a right of their own away asks once more.
    await editor.goto(MATRIX);
    await expect(editor.getByRole('checkbox', { name: 'viewer: Log audit, Lihat' })).toBeDisabled();
    await expect(editor.getByRole('checkbox', { name: 'viewer: Revisi, Lihat' })).toBeDisabled();
    await expect(editor.getByRole('checkbox', { name: 'viewer: Revisi, Lihat' })).toBeChecked();
    await editor.getByRole('checkbox', { name: 'editor: Konten, Ubah' }).uncheck();
    await editor.getByRole('button', { name: 'Tinjau perubahan' }).click();
    await expect(editor.locator('.notice')).toContainText('Anda sendiri akan kehilangan izin');
    await expect(editor.locator('.notice')).toContainText('Konten, Ubah');
  });

  test('a disabled account is signed out, and comes back when it is enabled', async ({ cms }) => {
    const editor = await cms.signIn('editor');
    const owner = await cms.signIn('owner');
    const act = async (item: string, question: string, button: string): Promise<void> => {
      await hydrated(owner);
      await owner.locator('.page-head .more-menu > summary').click();
      await owner.getByRole('menuitem', { name: item, exact: true }).click();
      const dialog = owner.getByRole('dialog', { name: question });
      await dialog.getByRole('button', { name: button }).click();
    };
    await owner.goto(userPath(cms, 'editor'));
    await act('Nonaktifkan', 'Nonaktifkan akun editor?', 'Nonaktifkan akun');
    await expect(owner.locator('.notice')).toContainText('Akun ini dinonaktifkan');
    await expect(async () => {
      await editor.goto('/admin/content');
      expect(new URL(editor.url()).origin).toBe(cms.auth);
    }).toPass({ timeout: 5000 });
    await fillSignIn(editor, 'editor');
    await expect(editor.getByRole('alert')).toBeVisible();
    await act('Aktifkan', 'Aktifkan akun editor?', 'Aktifkan akun');
    await expect(owner.locator('.notice')).toContainText('aktif lagi');
    await fillSignIn(editor, 'editor');
    await expect(editor).toHaveURL((url) => url.origin === cms.origin);
  });
});

test('an account is created and edited, and the last owner stays', async ({ cms }) => {
  const owner = await cms.signIn('owner');
  await owner.goto('/admin/users');
  await owner.getByRole('link', { name: 'Buat akun' }).click();
  await owner.locator('#login').fill('editor');
  await owner.locator('#name').fill('Uji');
  await owner.getByRole('checkbox', { name: 'viewer' }).check();
  await owner.getByRole('button', { name: 'Buat akun' }).click();
  await expect(owner.getByRole('alert')).toContainText('sudah dipakai');
  await expect(owner.locator('#name')).toHaveValue('Uji');
  await owner.locator('#login').fill('uji');
  await owner.getByRole('button', { name: 'Buat akun' }).click();
  await title(owner, 'Akun uji dibuat');
  await expect(owner.locator('.notice')).toContainText('Tidak ada email yang dikirim.');
  await expect(owner.locator('#link')).toHaveValue(new RegExp(`^${cms.auth}/setup/`));

  await owner.getByRole('link', { name: 'Buka akun' }).click();
  await expect(owner.locator('.page-title')).toContainText('Belum disiapkan');
  await owner.getByRole('link', { name: 'Ubah' }).click();
  await owner.locator('#name').fill('Uji Baru');
  await owner.getByRole('button', { name: 'Simpan nama dan email' }).click();
  await expect(owner.locator('.facts').first()).toContainText('Uji Baru');

  const own = userPath(cms, 'owner');
  await owner.goto(own);
  await expect(owner.getByRole('link', { name: 'Buat tautan penyiapan' })).toHaveCount(0);
  await owner.getByRole('link', { name: 'Ubah' }).click();
  await owner.locator('#name').fill('Pemilik');
  await owner.getByRole('button', { name: 'Simpan nama' }).click();
  await expect(owner.locator('.facts').first()).toContainText('Pemilik');
  await owner.getByRole('link', { name: 'Buka halaman akun' }).click();
  await expect(owner).toHaveURL((url) => url.origin === cms.auth && url.pathname === '/account');

  await owner.goto(`${own}/edit`);
  await owner.getByRole('checkbox', { name: 'owner' }).uncheck();
  await owner.getByRole('checkbox', { name: 'viewer' }).check();
  await owner.getByRole('button', { name: 'Simpan peran' }).click();
  await expect(owner.getByRole('alert')).toContainText('pemilik aktif terakhir');
  await expect(owner.getByRole('checkbox', { name: 'owner' })).not.toBeChecked();
});

test('the matrix fits, keeps its headers in sight, and shows what was changed', async ({ cms }, info) => {
  const page = await cms.signIn('owner');
  await page.goto(MATRIX);
  const region = page.getByRole('region');
  const wide = await region.evaluate((element) => element.scrollWidth - element.clientWidth);
  if (info.project.name !== 'phone') expect(wide).toBe(0);
  await region.evaluate((element) => element.scrollTo(0, element.scrollHeight));
  for (const name of ['editor', 'owner']) {
    await expect(page.getByRole('columnheader', { name })).toBeInViewport();
  }
  const box = page.getByRole('checkbox', { name: 'viewer: Simulasi, Kendalikan' });
  const colour = (): Promise<string> =>
    box.evaluate((element) => getComputedStyle(element.closest('td') ?? element).backgroundColor);
  await page.mouse.move(0, 0);
  const before = await colour();
  await box.check();
  expect(await colour()).not.toBe(before);
  await expect(page.getByRole('checkbox', { name: 'owner: Simulasi, Kendalikan' })).toBeDisabled();
});

test('without auth the content goes on, and these pages offer to try again', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await page.goto('/admin/users?sort=name&dir=asc');
  cms.authContainer('pause');
  expect((await page.reload())?.status()).toBe(503);
  const again = page.getByRole('link', { name: 'Coba lagi' });
  await expect(again).toBeVisible();
  expect((await page.goto('/admin/content'))?.status()).toBe(200);
  await page.goBack();
  cms.authContainer('unpause');
  await ready(cms.auth);
  await again.click();
  await expect(page).toHaveURL(/\/admin\/users\?sort=name&dir=asc$/);
  await title(page, 'Akun');
});

test('the second group is in the rail, and behind one item on a phone', async ({ cms }, info) => {
  const page = await cms.signIn('owner');
  const rail = page.getByRole('navigation', { name: 'Halaman' });
  if (info.project.name === 'phone') {
    await expect(rail.getByRole('link')).toHaveCount(5);
    await rail.getByRole('link', { name: 'Akses' }).click();
    await title(page, 'Akses');
    await page.locator('.links').getByRole('link', { name: 'Log audit' }).click();
    await expect(rail.getByRole('link', { name: 'Akses' })).toHaveAttribute('aria-current', 'page');
  } else {
    await expect(rail.getByRole('link')).toHaveCount(8);
    await rail.getByRole('link', { name: 'Log audit' }).click();
  }
  await title(page, 'Log audit');
  // The accounts of the tests come from the command line, as release 1 does.
  await expect(page.getByRole('row', { name: 'Akun dibuat' }).first()).toContainText('baris perintah');
  await page.goto('/admin/releases');
  await expect(page.getByRole('row', { name: 'Rilis 1' })).toContainText('baris perintah');
});
