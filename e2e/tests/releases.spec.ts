import { expect, field, test } from '../cms.ts';

test('publish, compare and restore', async ({ cms }) => {
  const page = await cms.signIn('owner');
  const old = await page.goto('/admin/documents/hero').then(() => field(page, 'hero.title', 'en').inputValue());
  await page.goto('/admin/publish');
  await expect(page.getByText('Semua draf sama dengan rilis 1.')).toBeVisible();
  await expect(page.getByRole('button', { name: /^Terbitkan/ })).toHaveCount(0);

  await page.goto('/admin/documents/hero');
  await field(page, 'hero.title', 'en').fill('');
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await page.goto('/admin/publish');
  await expect(page.getByText('Belum dapat diterbitkan, masalah: 1')).toBeVisible();
  await page.getByRole('link', { name: 'Hero — judul (EN)' }).click();
  await expect(field(page, 'hero.title', 'en')).toBeFocused();
  await field(page, 'hero.title', 'en').fill('A new title');
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await page.goto('/admin/publish');
  const change = page.locator('.change');
  await expect(change).toHaveCount(1);
  await expect(change.locator('[data-tone=old]')).toContainText(old);
  await expect(change.locator('[data-tone=new]')).toContainText('A new title');

  // The browser asks for the tick, and nothing is sent.
  await page.getByRole('button', { name: 'Terbitkan rilis 2' }).click();
  await expect(page).toHaveURL(`${cms.origin}/admin/publish`);
  await page.getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Terbitkan rilis 2' }).click();
  await expect(page.getByText('Rilis 2 sudah terbit.')).toBeVisible();
  const row = page.locator('.row').first();
  await expect(row).toContainText('WIB');
  await expect(row).toContainText('owner');
  await expect(row.locator('code')).toHaveText(/^[0-9a-f]{12}$/);

  await page.getByRole('link', { name: 'Rilis 2', exact: true }).click();
  await expect(page.locator('.change')).toContainText('A new title');
  await page.getByRole('link', { name: 'Draf sekarang' }).click();
  await expect(page.getByText('Tidak ada perbedaan.')).toBeVisible();

  await page.goto('/admin/releases/1');
  await page.getByRole('link', { name: 'Pulihkan rilis ini' }).click();
  await expect(page.getByText('semua draf akan diganti dengannya')).toBeVisible();
  await page.getByRole('button', { name: 'Ganti draf dan terbitkan rilis 3' }).click();
  await expect(page.getByText('Rilis 3 sudah terbit')).toBeVisible();
  await page.goto('/admin/documents/hero');
  await expect(field(page, 'hero.title', 'en')).toHaveValue(old);
});

test('an editor saves, and sees why publishing is not there', async ({ cms }) => {
  const page = await cms.signIn('editor');
  await page.goto('/admin/documents/hero');
  await field(page, 'hero.title', 'id').fill('Dari editor');
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.getByText('Tersimpan sebagai revisi 2.')).toBeVisible();
  await page.goto('/admin/publish');
  await expect(page.getByText('Hanya pemilik yang dapat menerbitkan.')).toBeVisible();
  await expect(page.locator('.change')).toContainText('Dari editor');
  await page.goto('/admin/releases/1');
  await expect(page.getByText('Hanya pemilik yang dapat memulihkan rilis.')).toBeVisible();
  await page.goto('/admin/releases/1/restore');
  await expect(page.locator('main').getByRole('button')).toHaveCount(0);
});
