import { existsSync, readFileSync } from 'node:fs';
import { type Cms, HERO, expect, field, publish, test as base } from '../cms.ts';
import { WEB_FILE, WEB_TEMPLATE } from '../docker.ts';
import { type GitHub, KEY, startGitHub } from '../github.ts';

const test = base.extend<{ github: GitHub }>({
  github: async ({}, use) => {
    const github = await startGitHub(readFileSync(WEB_FILE));
    await use(github);
    github.close();
  },
  variables: async ({ github }, use) => use([`CMS_GITHUB_KEY=${KEY}`, `CMS_GITHUB_API_URL=${github.url}`]),
});
test.use({ template: WEB_TEMPLATE });
test.skip(!existsSync(WEB_FILE) && process.env['CMS_REQUIRE_WEB'] !== '1', 'the repo web is not next to this one');

async function latest(cms: Cms): Promise<{ id: string | null; sha256: string; bytes: Buffer }> {
  const response = await fetch(`${cms.origin}/api/v1/releases/latest`);
  const sha256 = (response.headers.get('etag') ?? '').replaceAll('"', '');
  return { id: response.headers.get('release-id'), sha256, bytes: Buffer.from(await response.arrayBuffer()) };
}

const pushes = (cms: Cms): string => cms.sql('SELECT release_id, commit_sha IS NOT NULL FROM cms.pushes ORDER BY 1');

test('publishing the content of web commits nothing, an edit is one commit with the bytes of the release', async ({
  cms,
  github,
}) => {
  const page = await cms.signIn('owner');
  // Without a change the page has no button, so this is the form as the button would send it.
  const { sha256 } = await latest(cms);
  const form = { latest: '1', sha256, confirmed: 'yes' };
  const answer = await page.request.post('/admin/publish', { form, headers: { Origin: cms.origin } });
  expect(answer.url()).toBe(`${cms.origin}/admin/releases?published=2`);
  await expect.poll(() => pushes(cms)).toBe('2|f');
  expect(github.commits).toEqual([]);
  const second = await latest(cms);
  expect(second.id).toBe('2');
  expect(second.bytes.equals(readFileSync(WEB_FILE))).toBe(true);

  await page.goto(`${HERO}/edit`);
  await field(page, 'hero.title', 'en').fill('A new title');
  await page.getByRole('button', { name: 'Simpan draf' }).click();
  await page.goto('/admin/publish');
  await publish(page, 3);
  await expect(page.locator('.toast')).toContainText('Rilis 3 sudah terbit.');
  await expect.poll(() => pushes(cms)).toBe('2|f\n3|t');
  expect(github.commits).toHaveLength(1);
  await page.goto('/admin/releases');
  await expect(page.getByRole('row', { name: /^Rilis 3/ })).toContainText('Sampai');
  await expect(page.getByRole('row', { name: /^Rilis 1/ })).toContainText('Tidak sampai');
  await page.goto('/admin/releases/3');
  await expect(page.locator('.state').getByRole('link', { name: /^commit/ })).toHaveAttribute(
    'href',
    /^https:\/\/github\.com\/mrt3d-sim\/web\/commit\//,
  );
  await page.goto('/admin/releases/2');
  await expect(page.locator('.state')).toContainText('tidak ada commit baru');
  const [commit] = github.commits;
  // An owner without a GitHub address of their own, and no CMS_OWNER_GITHUB_EMAIL: the cms is the author too.
  const itself = { name: 'MRT3D Sim cms', email: 'cms@mrt3d-sim.invalid' };
  expect(commit).toMatchObject({
    message: 'chore(content): release 3\n\nPublished from MRT3D Sim CMS, release 3',
    branch: 'main',
    author: itself,
    committer: itself,
  });
  const third = await latest(cms);
  expect(third.id).toBe('3');
  expect(commit?.bytes.equals(third.bytes)).toBe(true);
  expect(third.bytes.toString()).toContain('A new title');
  expect(cms.container('logs')).not.toContain(KEY);
});

test('a stop does not wait for GitHub', async ({ cms, github }) => {
  github.silent = true;
  const page = await cms.signIn('owner');
  const form = { latest: '1', sha256: (await latest(cms)).sha256, confirmed: 'yes' };
  await page.request.post('/admin/publish', { form, headers: { Origin: cms.origin } });
  await expect.poll(() => github.reads).toBe(1);
  const start = Date.now();
  cms.container('stop', '-t', '14');
  // 5 s for the open connections of the browser, and not the 15 s of the request to GitHub.
  expect(Date.now() - start).toBeLessThan(9_000);
  expect(cms.container('inspect', '-f', '{{.State.ExitCode}}')).toBe('0');
});
