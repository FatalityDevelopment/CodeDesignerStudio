// GitHub releases for the installer: the sign-in (a token saved in Accounts, else the GitHub CLI's, if it is signed
// in), the latest release of a repository, and which of its files is the Windows download.

import { execFile } from 'node:child_process';
import { githubToken } from '../chat/accounts.ts';

export interface ReleaseAsset {
  name: string;
  size: number;
  /** For downloading with the API (works for private repositories). */
  url: string;
  /** "sha256:<hex>" when GitHub recorded one. */
  digest?: string | null;
}

export interface Release {
  tag: string;
  name: string;
  published: string;
  assets: ReleaseAsset[];
}

export type GithubAuth = { source: 'token' | 'gh'; token: string } | { source: 'none' };

let ghCache: { token: string | null; at: number } | null = null;

/** The GitHub CLI's token, if it is installed and signed in (asked at most once a minute). */
function ghToken(): Promise<string | null> {
  if (ghCache && Date.now() - ghCache.at < 60_000) { return Promise.resolve(ghCache.token); }
  return new Promise(done => {
    execFile('gh', ['auth', 'token'], { timeout: 5000, windowsHide: true }, (err, stdout) => {
      const token = !err && /^[\w-]{20,}$/.test(stdout.trim()) ? stdout.trim() : null;
      ghCache = { token, at: Date.now() };
      done(token);
    });
  });
}

export async function githubAuth(): Promise<GithubAuth> {
  const saved = await githubToken();
  if (saved) { return { source: 'token', token: saved }; }
  const gh = await ghToken();
  return gh ? { source: 'gh', token: gh } : { source: 'none' };
}

export function forgetGhToken(): void { ghCache = null; }

function headers(auth: GithubAuth, accept = 'application/vnd.github+json'): Record<string, string> {
  return {
    Accept: accept,
    'User-Agent': 'CodeDesignerStudio',
    'X-GitHub-Api-Version': '2022-11-28',
    ...(auth.source === 'none' ? {} : { Authorization: `Bearer ${auth.token}` }),
  };
}

export class GithubError extends Error {
  readonly status: number;
  constructor(message: string, status: number) {
    super(message);
    this.status = status;
  }
}

/** The signed-in account's login, or null. */
export async function githubLogin(auth: GithubAuth, fetcher: typeof fetch = fetch): Promise<string | null> {
  if (auth.source === 'none') { return null; }
  const res = await fetcher('https://api.github.com/user', { headers: headers(auth), signal: AbortSignal.timeout(10_000) });
  return res.ok ? ((await res.json()) as { login?: string }).login ?? null : null;
}

/** The repository's latest release, or null when it has none. */
export async function latestRelease(repo: string, auth: GithubAuth, fetcher: typeof fetch = fetch): Promise<Release | null> {
  const res = await fetcher(`https://api.github.com/repos/${repo}/releases/latest`, { headers: headers(auth), signal: AbortSignal.timeout(15_000) });
  if (res.status === 404) {
    // No release, or a private repository this sign-in cannot see: GitHub answers 404 to both.
    const repoRes = await fetcher(`https://api.github.com/repos/${repo}`, { headers: headers(auth), signal: AbortSignal.timeout(15_000) });
    if (repoRes.ok) { return null; }
    throw new GithubError(auth.source === 'none'
      ? `${repo} is private or does not exist: sign in to GitHub in Accounts.`
      : `${repo} is not visible to this GitHub sign-in.`, 404);
  }
  if (res.status === 401) { throw new GithubError('The GitHub sign-in was refused: check it in Accounts.', 401); }
  if (res.status === 403 || res.status === 429) { throw new GithubError('GitHub is limiting requests: try again later, or sign in to GitHub in Accounts.', res.status); }
  if (!res.ok) { throw new GithubError(`GitHub answered ${res.status} for ${repo}.`, res.status); }
  const r = await res.json() as { tag_name: string; name: string | null; published_at: string; assets: Array<{ name: string; size: number; url: string; digest?: string | null }> };
  return {
    tag: r.tag_name, name: r.name ?? r.tag_name, published: r.published_at,
    assets: r.assets.map(a => ({ name: a.name, size: a.size, url: a.url, digest: a.digest ?? null })),
  };
}

function globRe(glob: string): RegExp {
  return new RegExp(`^${glob.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.')}$`, 'i');
}

/** The release file to install: the catalog's pattern, else a Windows x64 zip, else the only zip. */
export function pickAsset(assets: ReleaseAsset[], pattern?: string): ReleaseAsset | undefined {
  const zips = assets.filter(a => /\.zip$/i.test(a.name));
  if (pattern) { return assets.find(a => globRe(pattern).test(a.name)); }
  return zips.find(a => /win/i.test(a.name) && /(x64|amd64|x86_64)/i.test(a.name)) ?? zips.find(a => /win/i.test(a.name)) ?? (zips.length === 1 ? zips[0] : undefined);
}

/** Starts downloading a release file. */
export async function downloadAsset(asset: ReleaseAsset, auth: GithubAuth, fetcher: typeof fetch = fetch): Promise<Response> {
  const res = await fetcher(asset.url, { headers: headers(auth, 'application/octet-stream'), redirect: 'follow' });
  if (!res.ok || !res.body) { throw new GithubError(`Downloading ${asset.name} failed (${res.status}).`, res.status); }
  return res;
}
