// The editor area: groups side by side, each with its tab bar, breadcrumbs and the active editor, as VS Code's.
// Tabs drag within and between groups; double-click pins a preview; middle-click closes.

import { useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { getSetting } from '../../platform/configuration';
import { editorType, titleActionsFor } from '../../platform/contributions';
import { showContextMenu } from '../../platform/contextMenu';
import { keybindingFor } from '../../platform/keybindings';
import type { EditorGroup, EditorTab } from '../editors';
import * as service from '../editorService';
import { Sash } from '../Sash';
import { ViewBoundary } from '../ViewBoundary';

const DRAG_TYPE = 'application/x-cds-editor';

function Tab({ group, tab, active, groupActive }: { group: EditorGroup; tab: EditorTab; active: boolean; groupActive: boolean }) {
  const [dropSide, setDropSide] = useState<'left' | 'right' | null>(null);
  const index = group.tabs.indexOf(tab);
  return (
    <div
      role="tab" aria-selected={active} draggable title={tab.input.description ?? tab.input.title}
      className={`tab${active ? ' active' : ''}${active && groupActive ? ' focused' : ''}${tab.preview ? ' preview' : ''}${tab.dirty ? ' dirty' : ''}${dropSide ? ` drop-${dropSide}` : ''}`}
      onClick={() => service.activateEditor(group.id, tab.key)}
      onDoubleClick={() => service.pinEditor(group.id, tab.key)}
      onAuxClick={e => { if (e.button === 1) { e.preventDefault(); void service.closeEditor(group.id, tab.key); } }}
      onContextMenu={e => showContextMenu(e, [
        { label: 'Close', keybinding: keybindingFor('workbench.action.closeActiveEditor'), run: () => service.closeEditor(group.id, tab.key) },
        { label: 'Close Others', run: () => service.closeOtherEditors(group.id, tab.key) },
        { label: 'Close to the Right', run: () => service.closeEditorsToTheRight(group.id, tab.key), disabled: index === group.tabs.length - 1 },
        { label: 'Close All', run: () => service.closeGroupEditors(group.id) },
        null,
        { label: 'Keep Open', run: () => service.pinEditor(group.id, tab.key), disabled: !tab.preview },
        { label: 'Split Right', run: () => { service.activateEditor(group.id, tab.key); service.splitGroup(group.id); } },
      ])}
      onDragStart={e => {
        e.dataTransfer.setData(DRAG_TYPE, JSON.stringify({ group: group.id, key: tab.key }));
        e.dataTransfer.effectAllowed = 'move';
      }}
      onDragOver={e => {
        if (!e.dataTransfer.types.includes(DRAG_TYPE)) { return; }
        e.preventDefault();
        const r = e.currentTarget.getBoundingClientRect();
        setDropSide(e.clientX < r.left + r.width / 2 ? 'left' : 'right');
      }}
      onDragLeave={() => setDropSide(null)}
      onDrop={e => {
        const raw = e.dataTransfer.getData(DRAG_TYPE);
        const side = dropSide;
        setDropSide(null);
        if (!raw) { return; }
        e.preventDefault();
        e.stopPropagation();
        const from = JSON.parse(raw) as { group: number; key: string };
        let at = index + (side === 'right' ? 1 : 0);
        // Moving right within a group: the tab's own slot goes away first.
        if (from.group === group.id) {
          const fromIndex = group.tabs.findIndex(t => t.key === from.key);
          if (fromIndex < at) { at--; }
        }
        service.moveEditor(from.group, from.key, group.id, at);
      }}
    >
      {tab.input.icon && <Codicon name={tab.input.icon} className="tab-icon" />}
      <span className="tab-label">{tab.input.title}</span>
      <button className="tab-close" title="Close" aria-label={`Close ${tab.input.title}`}
        onClick={e => { e.stopPropagation(); void service.closeEditor(group.id, tab.key); }}>
        <Codicon name={tab.dirty ? 'circle-filled' : 'close'} />
      </button>
    </div>
  );
}

function Watermark() {
  const rows: Array<[string, string]> = [
    ['Show All Commands', 'workbench.action.showCommands'],
    ['Go to Editor', 'workbench.action.quickOpen'],
    ['Toggle Terminal', 'workbench.action.terminal.toggleTerminal'],
    ['Toggle Panel', 'workbench.action.togglePanel'],
    ['Toggle Primary Side Bar', 'workbench.action.toggleSidebarVisibility'],
  ];
  return (
    <div className="watermark">
      <img className="letterpress" src="/codedesigner-icon.png" alt="" />
      <dl>
        {rows.map(([label, id]) => {
          const key = keybindingFor(id);
          return key ? <div key={id} className="watermark-row"><dt>{label}</dt><dd>{key.split('+').map(k => <kbd key={k}>{k}</kbd>)}</dd></div> : null;
        })}
      </dl>
    </div>
  );
}

function Group({ group, active, single }: { group: EditorGroup; active: boolean; single: boolean }) {
  const tab = group.tabs.find(t => t.key === group.activeKey);
  const type = tab ? editorType(tab.input.typeId) : undefined;
  const [dropping, setDropping] = useState(false);
  const showTabs = getSetting<boolean>('workbench.editor.showTabs');
  return (
    <div className={`editor-group${active ? ' active' : ''}`} onPointerDownCapture={() => { if (!active) { service.activateGroup(group.id); } }}>
      {group.tabs.length > 0 && (
        <div className="tabs-and-actions">
          <div className="tabs" role="tablist"
            onDragOver={e => { if (e.dataTransfer.types.includes(DRAG_TYPE)) { e.preventDefault(); } }}
            onDrop={e => {
              const raw = e.dataTransfer.getData(DRAG_TYPE);
              if (!raw) { return; }
              e.preventDefault();
              const from = JSON.parse(raw) as { group: number; key: string };
              service.moveEditor(from.group, from.key, group.id);
            }}>
            {(showTabs ? group.tabs : group.tabs.filter(t => t.key === group.activeKey))
              .map(t => <Tab key={t.key} group={group} tab={t} active={t.key === group.activeKey} groupActive={active} />)}
          </div>
          <div className="editor-actions">
            {tab && titleActionsFor(tab.input).map(a => (
              <button key={a.command} className="action" title={a.title} onClick={() => void executeCommand(a.command, tab.input)}>
                <Codicon name={a.icon} />
              </button>
            ))}
            <button className="action" title={`Split Editor Right (${keybindingFor('workbench.action.splitEditor') ?? ''})`}
              onClick={() => service.splitGroup(group.id)}><Codicon name="split-horizontal" /></button>
            <button className="action" title="Close All" onClick={() => void service.closeGroupEditors(group.id)}><Codicon name="close-all" /></button>
          </div>
        </div>
      )}
      {tab?.input.description && (
        <div className="breadcrumbs">
          {tab.input.description.split(' › ').map((part, i, all) => (
            <span key={i} className="breadcrumb">
              {part}{i < all.length - 1 && <Codicon name="chevron-right" />}
            </span>
          ))}
        </div>
      )}
      <div className={`editor-container${dropping ? ' drop-target' : ''}`}
        onDragOver={e => { if (e.dataTransfer.types.includes(DRAG_TYPE)) { e.preventDefault(); setDropping(true); } }}
        onDragLeave={() => setDropping(false)}
        onDrop={e => {
          setDropping(false);
          const raw = e.dataTransfer.getData(DRAG_TYPE);
          if (!raw) { return; }
          e.preventDefault();
          const from = JSON.parse(raw) as { group: number; key: string };
          service.moveEditor(from.group, from.key, group.id);
        }}>
        {tab
          ? (type
            ? <ViewBoundary key={tab.key} name={tab.input.title}>{type.render(tab.input, group.id)}</ViewBoundary>
            : <div className="editor-placeholder">No editor is registered for “{tab.input.typeId}”.</div>)
          : (single && <Watermark />)}
      </div>
    </div>
  );
}

export function EditorArea() {
  const state = service.editors();
  const ref = useRef<HTMLDivElement>(null);
  const startSizes = useRef<number[]>([]);
  return (
    <div className="editor-area" ref={ref}>
      {state.groups.map((group, i) => (
        <div key={group.id} className="editor-group-slot" style={{ flexGrow: state.sizes[i], flexBasis: 0 }}>
          <Group group={group} active={group.id === state.activeGroupId} single={state.groups.length === 1} />
          {i < state.groups.length - 1 && (
            <Sash orientation="vertical" className="group-sash"
              onStart={() => { startSizes.current = service.editors().sizes; }}
              onDrag={delta => {
                const width = ref.current?.clientWidth ?? 1;
                const sizes = startSizes.current;
                const pair = sizes[i] + sizes[i + 1];
                service.resizeGroups(i, (sizes[i] + delta / width) / pair);
              }} />
          )}
        </div>
      ))}
    </div>
  );
}
