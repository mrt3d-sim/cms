import { execFileSync } from 'node:child_process';

/** Names of this run only, so nothing else on the machine is touched. */
export const NETWORK = process.env['CMS_E2E_NAME'] ?? 'cms-e2e';
export const DATABASE = `${NETWORK}-db`;
/** Account events go through it, each test in a virtual host of its own: the accounts have the same ids in every copy. */
export const BROKER = `${NETWORK}-mq`;
/** Takes the messages of `auth`; none leaves this machine. */
export const MAIL = `${NETWORK}-mail`;
/** The first of the ports on this machine: the services take up to 80 from here, Mailpit the 90th. */
export const PORT = Number(process.env['CMS_E2E_PORT'] ?? 18200);
export const MAILPIT = `http://localhost:${PORT + 90}`;
export const CMS_IMAGE = process.env['CMS_IMAGE'] ?? 'cms';
/** The service that people sign in at. CI takes the image of the commit in `.github/workflows/ci.yml`. */
export const AUTH_IMAGE = process.env['AUTH_IMAGE'] ?? 'auth';
/** The database that every test gets a copy of: the landing page as release 1, and one account per role at `auth`. */
export const TEMPLATE = 'template_cms';
/** The same, with the content file of `web`; only when that repo is there. */
export const WEB_TEMPLATE = 'template_web';
export const WEB_FILE = new URL('../../web/src/content/bundle.json', import.meta.url);

export const dsn = (database: string): string => `postgres://mrt3d@${DATABASE}:5432/${database}?sslmode=disable`;

export function docker(args: readonly string[], input?: string | Buffer): string {
  // The time limit of a test cannot stop a call that blocks.
  const timeout = 120_000;
  return execFileSync('docker', args, { encoding: 'utf8', input, stdio: ['pipe', 'pipe', 'pipe'], timeout }).trim();
}

/** Every container of a run carries the name of the network as a label. */
export function cleanUp(): void {
  const ids = docker(['ps', '-aq', '--filter', `label=${NETWORK}`]).split('\n').filter(Boolean);
  if (ids.length > 0) docker(['rm', '-f', '-v', ...ids]);
  if (docker(['network', 'ls', '-q', '--filter', `name=^${NETWORK}$`])) docker(['network', 'rm', NETWORK]);
}
