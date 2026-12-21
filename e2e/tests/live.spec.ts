import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { HERO, expect, field, publish, test as base } from '../cms.ts';

/** The part of `web` that the cms reads (ADR 0016): the sha256 of the bundle it shows. */
interface Web {
  /** Its address for a container. */
  url: string;
  sha256: string;
  close(): void;
}

const test = base.extend<{ web: Web }>({
  web: async ({}, use) => {
    const web: Web = { url: '', sha256: '', close: () => undefined };
    const server = createServer((request, response) => {
      if (request.url !== '/bundle.sha256') return response.writeHead(404).end();
      response.writeHead(200, { 'Content-Type': 'application/octet-stream' }).end(web.sha256);
    });
    // All interfaces, because on Linux a container reaches the host at the address of a bridge.
    await new Promise<void>((resolve) => server.listen(0, '0.0.0.0', resolve));
    web.url = `http://host.docker.internal:${(server.address() as AddressInfo).port}`;
    web.close = () => {
      server.closeAllConnections();
      server.close();
    };
    await use(web);
    web.close();
  },
  variables: async ({ web }, use) => use([`CMS_WEB_URL=${web.url}`]),
});

const sha256Of = async (origin: string, release: number): Promise<string> =>
  (await fetch(`${origin}/api/v1/releases/${release}`)).headers.get('etag')!.replaceAll('"', '');

test('a release is live only when web shows it', async ({ cms, web }) => {
  web.sha256 = await sha256Of(cms.origin, 1);
  const page = await cms.signIn('owner');
  await page.goto(`${HERO}/edit`);
  await field(page, 'hero.title', 'en').fill('A title for the live site');
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await page.goto('/admin/publish');
  await publish(page, 2);
  await expect(page.locator('.toast')).toContainText('Rilis 2 sudah terbit.');
  await expect(page.getByText('Halaman depan mengambil rilis ini dalam sekitar dua menit.')).toBeVisible();
  await expect(page.getByRole('row', { name: /^Rilis 1/ })).toContainText('Tayang');
  await expect(page.getByRole('row', { name: /^Rilis 2/ })).toContainText('Belum tayang');

  web.sha256 = await sha256Of(cms.origin, 2);
  await page.goto('/admin/releases');
  await expect(page.getByRole('row', { name: /^Rilis 2/ })).toContainText('Tayang');
  await expect(page.getByRole('row', { name: /^Rilis 1/ })).toContainText('Tidak tayang');
  await page.goto('/admin/releases/2');
  await expect(page.locator('.state')).toContainText('Tayang');
  // The English text is in the page too, shown by the language menu.
  await expect(page.locator('.state [lang="en"]')).toHaveText('Live');

  web.close();
  await page.goto('/admin/releases');
  await expect(page.getByText('Halaman depan tidak menjawab')).toBeVisible();
  await expect(page.locator('tbody')).not.toContainText('Tayang');
});
