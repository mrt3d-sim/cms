import { randomBytes } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';
import {
  AUTH_IMAGE,
  BROKER,
  CMS_IMAGE,
  DATABASE,
  MAIL,
  MAILPIT,
  NETWORK,
  TEMPLATE,
  WEB_FILE,
  WEB_TEMPLATE,
  cleanUp,
  docker,
  dsn,
} from './docker.ts';

/** PostgreSQL, filled by the command lines of the two images. What opens the accounts exists only while the tests run. */
export default async function setup(): Promise<() => void> {
  cleanUp();
  docker(['network', 'create', NETWORK]);
  const trust = ['-e', 'POSTGRES_HOST_AUTH_METHOD=trust', '-e', 'POSTGRES_USER=mrt3d'];
  // Every test copies and drops a database. Each time the disk is made to write, and on a busy one a sign-in then waits
  // longer than the 2 s of `auth`. Nothing here has to outlive a crash.
  const server = [...trust, 'postgres:18.1-alpine', '-c', 'fsync=off'];
  docker(['run', '-d', '--name', DATABASE, '--label', NETWORK, '--network', NETWORK, ...server]);
  const beside = ['--label', NETWORK, '--network', NETWORK];
  docker(['run', '-d', '--name', BROKER, ...beside, 'rabbitmq:4.2.1-management-alpine']);
  const mailPort = `127.0.0.1:${new URL(MAILPIT).port}:8025`;
  docker(['run', '-d', '--name', MAIL, ...beside, '-p', mailPort, 'axllent/mailpit:v1.35.1']);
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
  const input = randomBytes(24).toString('base64url');
  process.env['CMS_E2E_INPUT'] = input;
  const run = (variable: string, image: string, args: readonly string[], stdin: string | Buffer): string =>
    docker(['run', '-i', '--rm', '--network', NETWORK, '-e', 'AUTH_DEV_MODE=true', '-e', variable, image, ...args], stdin);
  const importBundle = (database: string, file: URL): string =>
    run(`CMS_POSTGRES_DSN=${dsn(database)}`, CMS_IMAGE, ['import'], readFileSync(file));
  for (const role of ['owner', 'editor', 'viewer', 'operator']) {
    const command = ['user', 'create', '--login', role, '--role', role];
    run(`AUTH_POSTGRES_DSN=${dsn(TEMPLATE)}`, AUTH_IMAGE, command, input);
  }
  if (existsSync(WEB_FILE)) {
    const copy = `CREATE DATABASE ${WEB_TEMPLATE} TEMPLATE ${TEMPLATE}`;
    docker(['exec', DATABASE, 'psql', '-h', 'localhost', '-U', 'mrt3d', '-c', copy]);
    importBundle(WEB_TEMPLATE, WEB_FILE);
  }
  importBundle(TEMPLATE, new URL('../seed/bundle.json', import.meta.url));
  for (let tries = 0; ; tries++) {
    try {
      // Not as root: the first command makes the cookie file, and the server must be able to read it.
      docker(['exec', '-u', 'rabbitmq', BROKER, 'rabbitmq-diagnostics', '-q', 'check_port_connectivity']);
      break;
    } catch (error) {
      if (tries === 60) throw error;
      await sleep(500);
    }
  }
  return cleanUp;
}
