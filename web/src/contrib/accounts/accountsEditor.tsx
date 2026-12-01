// Accounts: the logins the chat can use, as one screen. Claude subscriptions: Claude Code's own sign-in and any added
// accounts, each signed in on its own (claudeAccounts.ts). Claude Code's own sign-in (your Claude subscription, used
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
import { showInputBox } from '../../platform/quickInput';
import { claudeAccounts as claudeAccountsSignal, defaultClaudeStatus, refreshClaudeAccounts, type AddedClaudeAccount, type ClaudeStatus } from './claudeAccounts';

interface Accounts {
  claude: ClaudeStatus;
  claudeAccounts?: AddedClaudeAccount[];
  anthropicKey: { set: boolean; masked: string | null };
  codex: { installed: boolean };
}

async function fetchAccounts(): Promise<Accounts | null> {
  try {
    const res = await fetch(`/api/accounts?${new URLSearchParams({ claudePath: getSetting<string>('chat.claude.path') })}`);
    if (!res.ok) { return null; }
    const body = await res.json() as Accounts;
    defaultClaudeStatus.set(body.claude);
    claudeAccountsSignal.set(body.claudeAccounts ?? []);
    return body;
  } catch { return null; }
}

const claudeQuery = (extra: Record<string, string> = {}) =>
  new URLSearchParams({ claudePath: getSetting<string>('chat.claude.path'), ...extra });

/** Signs an account in: Claude Code's sign-in in its own window, with the email to pre-fill. */
async function signIn(status: ClaudeStatus, id?: string): Promise<void> {
  const email = await showInputBox({
    title: 'Sign in to Claude',
    placeholder: 'The account\'s email (optional: fills in the sign-in page)',
  });
  if (email === undefined) { return; }
  const res = await fetch(`/api/accounts/claude/login?${claudeQuery({ ...(id ? { account: id } : {}), ...(email.trim() ? { email: email.trim() } : {}) })}`, { method: 'POST' });
  const started = res.ok && (await res.json()).started;
  if (!started) {
    // Without a console window of its own (not Windows): a terminal, for Claude Code's own sign-in only.
    if (id) { error('Signing in an added account needs Windows here.'); return; }
    void newTerminal(undefined, undefined, `& "${status.path}" auth login${email.trim() ? ` --email ${email.trim()}` : ''}`);
  }
  info('Claude Code opens the sign-in page in your browser. If the browser is signed in to a different Claude account, '
    + 'copy the link from the Claude Code window into a private window (or a browser profile signed in to this account) and '
    + 'approve it there. Then come back here: this page checks again.', { source: 'Accounts' });
}

async function addAccount(refresh: () => void): Promise<void> {
  const label = await showInputBox({ title: 'Add a Claude account', placeholder: 'A name for it: its email, or "Work"' });
  if (!label?.trim()) { return; }
  const res = await fetch('/api/accounts/claude/add', { method: 'POST', body: JSON.stringify({ label }) });
  const body = await res.json();
  if (!res.ok) { error(body.error ?? 'The account could not be added.'); return; }
  refresh();
  info(`Added "${body.label}". Sign it in, then pick it for the chat.`);
}

/** One Claude account: its sign-in, Sign In / Sign Out, choosing it for the chat, and (an added one) rename and remove. */
function ClaudeAccount({ id, label, detail, status, value, onChange }: {
  id?: string; label: string; detail?: string; status: ClaudeStatus; value: string; onChange: () => void;
}) {
  const query = (extra: Record<string, string> = {}) => claudeQuery({ ...(id ? { account: id } : {}), ...extra });
  return (
    <div className="claude-account">
      <div className="claude-account-head">
        <strong>{label}</strong>{detail && <span className="muted"> · {detail}</span>}
        <span className="spacer" />
        {id && <button className="action" title="Rename" onClick={async () => {
          const name = await showInputBox({ title: 'Rename the account', value: label });
          if (!name?.trim()) { return; }
          await fetch('/api/accounts/claude/rename', { method: 'POST', body: JSON.stringify({ account: id, label: name }) });
          onChange();
        }}><Codicon name="edit" /></button>}
        {id && <button className="action" title="Remove" onClick={async () => {
          if (!(await confirm(`Remove "${label}"?`, 'It is signed out and its folder (its sign-in and chat sessions) is deleted. Your agents, skills and the other accounts are kept.', 'Remove'))) { return; }
          await fetch(`/api/accounts/claude/remove?${query()}`, { method: 'POST' });
          if (getSetting<string>('chat.claude.account') === value) { await updateSetting('chat.claude.account', 'subscription'); }
          onChange();
        }}><Codicon name="trash" /></button>}
      </div>
      <div className="claude-account-status">
        {status.loggedIn
          ? <><Codicon name="pass-filled" className="ok" /> Signed in{status.account ? ` as ${status.account}` : ''}{status.subscription ? ` (${status.subscription})` : ''}{status.authMethod ? <span className="muted"> · {status.authMethod}</span> : null}</>
          : <><Codicon name="circle-slash" className="off" /> Not signed in</>}
      </div>
      <div className="account-buttons">
        {status.loggedIn
          ? <button className="button secondary" onClick={async () => {
              if (!(await confirm(`Sign out of ${label}?`, id ? 'Only this account signs out.' : 'Claude Code in your terminals signs out too.', 'Sign Out'))) { return; }
              await fetch(`/api/accounts/claude/logout?${query()}`, { method: 'POST' });
              onChange();
            }}>Sign Out</button>
          : <button className="button" onClick={() => void signIn(status, id)}>Sign In</button>}
        <UseFor value={value} label={id ? `"${label}"` : 'Claude Code\'s own sign-in'} />
      </div>
    </div>
  );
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
  const claudeAccounts = accounts.claudeAccounts ?? [];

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
          <header><Codicon name="sparkle" /><h2>Claude subscriptions</h2>
            <button className="action" title="Refresh" onClick={refresh}><Codicon name="refresh" /></button></header>
          {!claude.installed ? (
            <>
              <p>Claude Code is not installed. Install it, then sign in with your Claude account:</p>
              <pre className="account-command">npm install -g @anthropic-ai/claude-code</pre>
              <button className="button" onClick={() => void newTerminal(undefined, undefined, 'npm install -g @anthropic-ai/claude-code')}>Install in a Terminal</button>
            </>
          ) : (
            <>
              <p className="muted">The chat runs Claude Code {claude.version ?? ''} on this machine ({claude.path}) with a subscription's own
                sign-in, so that plan's usage applies. Each account keeps its own sign-in; pick the one the chat uses.</p>
              <ClaudeAccount label="Claude Code's own sign-in" detail="also the one your terminals use" status={claude} value="subscription" onChange={refresh} />
              {claudeAccounts.map(a => (
                <ClaudeAccount key={a.id} id={a.id} label={a.label} status={a.status} value={`claude:${a.id}`} onChange={refresh} />
              ))}
              <div className="account-buttons">
                <button className="button secondary" onClick={() => void addAccount(refresh)}><Codicon name="add" /> Add Another Claude Account…</button>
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
  // The chat's account picker names the added accounts: read them once at start.
  void refreshClaudeAccounts();
  registerEditorType({ typeId: 'workbench.accounts', render: () => <AccountsEditor /> });
  registerCommand({
    id: 'workbench.action.openAccounts', title: 'Accounts', category: 'Preferences',
    run: () => editors.openEditor({ typeId: 'workbench.accounts', resource: 'accounts', title: 'Accounts', icon: 'account' }),
  });
  registerActivityAction({ id: 'accounts', icon: 'account', title: 'Accounts', command: 'workbench.action.openAccounts', order: 0 });
}
