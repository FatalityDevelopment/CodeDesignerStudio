// The primary side bar: the active container's title and its views as collapsible panes, as VS Code's.

import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { viewContainer, viewsIn, type View } from '../../platform/contributions';
import { isViewCollapsed, setViewCollapsed } from '../layout';
import { ViewBoundary } from '../ViewBoundary';

export function ViewPane({ view, single }: { view: View; single: boolean }) {
  const collapsed = !single && isViewCollapsed(view.id, view.collapsed);
  const toggle = () => setViewCollapsed(view.id, !collapsed);
  return (
    <section className={`pane${collapsed ? ' collapsed' : ''}`} aria-label={view.name}>
      {!single && (
        <div className="pane-header" role="button" tabIndex={0} aria-expanded={!collapsed} onClick={toggle}
          onKeyDown={e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); toggle(); } }}>
          <Codicon name={collapsed ? 'chevron-right' : 'chevron-down'} />
          <h3 className="pane-title">{view.name}</h3>
          {!collapsed && view.actions && (
            <div className="pane-actions" onClick={e => e.stopPropagation()}>
              {view.actions.map(a => (
                <button key={a.command} className="action" title={a.title} onClick={() => void executeCommand(a.command)}>
                  <Codicon name={a.icon} />
                </button>
              ))}
            </div>
          )}
        </div>
      )}
      {!collapsed && <div className="pane-body"><ViewBoundary name={view.name}>{view.render()}</ViewBoundary></div>}
    </section>
  );
}

export function SideBar({ containerId, position = 'left' }: { containerId: string; position?: 'left' | 'right' }) {
  const container = viewContainer(containerId);
  const views = viewsIn(containerId);
  if (!container) { return null; }
  const single = views.length === 1;
  return (
    <aside className={`sidebar ${position}`} aria-label={container.title}>
      <div className="sidebar-title">
        <h2>{single && views[0].name !== container.title ? `${container.title}: ${views[0].name}` : container.title}</h2>
        {single && views[0].actions && (
          <div className="pane-actions">
            {views[0].actions.map(a => (
              <button key={a.command} className="action" title={a.title} onClick={() => void executeCommand(a.command)}>
                <Codicon name={a.icon} />
              </button>
            ))}
          </div>
        )}
      </div>
      <div className="sidebar-content">
        {views.map(v => <ViewPane key={v.id} view={v} single={single} />)}
      </div>
    </aside>
  );
}
