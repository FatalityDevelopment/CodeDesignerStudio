// Accounts: the logins the chat can use, as one screen. Claude Code's own sign-in (your Claude subscription, used
// by Claude Code on this machine), an Anthropic API key (kept by the local server, shown masked), ChatGPT
// through OpenAI's Codex CLI once its engine is added, and GitHub for installing emulators from private releases.

import { useEffect, useState } from 'react';
import { githubAccount, setGithubToken, type GithubAccount } from '../packs/emulatorService';
import { Codicon } from '../../base/Codicon';
import { registerCommand } from '../../platform/commands';
import { getSetting, updateSetting } from '../../platform/configuration';
import { registerActivityAction, registerEditorType } from '../../platform/contributions';
import { confirm } from '../../platform/dialogs';
import { error, info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { newTerminal } from '../terminal/terminalView';

interface Accounts {
  claude: {
    installed: boolean; path: string | null; version: string | null; loggedIn: boolean;
    authMethod: string | null; account: string | null; subscription: string | null;
  };
  anthropicKey: { set: boolean; masked: string | null };
  codex: { installed: boolean };
}

async function fetchAccounts(): Promise<Accounts | null> {
  try {
    const res = await fetch(`/api/accounts?${new URLSearchParams({ claudePath: getSetting<string>('chat.claude.path') })}`);
    return res.ok ? await res.json() : null;
  } catch { return null; }
}

function UseFor({ value, label }: { value: string; label: string }) {
  const active = getSetting<string>('chat.claude.account') === value;
  return (
    <label className={`account-use${active ? ' active' : ''}`}>
      <input type="radio" name="chat-account" checked={active} onChange={() => void updateSetting('chat.claude.account', value)} />
      <span>{active ? `The chat uses ${label}` : `Use ${label} for the chat`}</span>
    </label>
  );
}

function AccountsEditor() {
  const [accounts, setAccounts] = useState<Accounts | null | undefined>(undefined);
  const [key, setKey] = useState('');
  const [busy, setBusy] = useState(false);
  const refresh = () => { void fetchAccounts().then(setAccounts); };
  useEffect(refresh, []);
  // Coming back to the window after signing in elsewhere: look again.
  useEffect(() => {
    window.addEventListener('focus', refresh);
    return () => window.removeEventListener('focus', refresh);
  }, []);

  if (accounts === undefined) { return <div className="editor-loading" />; }
  if (accounts === null) { return <div className="editor-message">The Code Designer server is not running (npm start in server/), so accounts cannot be checked.</div>; }
  const { claude, anthropicKey, codex } = accounts;

  const saveKey = async () => {
    setBusy(true);
    try {
      const res = await fetch('/api/accounts/anthropic-key', { method: 'POST', body: JSON.stringify({ key }) });
      const body = await res.json();
      if (!res.ok) { error(body.error ?? 'The key could not be saved.'); return; }
      setKey('');
      info('The API key is saved on this machine.');
      refresh();
    } finally { setBusy(false); }
  };

  return (
    <div className="accounts">
      <div className="accounts-inner">
        <h1>Accounts</h1>
        <p className="accounts-intro">The logins the chat can use. Credentials stay on this machine.</p>

        <section className="account-card">
          <header><Codicon name="sparkle" /><h2>Claude subscription</h2>
            <button className="action" title="Refresh" onClick={refresh}><Codicon name="refresh" /></button></header>
          {!claude.installed ? (
            <>
              <p>Claude Code is not installed. Install it, then sign in with your Claude account:</p>
              <pre className="account-command">npm install -g @anthropic-ai/claude-code</pre>
              <button className="button" onClick={() => void newTerminal(undefined, undefined, 'npm install -g @anthropic-ai/claude-code')}>Install in a Terminal</button>
            </>
          ) : (
            <>
              <dl className="account-facts">
                <dt>Claude Code</dt><dd>{claude.version ?? 'installed'} <span className="muted">{claude.path}</span></dd>
                <dt>Status</dt>
                <dd>{claude.loggedIn
                  ? <><Codicon name="pass-filled" className="ok" /> Signed in{claude.account ? ` as ${claude.account}` : ''}{claude.subscription ? ` (${claude.subscription})` : ''}{claude.authMethod ? <span className="muted"> · {claude.authMethod}</span> : null}</>
                  : <><Codicon name="circle-slash" className="off" /> Not signed in</>}</dd>
              </dl>
              <p className="muted">The chat runs Claude Code on this machine with its own sign-in, so your Claude Pro or Max plan's usage applies.</p>
              <div className="account-buttons">
                {claude.loggedIn
                  ? <button className="button secondary" onClick={async () => {
                      if (!(await confirm('Sign out of Claude Code?', 'Claude Code in your terminals signs out too.', 'Sign Out'))) { return; }
                      await fetch(`/api/accounts/claude/logout?${new URLSearchParams({ claudePath: getSetting<string>('chat.claude.path') })}`, { method: 'POST' });
                      refresh();
                    }}>Sign Out</button>
                  : <button className="button" onClick={async () => {
                      // Its own console window: the sign-in outlives this page reloading while the browser redirect is pending.
                      const res = await fetch(`/api/accounts/claude/login?${new URLSearchParams({ claudePath: getSetting<string>('chat.claude.path') })}`, { method: 'POST' });
                      const started = res.ok && (await res.json()).started;
                      if (!started) { void newTerminal(undefined, undefined, `& "${claude.path}" auth login`); }
                      info('Finish signing in in the browser window Claude Code opens, then come back here: this page checks again.');
                    }}>Sign In</button>}
                <UseFor value="subscription" label="your Claude subscription" />
              </div>
            </>
          )}
        </section>

        <section className="account-card">
          <header><Codicon name="key" /><h2>Anthropic API key</h2></header>
          <p className="muted">Billed per token to your Anthropic Console account. Create a key at console.anthropic.com.</p>
          {anthropicKey.set ? (
            <div className="account-buttons">
              <code className="account-key">{anthropicKey.masked}</code>
              <button className="button secondary" onClick={async () => {
                if (!(await confirm('Remove the API key?', 'It is deleted from this machine.', 'Remove'))) { return; }
                await fetch('/api/accounts/anthropic-key/remove', { method: 'POST' });
                if (getSetting<string>('chat.claude.account') === 'apiKey') { await updateSetting('chat.claude.account', 'subscription'); }
                refresh();
              }}>Remove</button>
              <UseFor value="apiKey" label="the API key" />
            </div>
          ) : (
            <div className="account-buttons">
              <input className="input account-key-input" type="password" placeholder="sk-ant-…" value={key} autoComplete="off"
                onChange={e => setKey(e.target.value)} onKeyDown={e => { if (e.key === 'Enter' && key) { void saveKey(); } }} aria-label="Anthropic API key" />
              <button className="button" disabled={!key || busy} onClick={() => void saveKey()}>Save</button>
            </div>
          )}
        </section>

        <GithubCard />

        <section className="account-card">
          <header><Codicon name="comment-discussion" /><h2>ChatGPT</h2></header>
          <p>{codex.installed ? 'OpenAI\'s Codex CLI is installed.' : 'OpenAI\'s Codex CLI is not installed.'}{' '}
            Using a ChatGPT sign-in in the chat is not available yet: it comes with a Codex engine for the panel.</p>
        </section>
      </div>
    </div>
  );
}

/** GitHub, for emulators whose releases are private (PX86): a token saved here, else the GitHub CLI's sign-in. */
function GithubCard() {
  const [account, setAccount] = useState<GithubAccount | null>(null);
  const [token, setToken] = useState('');
  const [problem, setProblem] = useState<string | null>(null);
  useEffect(() => { void githubAccount().then(setAccount, () => setAccount(null)); }, []);
  const save = async (value: string | null) => {
    setProblem(null);
    try { setAccount(await setGithubToken(value)); setToken(''); } catch (err) { setProblem((err as Error).message); }
  };
  return (
    <section className="account-card">
      <header><Codicon name="github" /><h2>GitHub</h2></header>
      <p className="muted">For installing emulators whose releases are private (PX86). Only used to read releases from GitHub.</p>
      {!account ? <p className="muted">Checking…</p> : (
        <>
          <p>
            {account.source === 'token' && <>A saved token{account.login ? <>, signed in as <strong>{account.login}</strong></> : ' (GitHub did not accept it)'}.</>}
            {account.source === 'gh' && <>The GitHub CLI&apos;s sign-in{account.login ? <>: <strong>{account.login}</strong></> : ''}. Save a token to use another account.</>}
            {account.source === 'none' && 'Not signed in: public releases still install. Sign in with the GitHub CLI (gh auth login), or save a token with read access to the repositories.'}
          </p>
          {account.source === 'token' ? (
            <div className="account-buttons">
              <code className="account-key">{account.masked}</code>
              <button className="button secondary" onClick={async () => {
                if (await confirm('Remove the GitHub token?', 'It is deleted from this machine.', 'Remove')) { await save(null); }
              }}>Remove</button>
            </div>
          ) : (
            <div className="account-buttons">
              <input className="input account-key-input" type="password" placeholder="github_pat_… or ghp_…" value={token} autoComplete="off"
                onChange={e => setToken(e.target.value)} onKeyDown={e => { if (e.key === 'Enter' && token) { void save(token); } }} aria-label="GitHub token" />
              <button className="button" disabled={!token} onClick={() => void save(token)}>Save Token</button>
            </div>
          )}
          {problem && <p className="run-error">{problem}</p>}
        </>
      )}
    </section>
  );
}

export function activateAccounts(): void {
  registerEditorType({ typeId: 'workbench.accounts', render: () => <AccountsEditor /> });
  registerCommand({
    id: 'workbench.action.openAccounts', title: 'Accounts', category: 'Preferences',
    run: () => editors.openEditor({ typeId: 'workbench.accounts', resource: 'accounts', title: 'Accounts', icon: 'account' }),
  });
  registerActivityAction({ id: 'accounts', icon: 'account', title: 'Accounts', command: 'workbench.action.openAccounts', order: 0 });
}
