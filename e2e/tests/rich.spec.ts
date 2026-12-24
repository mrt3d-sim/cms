import { ABOUT, expect, field, publish, test } from '../cms.ts';

/** CMS-17: a form carries Markdown, so a formatted text needs no script. */
test('without scripts a formatted text is written as Markdown, compared, published and restored', async ({ cms }) => {
  const page = await cms.signIn('owner', { javaScriptEnabled: false });
  await page.goto(`${ABOUT}/edit`);
  const intro = field(page, 'intro', 'id');
  const before = await intro.inputValue();
  await intro.fill(`${before}\n# Judul\n- **satu**\n- [dua](/masukan/)\n> *tiga*`);
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await expect(page.locator('.toast')).toContainText('Tersimpan sebagai revisi 1.');
  await expect(intro).toHaveValue(`${before}\n\n# Judul\n\n- **satu**\n- [dua](/masukan/)\n\n> *tiga*`);

  // Only what is new has a mark, and an address is there to read.
  await page.goto('/admin/publish');
  const changed = (tone: 'old' | 'new') => page.locator(`.change [data-tone=${tone}] .changed`);
  const lines = ['Berubah: Judul', 'Berubah: satu', 'Berubah: dua (/masukan/)', 'Berubah: tiga'];
  await expect(changed('new')).toHaveText(lines, { useInnerText: true });
  await expect(changed('old')).toHaveCount(0);
  await publish(page, 2, false);
  await expect(page.locator('.toast')).toContainText('Rilis 2 sudah terbit.');
  const pages = async () => (await fetch(`${cms.origin}/api/v1/releases/latest`).then((response) => response.json())).pages;
  const { about, ...others } = await pages();
  expect(others).toEqual({});
  expect(about.intro.id.slice(-3)).toEqual([
    { type: 'heading', level: 1, text: [{ text: 'Judul' }] },
    { type: 'list', ordered: false, items: [[{ text: 'satu', bold: true }], [{ text: 'dua', href: '/masukan/' }]] },
    { type: 'quote', text: [{ text: 'tiga', italic: true }] },
  ]);

  // Release 1 is older than these pages: the texts of the landing page come back.
  await page.goto('/admin/releases/1/restore');
  await page.getByRole('button', { name: 'Ganti draf dan terbitkan rilis 3' }).click();
  await expect(page.locator('.toast')).toContainText('Rilis 3 sudah terbit');
  expect(await pages()).toBeUndefined();
  await page.goto(`${ABOUT}/edit`);
  await expect(intro).toHaveValue(before);
});
