// Notification toasts (bottom right) and the notification centre the status-bar bell opens.

import { Codicon } from '../base/Codicon';
import {
  centerOpen, clearAll, dismiss, doNotDisturb, notifications, toggleCenter, type Notification,
} from '../platform/notifications';

const ICONS = { info: 'info', warning: 'warning', error: 'error' } as const;

function Item({ n, onClose }: { n: Notification; onClose: () => void }) {
  return (
    <div className={`notification ${n.severity}`} role={n.severity === 'error' ? 'alert' : 'status'}>
      <Codicon name={ICONS[n.severity]} className="notification-icon" />
      <div className="notification-body">
        <div className="notification-message">{n.message}</div>
        {(n.source || n.actions?.length) && (
          <div className="notification-footer">
            {n.source && <span className="notification-source">Source: {n.source}</span>}
            <span className="notification-buttons">
              {n.actions?.map(a => (
                <button key={a.label} className="button" onClick={() => { dismiss(n.id); a.run(); }}>{a.label}</button>
              ))}
            </span>
          </div>
        )}
      </div>
      <button className="action" title="Clear Notification" onClick={onClose}><Codicon name="close" /></button>
    </div>
  );
}

export function Notifications() {
  const all = notifications();
  if (centerOpen()) {
    return (
      <div className="notification-center" role="region" aria-label="Notifications">
        <div className="notification-center-header">
          <span>{all.length ? 'NOTIFICATIONS' : 'NO NEW NOTIFICATIONS'}</span>
          <span className="notification-center-actions">
            <button className="action" title={doNotDisturb() ? 'Disable Do Not Disturb Mode' : 'Enable Do Not Disturb Mode'}
              onClick={() => doNotDisturb.set(!doNotDisturb())}>
              <Codicon name={doNotDisturb() ? 'bell-slash' : 'bell'} />
            </button>
            <button className="action" title="Clear All Notifications" onClick={clearAll}><Codicon name="clear-all" /></button>
            <button className="action" title="Hide Notifications" onClick={toggleCenter}><Codicon name="chevron-down" /></button>
          </span>
        </div>
        <div className="notification-center-list">
          {all.map(n => <Item key={n.id} n={n} onClose={() => dismiss(n.id)} />)}
        </div>
      </div>
    );
  }
  const toasts = all.filter(n => n.toast).slice(-3);
  return (
    <div className="notification-toasts">
      {toasts.map(n => <Item key={n.id} n={n} onClose={() => dismiss(n.id)} />)}
    </div>
  );
}
