import { DISCLAIMER_EN, HERO, STATION, choose, expect, field, fillSignIn, hydrated, publish, test } from '../cms.ts';

const EDIT = `${HERO}/edit`;

test('counts as the server does, shows every problem at its field and saves an incomplete draft', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.goto(EDIT);
  await hydrated(page);
  const id = field(page, 'hero.title', 'id');
  const en = field(page, 'hero.title', 'en');
  const counter = (of: typeof id) => page.locator('.counted', { has: of }).locator('.count');
  await expect(page.getByText('Belum disimpan')).toBeHidden();

  // Two UTF-16 units, one character.
  await id.fill('🚇'.repeat(60));
  await expect(counter(id)).toHaveText(/^60 \/ 60/);
  await expect(counter(id)).toHaveAttribute('data-level', 'near');
  await expect(page.getByText('Belum disimpan')).toBeVisible();
  await id.fill('🚇'.repeat(61));
  await expect(counter(id)).toHaveAttribute('data-level', 'over');
  await en.fill('');
  await page.getByRole('button', { name: 'Simpan draf' }).click();

  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');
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

  await page.goto('/admin/content');
  const row = page.getByRole('row', { name: /Hero/ });
  await expect(row).toContainText('Masalah: 2');
  await expect(row).toContainText('Berubah sejak rilis 1');
  await row.getByRole('link', { name: 'Hero' }).click();
  await page.getByText('Masalah yang menghalangi penerbitan: 2').click();
  await page.getByRole('link', { name: 'Hero — judul (EN)' }).click();
  await expect(en).toBeFocused();
});

test('what the tests of the landing page refuse is said at its field and cannot be published', async ({ cms }) => {
  const page = await cms.signIn('owner');
  await page.goto(EDIT);
  await field(page, 'hero.title', 'id').fill('Data nyata, headway 5 menit .');
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  const title = field(page, 'hero.title', 'id');
  await expect(title).toHaveAccessibleDescription(/Hapus “data nyata”/);
  await expect(title).toHaveAccessibleDescription(/Hapus spasi sebelum tanda baca/);
  await expect(title).toHaveAccessibleDescription(/Tulis “selang antar keberangkatan”/);
  await page.goto('/admin/content/navbar/edit');
  await hydrated(page);
  for (const at of [0, 1, 2]) {
    await page.locator('summary .row-name').nth(at).click();
    await field(page, `links[${at}].label`, 'en').fill('A label of many letters');
  }
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.locator('#links-advice')).toContainText('(English): bersama 72 karakter, paling banyak 60');
  await page.goto('/admin/publish');
  await expect(page.getByText('Belum dapat diterbitkan, masalah: 4')).toBeVisible();
  await expect(page.getByRole('button', { name: /^Terbitkan/ })).toHaveCount(0);
});

test('asks before typed text is left behind', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.goto(EDIT);
  await hydrated(page);
  await field(page, 'hero.title', 'id').fill('Belum selesai');
  const asked = page.waitForEvent('dialog');
  const left = page.locator('.crumbs').getByRole('link', { name: 'Hero' }).click({ noWaitAfter: true });
  const dialog = await asked;
  expect(dialog.type()).toBe('beforeunload');
  await dialog.dismiss();
  await left;
  await expect(field(page, 'hero.title', 'id')).toHaveValue('Belum selesai');
});

test('a conflict keeps both texts and lets the second one decide', async ({ cms }) => {
  const first = await cms.signIn('owner');
  const second = await first.context().newPage();
  await first.goto(EDIT);
  await second.goto(EDIT);
  await field(first, 'hero.title', 'id').fill('Judul pertama');
  await first.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(first.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');

  await field(second, 'hero.title', 'id').fill('Judul kedua');
  await second.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(second.getByRole('alert')).toContainText('owner menyimpan revisi 2 pada');
  await expect(second.locator('#differences')).toContainText('Judul pertama');
  await expect(second.locator('#differences')).toContainText('Judul kedua');
  await expect(field(second, 'hero.title', 'id')).toHaveValue('Judul kedua');
  expect(cms.sql("SELECT rev FROM cms.drafts WHERE document = 'hero'")).toBe('2');

  await second.getByRole('button', { name: 'Simpan teks saya' }).click();
  await expect(second.locator('.toast')).toContainText('Tersimpan sebagai revisi 3.');
  await expect(field(second, 'hero.title', 'id')).toHaveValue('Judul kedua');
});

test('a session that ends does not cost the text', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.goto(EDIT);
  await field(page, 'hero.title', 'id').fill('Diketik lama');
  await page.context().clearCookies();
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.getByRole('alert')).toContainText('Sesi Anda berakhir');
  await expect(field(page, 'hero.title', 'id')).toHaveValue('Diketik lama');

  const opened = page.waitForEvent('popup');
  await page.getByRole('link', { name: 'Masuk di tab baru' }).click();
  const tab = await opened;
  await fillSignIn(tab, 'editor');
  await tab.waitForURL(`${cms.origin}/admin/content`);
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');
  await expect(field(page, 'hero.title', 'id')).toHaveValue('Diketik lama');
});

test('station facts: add, fill, move, remove', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.goto(`${STATION}/edit`);
  const group = page.locator('.row.card').first();
  const facts = group.locator('.row');
  const before = await facts.count();

  await group.getByRole('button', { name: 'Tambah fakta' }).click();
  await expect(facts).toHaveCount(before + 1);
  await expect(page.getByText('Belum disimpan')).toBeVisible();
  const at = `groups[0].facts[${before}]`;
  const plain = (part: string) => page.locator(`[id="${at}.${part}"]`);
  await expect(plain('key')).toBeFocused();
  await plain('key').fill('test-fact');
  await choose(page, plain('source'), 'station · Halaman stasiun');
  for (const language of ['id', 'en'] as const) {
    await field(page, `${at}.label`, language).fill(`Label ${language}`);
    await field(page, `${at}.value`, language).fill(`Nilai ${language}`);
  }

  await page.getByRole('button', { name: `Naikkan Fakta ${before + 1}` }).click();
  const moved = `groups[0].facts[${before - 1}]`;
  await expect(page.locator(`[id="${moved}.key"]`)).toHaveValue('test-fact');
  await expect(page.locator(`[id="${moved}"]`).getByRole('button', { name: /^Naikkan/ })).toBeFocused();
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');
  await expect(page.getByText('Masalah yang menghalangi')).toHaveCount(0);

  await page.locator(`[id="${moved}"]`).getByRole('button', { name: /^Hapus/ }).click();
  await expect(facts).toHaveCount(before);
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 3.');
});

test('everything works without JavaScript', async ({ cms }) => {
  const page = await cms.signIn('owner', { javaScriptEnabled: false });
  await expect(page.locator('.menu-root').first()).toBeHidden();
  await page.goto(EDIT);
  await field(page, 'hero.title', 'id').fill('Tanpa skrip');
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 2.');

  await page.goto(`${STATION}/edit`);
  const entries = page.locator('.row .row');
  const before = await entries.count();
  await page.getByRole('button', { name: 'Tambah fakta' }).first().click();
  await expect(entries).toHaveCount(before + 1);
  await page.getByRole('button', { name: /^Hapus Fakta/ }).first().click();
  await expect(entries).toHaveCount(before);

  await page.goto('/admin/publish');
  await publish(page, 2, false);
  await expect(page.locator('.toast')).toContainText('Rilis 2 sudah terbit.');
  await page.getByRole('link', { name: 'Rilis 1', exact: true }).click();
  await page.getByRole('link', { name: 'Pulihkan rilis ini' }).click();
  await page.getByRole('button', { name: 'Ganti draf dan terbitkan rilis 3' }).click();
  await expect(page.locator('.toast')).toContainText('Rilis 3 sudah terbit dan semua draf kini sama dengannya.');

  // The menu of the account needs no script either.
  await expect(page.getByTestId('disclaimer')).not.toContainText(DISCLAIMER_EN, { useInnerText: true });
  await page.locator('.account-button').click();
  await page.getByRole('button', { name: 'Keluar' }).click();
  await page.waitForURL(`${cms.auth}/signed-out?*`);
});
