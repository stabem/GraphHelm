// #3167: forwards GET /health to the URL in the tracked file `upstream` beside this script, so
// `graphhelm keel test sabotage` can break the `runtime-health` journey with a patch to that file.
// Started and stopped by health_app.sh.
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';

const upstream = readFileSync(new URL('./upstream', import.meta.url), 'utf8').trim();
// A sabotage run starts this inside a throwaway worktree. Windows cannot remove a folder that is
// some process's working directory, so hold none of it.
process.chdir(tmpdir());

createServer(async (request, response) => {
  if (request.url === '/__stop') {
    response.end(() => process.exit(0));
    return;
  }
  if (request.url !== '/health') {
    response.writeHead(404).end();
    return;
  }
  try {
    const answer = await fetch(upstream, { signal: AbortSignal.timeout(5000) });
    const body = await answer.text();
    response.writeHead(answer.status, { 'content-type': answer.headers.get('content-type') ?? 'application/json' });
    response.end(body);
  } catch {
    response.writeHead(502).end();
  }
}).listen(Number(process.argv[2]), '127.0.0.1');

// A launch that nobody stops ends by itself.
setTimeout(() => process.exit(0), 600_000).unref();
