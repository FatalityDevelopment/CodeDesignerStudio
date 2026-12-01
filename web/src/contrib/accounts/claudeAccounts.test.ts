import { describe, expect, it } from 'vitest';
import { accountChoices, chosenAccount, claudeAccounts, defaultClaudeStatus } from './claudeAccounts';

const status = (account: string | null) => ({ installed: true, path: 'claude', version: '2', loggedIn: !!account, authMethod: null, account, subscription: null });

describe('Claude accounts', () => {
  it('reads the chat\'s account setting', () => {
    expect(chosenAccount('subscription')).toEqual({ auth: 'subscription', claudeAccount: null });
    expect(chosenAccount('apiKey')).toEqual({ auth: 'apiKey', claudeAccount: null });
    expect(chosenAccount('claude:0a1b2c3d')).toEqual({ auth: 'subscription', claudeAccount: '0a1b2c3d' });
    expect(chosenAccount('claude:nope')).toEqual({ auth: 'subscription', claudeAccount: null });
  });

  it('offers every Claude account, then the API key', () => {
    defaultClaudeStatus.set(status('me@one.com'));
    claudeAccounts.set([{ id: '0a1b2c3d', label: 'Work', status: status('me@two.com') }, { id: '11111111', label: 'me@three.com', status: status('me@three.com') }]);
    expect(accountChoices()).toEqual([
      ['subscription', 'Claude (me@one.com)'],
      ['claude:0a1b2c3d', 'Work (me@two.com)'],
      ['claude:11111111', 'me@three.com'],
      ['apiKey', 'API key'],
    ]);
  });
});
