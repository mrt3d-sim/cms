import { randomBytes } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';
import { DATABASE, NETWORK, TEMPLATE, WEB_FILE, WEB_TEMPLATE, cleanUp, docker, dsn } from './docker.ts';

/** PostgreSQL, filled by the command line of the image `cms`. The passphrase exists only while the tests run. */
export default async function setup(): Promise<() => void> {
  cleanUp();
  docker(['network', 'create', NETWORK]);
  const trust = ['-e', 'POSTGRES_HOST_AUTH_METHOD=trust', '-e', 'POSTGRES_USER=mrt3d'];
  docker(['run', '-d', '--name', DATABASE, '--label', NETWORK, '--network', NETWORK, ...trust, 'postgres:18.1-alpine']);
  for (let tries = 0; ; tries++) {
    try {
      // Over TCP: during its first start, PostgreSQL only listens on the socket.
      docker(['exec', DATABASE, 'psql', '-h', 'localhost', '-U', 'mrt3d', '-c', `CREATE DATABASE ${TEMPLATE}`]);
      break;
    } catch (error) {
      if (tries === 60) throw error;
      await sleep(500);
    }
  }
  const phrase = randomBytes(24).toString('base64url');
  process.env['CMS_E2E_PHRASE'] = phrase;
  const cms = (database: string, args: readonly string[], input: string | Buffer): string =>
    docker(
      ['run', '-i', '--rm', '--network', NETWORK, '-e', `CMS_POSTGRES_DSN=${dsn(database)}`, 'cms', ...args],
      input,
    );
  for (const role of ['owner', 'editor']) cms(TEMPLATE, ['user', 'create', '--login', role, '--role', role], phrase);
  if (existsSync(WEB_FILE)) {
    const copy = `CREATE DATABASE ${WEB_TEMPLATE} TEMPLATE ${TEMPLATE}`;
    docker(['exec', DATABASE, 'psql', '-h', 'localhost', '-U', 'mrt3d', '-c', copy]);
    cms(WEB_TEMPLATE, ['import'], readFileSync(WEB_FILE));
  }
  cms(TEMPLATE, ['import'], readFileSync(new URL('../seed/bundle.json', import.meta.url)));
  return cleanUp;
}
