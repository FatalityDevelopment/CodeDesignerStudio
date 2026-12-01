// The Claude accounts the chat can run on: Claude Code's own sign-in and the accounts added in Accounts (each
// with a configuration folder of its own, server/src/chat/claudeAccounts.ts). The chat.claude.account setting
// names one: "subscription" (Claude Code's own), "claude:<id>" (an added one) or "apiKey".

import { signal } from '../../base/signals';
import { getSetting } from '../../platform/configuration';

export interface ClaudeStatus {
  installed: boolean; path: string | null; version: string | null; loggedIn: boolean;
  authMethod: string | null; account: string | null; subscription: string | null;
}

export interface AddedClaudeAccount { id: string; label: string; status: ClaudeStatus }

/** The added accounts, as the Accounts page last read them. */
export const claudeAccounts = signal<AddedClaudeAccount[]>([]);
/** Claude Code's own sign-in, as last read. */
export const defaultClaudeStatus = signal<ClaudeStatus | null>(null);

export const ACCOUNT_SETTING = 'chat.claude.account';

/** What the setting chooses: the API key, or a subscription (an added account's id, or null for the default). */
export function chosenAccount(value = getSetting<string>(ACCOUNT_SETTING)): { auth: 'subscription' | 'apiKey'; claudeAccount: string | null } {
  if (value === 'apiKey') { return { auth: 'apiKey', claudeAccount: null }; }
  const id = value?.startsWith('claude:') ? value.slice('claude:'.length) : null;
  return { auth: 'subscription', claudeAccount: id && /^[a-f0-9]{8}$/.test(id) ? id : null };
}

const signedInAs = (s: ClaudeStatus | null | undefined) => (s?.account ? ` (${s.account})` : '');

/** The chat's account picker: every Claude account, then the API key. */
export function accountChoices(): Array<[string, string]> {
  return [
    ['subscription', `Claude${signedInAs(defaultClaudeStatus()) || ' subscription'}`],
    ...claudeAccounts().map(a => [`claude:${a.id}`, `${a.label}${a.status.account && a.status.account !== a.label ? signedInAs(a.status) : ''}`] as [string, string]),
    ['apiKey', 'API key'],
  ];
}

/** A few words on the account the chat uses ("your Claude Code sign-in", "Work"). */
export function chosenAccountName(): string {
  const value = getSetting<string>(ACCOUNT_SETTING);
  if (value === 'apiKey') { return 'your Anthropic API key'; }
  const { claudeAccount } = chosenAccount(value);
  const added = claudeAccounts().find(a => a.id === claudeAccount);
  return added ? `the Claude account "${added.label}"` : 'your Claude Code sign-in';
}

export async function refreshClaudeAccounts(): Promise<void> {
  try {
    const res = await fetch(`/api/accounts?${new URLSearchParams({ claudePath: getSetting<string>('chat.claude.path') })}`);
    if (!res.ok) { return; }
    const body = await res.json() as { claude: ClaudeStatus; claudeAccounts?: AddedClaudeAccount[] };
    defaultClaudeStatus.set(body.claude);
    claudeAccounts.set(body.claudeAccounts ?? []);
  } catch { /* the server is not running */ }
}
