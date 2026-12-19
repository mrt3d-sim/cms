import { DISCLAIMER_EN, expect, field, fillSignIn, hydrated, passphrase, test } from '../cms.ts';

const HERO = '/admin/documents/hero';

test('signs in, says what is wrong, and signs out', async ({ page, cms }) => {
  await page.goto('/');
  await expect(page).toHaveURL(`${cms.origin}/sign-in`);
  await fillSignIn(page, 'owner', 'not the passphrase');
  await expect(page.getByRole('alert')).toContainText('Nama pengguna atau frasa sandi salah.');
  await fillSignIn(page, 'owner', passphrase());
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(/Dokumen/);
  await expect(page.locator('.row')).toHaveCount(7);

  if (await page.locator('.header-toggle').isVisible()) await page.locator('.header-toggle').click();
  await page.getByRole('button', { name: 'Keluar' }).click();
  await expect(page).toHaveURL(`${cms.origin}/sign-in`);
  await page.goto('/admin');
  await expect(page).toHaveURL(`${cms.origin}/sign-in`);
});

test('counts as the server does, shows every problem at its field and saves an incomplete draft', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.goto(HERO);
  await hydrated(page);
  const id = field(page, 'hero.title', 'id');
  const en = field(page, 'hero.title', 'en');
  const counter = (of: typeof id) => page.locator('.counted', { has: of }).locator('.count');
  await expect(page.getByText('Belum disimpan')).toBeHidden();

  // Two UTF-16 units, one character.
  await id.fill('🚇'.repeat(60));
  await expect(counter(id)).toHaveText(/^60 \/ 60/);
  await expect(counter(id)).toHaveAttribute('data-over', 'false');
  await expect(page.getByText('Belum disimpan')).toBeVisible();
  await id.fill('🚇'.repeat(61));
  await expect(counter(id)).toHaveAttribute('data-over', 'true');
  await en.fill('');
  await page.getByRole('button', { name: 'Simpan draf' }).click();

  await expect(page.getByText('Tersimpan sebagai revisi 2.')).toBeVisible();
  await expect(page.getByText('Masalah yang menghalangi penerbitan: 2')).toBeVisible();
  await expect(id).toHaveAttribute('aria-invalid', 'true');
  await expect(id).toHaveAccessibleDescription(/Singkatkan menjadi paling banyak 60 karakter/);
  await expect(en).toHaveAccessibleDescription(/Masih kosong\. Isi teksnya\./);
  await page.getByRole('link', { name: 'Hero — judul (EN)' }).click();
  await expect(en).toBeFocused();
  // Not under the header or the bar of the form.
  const box = await en.boundingBox();
  const bar = await page.locator('.bar').boundingBox();
  expect(box && bar && box.y >= bar.y + bar.height).toBe(true);

  await page.goto('/admin');
  await expect(page.locator('.row').first()).toContainText('Masalah: 2');
  await expect(page.locator('.row').first()).toContainText('Berubah sejak rilis 1');
});

test('asks before typed text is left behind', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.goto(HERO);
  await hydrated(page);
  await field(page, 'hero.title', 'id').fill('Belum selesai');
  const asked = page.waitForEvent('dialog');
  const left = page.getByRole('link', { name: 'Semua dokumen' }).click({ noWaitAfter: true });
  const dialog = await asked;
  expect(dialog.type()).toBe('beforeunload');
  await dialog.dismiss();
  await left;
  await expect(field(page, 'hero.title', 'id')).toHaveValue('Belum selesai');
});

test('a conflict keeps both texts and lets the second one decide', async ({ cms }) => {
  const first = await cms.signIn('owner');
  const second = await first.context().newPage();
  await first.goto(HERO);
  await second.goto(HERO);
  await field(first, 'hero.title', 'id').fill('Judul pertama');
  await first.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(first.getByText('Tersimpan sebagai revisi 2.')).toBeVisible();

  await field(second, 'hero.title', 'id').fill('Judul kedua');
  await second.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(second.getByRole('alert')).toContainText('owner menyimpan revisi 2 pada');
  await expect(second.locator('#differences')).toContainText('Judul pertama');
  await expect(second.locator('#differences')).toContainText('Judul kedua');
  await expect(field(second, 'hero.title', 'id')).toHaveValue('Judul kedua');
  expect(cms.sql("SELECT rev FROM cms.drafts WHERE document = 'hero'")).toBe('2');

  await second.getByRole('button', { name: 'Simpan teks saya' }).click();
  await expect(second.getByText('Tersimpan sebagai revisi 3.')).toBeVisible();
  await expect(field(second, 'hero.title', 'id')).toHaveValue('Judul kedua');
});

test('a session that ends does not cost the text', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.goto(HERO);
  await field(page, 'hero.title', 'id').fill('Diketik lama');
  cms.sql("UPDATE cms.sessions SET created_at = now() - interval '8 days'");
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.getByRole('alert')).toContainText('Sesi Anda berakhir');
  await expect(field(page, 'hero.title', 'id')).toHaveValue('Diketik lama');

  const opened = page.waitForEvent('popup');
  await page.getByRole('link', { name: 'Masuk di tab baru' }).click();
  const tab = await opened;
  await fillSignIn(tab, 'editor');
  await tab.waitForURL('**/admin');
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.getByText('Tersimpan sebagai revisi 2.')).toBeVisible();
  await expect(field(page, 'hero.title', 'id')).toHaveValue('Diketik lama');
});

test('station facts: add, fill, move, remove', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.goto('/admin/documents/station.BHI');
  const group = page.locator('.group').first();
  const facts = group.locator('.entry');
  const before = await facts.count();

  await group.getByRole('button', { name: 'Tambah fakta' }).click();
  await expect(facts).toHaveCount(before + 1);
  await expect(page.getByText('Belum disimpan')).toBeVisible();
  const at = `groups[0].facts[${before}]`;
  const plain = (part: string) => page.locator(`[id="${at}.${part}"]`);
  await expect(plain('key')).toBeFocused();
  await plain('key').fill('test-fact');
  await plain('source').selectOption({ index: 1 });
  for (const language of ['id', 'en'] as const) {
    await field(page, `${at}.label`, language).fill(`Label ${language}`);
    await field(page, `${at}.value`, language).fill(`Nilai ${language}`);
  }

  await page.getByRole('button', { name: `Naikkan Fakta ${before + 1}` }).click();
  const moved = `groups[0].facts[${before - 1}]`;
  await expect(page.locator(`[id="${moved}.key"]`)).toHaveValue('test-fact');
  await expect(page.locator(`[id="${moved}"]`).getByRole('button', { name: /^Naikkan/ })).toBeFocused();
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.getByText('Tersimpan sebagai revisi 2.')).toBeVisible();
  await expect(page.getByText('Masalah yang menghalangi')).toHaveCount(0);

  await page.locator(`[id="${moved}"]`).getByRole('button', { name: /^Hapus/ }).click();
  await expect(facts).toHaveCount(before);
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.getByText('Tersimpan sebagai revisi 3.')).toBeVisible();
});

test('everything works without JavaScript', async ({ cms }) => {
  const page = await cms.signIn('owner', { javaScriptEnabled: false });
  await expect(page.locator('.menu-root').first()).toBeHidden();
  await page.goto(HERO);
  await field(page, 'hero.title', 'id').fill('Tanpa skrip');
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.getByText('Tersimpan sebagai revisi 2.')).toBeVisible();

  await page.goto('/admin/documents/station.BHI');
  const entries = page.locator('.entry');
  const before = await entries.count();
  await page.getByRole('button', { name: 'Tambah fakta' }).first().click();
  await expect(entries).toHaveCount(before + 1);
  await page.getByRole('button', { name: /^Hapus Fakta/ }).first().click();
  await expect(entries).toHaveCount(before);

  await page.goto('/admin/publish');
  await page.getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Terbitkan rilis 2' }).click();
  await expect(page.getByText('Rilis 2 sudah terbit.')).toBeVisible();
  await page.getByRole('link', { name: 'Rilis 1', exact: true }).click();
  await page.getByRole('link', { name: 'Pulihkan rilis ini' }).click();
  await page.getByRole('button', { name: 'Ganti draf dan terbitkan rilis 3' }).click();
  await expect(page.getByText('Rilis 3 sudah terbit dan semua draf kini sama dengannya.')).toBeVisible();

  // The popover of the header needs no script either.
  const toggle = page.locator('.header-toggle');
  if (await toggle.isVisible()) await toggle.click();
  await page.getByRole('button', { name: 'Keluar' }).click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(/Masuk/);
  await expect(page.getByTestId('disclaimer')).not.toContainText(DISCLAIMER_EN, { useInnerText: true });
});
