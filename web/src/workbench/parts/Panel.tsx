// The panel under the editors: a tab per panel container (Output, Terminal, ...), the active one's actions, and
// maximize / close, as VS Code's.

import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { viewContainers, viewsIn } from '../../platform/contributions';
import { keybindingFor } from '../../platform/keybindings';
import { layout, showPanelContainer, updateLayout } from '../layout';
import { ViewBoundary } from '../ViewBoundary';

export function Panel({ containerId }: { containerId: string }) {
  const l = layout();
  const containers = viewContainers('panel');
  const views = viewsIn(containerId);
  return (
    <section className="panel" aria-label="Panel">
      <div className="panel-title">
        <div className="panel-tabs" role="tablist">
          {containers.map(c => {
            const key = keybindingFor(`workbench.view.${c.id}`);
            return (
              <button key={c.id} role="tab" aria-selected={c.id === containerId} title={key ? `${c.title} (${key})` : c.title}
                className={`panel-tab${c.id === containerId ? ' checked' : ''}`} onClick={() => showPanelContainer(c.id)}>
                {c.title.toUpperCase()}
              </button>
            );
          })}
        </div>
        <div className="panel-actions">
          {views.map(v => v.titleControls && <div key={v.id} className="panel-title-controls">{v.titleControls()}</div>)}
          {views.flatMap(v => v.actions ?? []).map(a => (
            <button key={a.command} className="action" title={a.title} onClick={() => void executeCommand(a.command)}>
              <Codicon name={a.icon} />
            </button>
          ))}
          <span className="panel-actions-separator" />
          <button className="action" title={l.panelMaximized ? 'Restore Panel Size' : 'Maximize Panel Size'}
            onClick={() => updateLayout({ panelMaximized: !l.panelMaximized })}>
            <Codicon name={l.panelMaximized ? 'chevron-down' : 'chevron-up'} />
          </button>
          <button className="action" title={`Hide Panel (${keybindingFor('workbench.action.togglePanel') ?? ''})`}
            onClick={() => updateLayout({ panelVisible: false, panelMaximized: false })}>
            <Codicon name="close" />
          </button>
        </div>
      </div>
      <div className="panel-body">
        {views.map(v => <div key={v.id} className="panel-view"><ViewBoundary name={v.name}>{v.render()}</ViewBoundary></div>)}
      </div>
    </section>
  );
}
