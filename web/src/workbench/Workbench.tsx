// The workbench: title bar, activity bar, side bar, editor area, panel and status bar, laid out and resized as
// VS Code's. It owns no feature: everything inside the parts is contributed (see platform/contributions.ts).

import { useEffect, useRef } from 'react';
import { useSignals } from '../base/signals';
import { getSetting } from '../platform/configuration';
import { viewContainers } from '../platform/contributions';
import { closeContextMenu, contextMenu } from '../platform/contextMenu';
import { dispatchKeydown } from '../platform/keybindings';
import { clampSize, DEFAULT_LAYOUT, layout, PANEL_MIN, SIDEBAR_MIN, updateLayout } from './layout';
import { Dialog } from './Dialog';
import { FileDialog } from './FileDialog';
import { Menu } from './Menu';
import { Notifications } from './Notifications';
import { ActivityBar } from './parts/ActivityBar';
import { EditorArea } from './parts/EditorArea';
import { Panel } from './parts/Panel';
import { SideBar } from './parts/SideBar';
import { StatusBar } from './parts/StatusBar';
import { TitleBar } from './parts/TitleBar';
import { QuickInput } from './QuickInput';
import { Sash } from './Sash';
import { ViewBoundary } from './ViewBoundary';

export function Workbench() {
  useSignals();
  const l = layout();
  const main = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const start = useRef(0);
  const menu = contextMenu();

  const sideContainers = viewContainers('sidebar');
  const panelContainers = viewContainers('panel');
  const auxContainers = viewContainers('auxiliarybar');
  const auxId = auxContainers.some(c => c.id === l.auxiliaryBarContainer) ? l.auxiliaryBarContainer! : auxContainers[0]?.id;
  const showAux = l.auxiliaryBarVisible && !!auxId;
  const sideId = sideContainers.some(c => c.id === l.sideBarContainer) ? l.sideBarContainer! : sideContainers[0]?.id;
  const panelId = panelContainers.some(c => c.id === l.panelContainer) ? l.panelContainer! : panelContainers[0]?.id;
  const showSide = l.sideBarVisible && !!sideId;
  const showPanel = l.panelVisible && !!panelId;
  const maximized = showPanel && l.panelMaximized;
  const statusBar = getSetting<boolean>('workbench.statusBar.visible');
  const zoom = getSetting<number>('window.zoomLevel');

  // window.zoomLevel: each step is 20%, as in VS Code.
  useEffect(() => { document.documentElement.style.zoom = zoom ? String(1.2 ** zoom) : ''; }, [zoom]);

  // Keybindings work everywhere except where a text field needs the key itself (plain typing, not chords).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const typing = !!target?.closest('input, textarea, [contenteditable="true"], .xterm');
      if (typing && !e.ctrlKey && !e.altKey && !e.metaKey && !/^F\d+$/.test(e.key)) { return; }
      // A modal dialog has the keyboard to itself.
      if (target?.closest('[aria-modal="true"]')) { return; }
      dispatchKeydown(e);
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, []);

  return (
    <div className="workbench" onContextMenu={e => {
      // No browser menu outside text fields; parts show their own.
      if (!(e.target as HTMLElement).closest('input, textarea, .xterm')) { e.preventDefault(); }
    }}>
      <TitleBar />
      <div className="workbench-body" ref={body}>
        <ActivityBar />
        {showSide && (
          <>
            <div className="sidebar-slot" style={{ width: l.sideBarWidth }}><SideBar containerId={sideId!} /></div>
            <Sash orientation="vertical" className="sidebar-sash"
              onStart={() => { start.current = layout().sideBarWidth; }}
              onDrag={delta => updateLayout({ sideBarWidth: clampSize(start.current + delta, SIDEBAR_MIN, body.current?.clientWidth ?? 1200) })}
              onReset={() => updateLayout({ sideBarWidth: DEFAULT_LAYOUT.sideBarWidth })} />
          </>
        )}
        <div className="workbench-main" ref={main}>
          {!maximized && <div className="editor-slot"><EditorArea /></div>}
          {showPanel && (
            <>
              {!maximized && (
                <Sash orientation="horizontal" className="panel-sash"
                  onStart={() => { start.current = layout().panelHeight; }}
                  onDrag={delta => updateLayout({ panelHeight: clampSize(start.current - delta, PANEL_MIN, main.current?.clientHeight ?? 800, 70) })}
                  onReset={() => updateLayout({ panelHeight: DEFAULT_LAYOUT.panelHeight })} />
              )}
              <div className="panel-slot" style={maximized ? { flex: 1 } : { height: l.panelHeight }}>
                <Panel containerId={panelId!} />
              </div>
            </>
          )}
        </div>
        {showAux && (
          <>
            <Sash orientation="vertical" className="auxiliarybar-sash"
              onStart={() => { start.current = layout().auxiliaryBarWidth; }}
              onDrag={delta => updateLayout({ auxiliaryBarWidth: clampSize(start.current - delta, SIDEBAR_MIN, body.current?.clientWidth ?? 1200) })}
              onReset={() => updateLayout({ auxiliaryBarWidth: DEFAULT_LAYOUT.auxiliaryBarWidth })} />
            <div className="sidebar-slot" style={{ width: l.auxiliaryBarWidth }}><SideBar containerId={auxId!} position="right" /></div>
          </>
        )}
      </div>
      {statusBar && <StatusBar />}
      <ViewBoundary name="Quick input"><QuickInput /></ViewBoundary>
      <ViewBoundary name="Notifications"><Notifications /></ViewBoundary>
      {menu && <Menu entries={menu.entries} x={menu.x} y={menu.y} onClose={closeContextMenu} />}
      <FileDialog />
      <Dialog />
    </div>
  );
}
