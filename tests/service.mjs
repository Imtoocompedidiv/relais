// Starts the real program, and destinations for it to call.
import { spawn, execFileSync } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import http from 'node:http';
import https from 'node:https';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const program = fileURLToPath(
  new URL(`../target/release/relais${process.platform === 'win32' ? '.exe' : ''}`, import.meta.url),
);
export const token = 'a-token-for-the-tests-only';
export const secret = `whsec_${Buffer.from('thirty-two bytes of test secret.').toString('base64')}`;

export const relais = (...words) => execFileSync(program, words, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });

/** Waits for a condition that nothing but a failure would keep from coming. */
export async function until(condition, what) {
  const limit = Date.now() + 60_000;
  for (;;) {
    const value = await condition();
    if (value) return value;
    if (Date.now() > limit) throw new Error(`still waiting: ${what}`);
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
}

/** A destination that records what it receives. `answer` gives the status of each call. */
export async function destination(answer = () => 204, tls = null) {
  const received = [];
  const serve = async (request, response) => {
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    const { url, headers } = request;
    const call = { url, headers, body: Buffer.concat(chunks).toString(), port: request.socket.remotePort };
    received.push(call);
    const reply = answer(call, received.length);
    const { status, headers: extra } = typeof reply === 'number' ? { status: reply } : reply;
    response.writeHead(status, extra).end();
  };
  const server = tls ? https.createServer(tls, serve) : http.createServer(serve);
  await once(server.listen(0, '127.0.0.1'), 'listening');
  const { port } = server.address();
  const cut = () => server.closeAllConnections();
  const close = () => {
    cut();
    return new Promise((resolve) => server.close(resolve));
  };
  return { received, cut, close, url: `${tls ? 'https' : 'http'}://127.0.0.1:${port}/hook` };
}

export class Service {
  constructor(destinations, settings = []) {
    this.directory = mkdtempSync(join(tmpdir(), 'relais-'));
    this.data = join(this.directory, 'data');
    this.file = join(this.directory, 'settings');
    const lines = Object.entries(destinations).map(([name, url]) => `destination ${name} ${url} ${secret}`);
    const fixed = ['listen 127.0.0.1:0', `data ${this.data}`, `token ${token}`];
    writeFileSync(this.file, [...fixed, ...settings, ...lines].join('\n'));
  }

  /** Resolves when the program listens, or with its status if it stops first. */
  async start() {
    this.process = spawn(program, ['serve', this.file], { stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true });
    this.errors = '';
    this.process.stderr.on('data', (text) => (this.errors += text));
    const stopped = once(this.process, 'exit').then(([status]) => ({ status }));
    const listening = once(createInterface(this.process.stdout), 'line').then(([line]) => ({ line }));
    const { line, status } = await Promise.race([listening, stopped]);
    this.address = line?.replace('listening on ', 'http://');
    return status;
  }

  /** Not asked to stop: killed. */
  async kill() {
    if (!this.process || this.process.exitCode !== null || this.process.signalCode !== null) return;
    const gone = once(this.process, 'exit');
    this.process.kill('SIGKILL');
    await gone;
  }

  async end() {
    await this.kill();
    rmSync(this.directory, { recursive: true, force: true, maxRetries: 10 });
  }

  async ask(method, path, { body, headers } = {}) {
    const authorization = `Bearer ${token}`;
    const response = await fetch(this.address + path, { method, body, headers: { authorization, ...headers } });
    return { status: response.status, json: await response.json() };
  }

  submit(name, key, body) {
    return this.ask('POST', `/events/${name}`, { body, headers: { 'idempotency-key': key } });
  }

  async state(id) {
    return (await this.ask('GET', `/events/${id}`)).json.state;
  }
}
