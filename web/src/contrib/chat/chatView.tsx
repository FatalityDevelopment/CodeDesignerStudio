// The chat panel, as VS Code's chat view: the model and MCP status at the top, the conversation (chatItems.tsx),
// and the input with its context and pickers (chatInput.tsx).

import { useEffect, useLayoutEffect, useMemo, useRef } from 'react';
import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { getSetting } from '../../platform/configuration';
import { chatState, ensureChatOpen, items } from './chatService';
import { ChatInput } from './chatInput';
import { Item, repeatsNextError } from './chatItems';
import { ensureCapabilities } from './claudeInfo';
import { restorePoints } from './toolDisplay';
import { ContextMeter, contextSummary } from './usageEditor';

/** The model the chat actually runs and its MCP servers' status, from Claude Code's start-up report. */
function ChatHeader() {
  const state = chatState();
  const context = contextSummary();
  if (!state?.model && !state?.mcpServers?.length && !context) { return null; }
  const servers = state?.mcpServers ?? [];
  const failed = servers.filter(s => s.status !== 'connected');
  return (
    <div className="chat-header">
      {state?.model && <span className="chat-header-model" title="The model this chat runs"><Codicon name="sparkle" /> {state.model}</span>}
      {servers.length > 0 && (
        <button className={`chat-header-mcp${failed.length ? ' failed' : ''}`} onClick={() => void executeCommand('workbench.mcp.listServer')}
          title={servers.map(s => `${s.name}: ${s.status}`).join('\n')}>
          <Codicon name="plug" /> {servers.length - failed.length}/{servers.length} MCP
        </button>
      )}
      <ContextMeter />
    </div>
  );
}

function Welcome() {
  return (
    <div className="chat-welcome">
      <Codicon name="sparkle" className="chat-welcome-icon" />
      <h3>Ask Claude</h3>
      <p>Claude works in the open folder: it reads and edits files, runs commands, and with Ps2Emulator connected it can
        drive the debugger. Edits and commands ask for your approval first, and every change can be reviewed, kept or undone.</p>
      <p className="muted">Add files, a selection or a pasted screenshot as context; type <code>/</code> for skills and commands;
        select code and press <kbd>Ctrl+I</kbd> to ask about it.</p>
      <p className="chat-welcome-account">
        Using {getSetting<string>('chat.claude.account') === 'apiKey' ? 'your Anthropic API key' : 'your Claude Code sign-in'}.{' '}
        <button className="link-button" onClick={() => void executeCommand('workbench.action.openAccounts')}>Manage accounts</button>
      </p>
    </div>
  );
}

export function ChatView() {
  const list = items();
  const busy = !!chatState()?.busy;
  const scroller = useRef<HTMLDivElement>(null);
  const follow = useRef(true);

  useEffect(ensureChatOpen, []);
  useEffect(ensureCapabilities, []);

  useLayoutEffect(() => {
    if (follow.current && scroller.current) { scroller.current.scrollTop = scroller.current.scrollHeight; }
  }, [list]);

  const points = useMemo(() => restorePoints(list), [list]);
  const last = list[list.length - 1];
  const streaming = last?.kind === 'text' || last?.kind === 'thinking';

  return (
    <div className="chat-view">
      <ChatHeader />
      <div className="chat-list" ref={scroller}
        onScroll={e => { const el = e.currentTarget; follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < 30; }}>
        {list.length === 0 ? <Welcome /> : list.map((item, i) => (
          repeatsNextError(item, list[i + 1]) ? null : <Item key={item.id} item={item} changedUserItems={points} />
        ))}
        {busy && !streaming && <div className="chat-working"><Codicon name="loading" className="codicon-modifier-spin" /> Working…</div>}
      </div>
      <ChatInput onSent={() => { follow.current = true; }} />
    </div>
  );
}
