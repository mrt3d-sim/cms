import { createHash } from 'node:crypto';
import { createServer } from 'node:http';

export interface Commit {
  message: string;
  branch: string;
  author: unknown;
  committer: unknown;
  bytes: Buffer;
}

/** The part of GitHub that the cms uses: one file in `web`, read and written by the contents API. */
export interface GitHub {
  /** Its address for a container. */
  url: string;
  file: Buffer;
  commits: Commit[];
  reads: number;
  /** Take requests and never answer. */
  silent: boolean;
  close(): void;
}

export const KEY = 'e2e-key';

// How git names a file with these bytes.
const blob = (bytes: Buffer): string => createHash('sha1').update(`blob ${bytes.length}\0`).update(bytes).digest('hex');

export async function startGitHub(file: Buffer): Promise<GitHub> {
  const github: GitHub = { url: '', file, commits: [], reads: 0, silent: false, close: () => undefined };
  const server = createServer(async (request, response) => {
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(chunk as Buffer);
    const send = (status: number, body: object): void => {
      response.writeHead(status, { 'Content-Type': 'application/json' }).end(JSON.stringify(body));
    };
    if (request.method === 'GET') github.reads++;
    if (github.silent) return;
    const { pathname } = new URL(request.url ?? '', 'http://github');
    if (request.headers.authorization !== `Bearer ${KEY}`) return send(401, { message: 'Bad credentials' });
    if (pathname !== '/repos/mrt3d-sim/web/contents/src/content/bundle.json') return send(404, { message: 'Not Found' });
    const sha = blob(github.file);
    if (request.method === 'GET') {
      const content = github.file.toString('base64').replace(/.{60}/g, '$&\n');
      return send(200, { type: 'file', encoding: 'base64', content, sha });
    }
    type Change = Record<string, string | undefined> & { author?: unknown; committer?: unknown };
    const change = JSON.parse(Buffer.concat(chunks).toString()) as Change;
    if (change['sha'] !== sha) return send(409, { message: 'does not match' });
    github.file = Buffer.from(change['content'] ?? '', 'base64');
    const { author, committer } = change;
    github.commits.push({ message: change['message'] ?? '', branch: change['branch'] ?? '', author, committer, bytes: github.file });
    return send(200, { commit: { sha: blob(github.file) } });
  });
  // All interfaces, because on Linux a container reaches the host at the address of a bridge.
  await new Promise<void>((resolve) => server.listen(0, '0.0.0.0', resolve));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('no port');
  github.url = `http://host.docker.internal:${address.port}`;
  github.close = () => {
    server.closeAllConnections();
    server.close();
  };
  return github;
}
