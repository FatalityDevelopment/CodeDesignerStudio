// The Output panel, as VS Code's: a channel picker in the panel title, and the selected channel's lines,
// following the end unless the user scrolled up.

import { useEffect, useLayoutEffect, useRef } from 'react';
import { registerCommand } from '../../platform/commands';
import { registerView, registerViewContainer } from '../../platform/contributions';
import { registerKeybinding } from '../../platform/keybindings';
import { channels, getChannel, selectedChannel, setShowChannelHandler } from '../../platform/output';
import { layout, showPanelContainer, updateLayout } from '../../workbench/layout';

export const APP_CHANNEL = 'Code Designer';

function current() {
  const list = channels();
  return list.find(c => c.name === selectedChannel()) ?? list[0];
}

function ChannelPicker() {
  const selected = current();
  return (
    <select className="select" aria-label="Output channel" value={selected?.name ?? ''} onChange={e => selectedChannel.set(e.target.value)}>
      {channels().map(c => <option key={c.name} value={c.name}>{c.name}</option>)}
    </select>
  );
}

function OutputView() {
  const selected = current();
  const ref = useRef<HTMLPreElement>(null);
  const follow = useRef(true);

  useLayoutEffect(() => {
    if (follow.current && ref.current) { ref.current.scrollTop = ref.current.scrollHeight; }
  }, [selected?.lines]);

  useEffect(() => { follow.current = true; }, [selected?.name]);

  return (
    <div className="output-view">
      <pre ref={ref} className="output-text" tabIndex={0}
        onScroll={e => { const el = e.currentTarget; follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < 4; }}>
        {selected?.lines.join('\n')}
      </pre>
    </div>
  );
}

export function activateOutput(): void {
  registerViewContainer({ id: 'output', title: 'Output', icon: 'output', location: 'panel', order: 10 });
  registerView({
    id: 'workbench.panel.output', containerId: 'output', name: 'Output', order: 0,
    render: () => <OutputView />,
    titleControls: () => <ChannelPicker />,
    actions: [{ command: 'workbench.output.action.clearOutput', icon: 'clear-all', title: 'Clear Output' }],
  });
  registerCommand({
    id: 'workbench.output.action.clearOutput', title: 'Clear Output', category: 'View',
    run: () => { const name = current()?.name; if (name) { getChannel(name).clear(); } },
  });
  registerCommand({
    id: 'workbench.action.output.toggleOutput', title: 'Toggle Output', category: 'View',
    run: () => {
      const l = layout();
      if (l.panelVisible && l.panelContainer === 'output') { updateLayout({ panelVisible: false }); } else { showPanelContainer('output'); }
    },
  });
  registerKeybinding({ key: 'ctrl+shift+u', command: 'workbench.action.output.toggleOutput' });
  setShowChannelHandler(() => showPanelContainer('output'));
  getChannel(APP_CHANNEL).info('Code Designer started');
}
