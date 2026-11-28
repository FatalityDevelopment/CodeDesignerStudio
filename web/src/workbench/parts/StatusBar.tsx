// The status bar: registered items on either side, and the notifications bell at the far right.

import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { statusBarItems, type StatusItem } from '../../platform/contributions';
import { centerOpen, doNotDisturb, notifications, toggleCenter } from '../../platform/notifications';

function Item({ item }: { item: StatusItem }) {
  const icon = item.icon?.();
  const content = <>{icon && <Codicon name={icon} />}{item.text() && <span>{item.text()}</span>}</>;
  const className = `statusbar-item${item.prominent ? ' prominent' : ''}${item.command ? ' clickable' : ''}`;
  return item.command
    ? <button className={className} title={item.tooltip?.()} onClick={() => void executeCommand(item.command!)}>{content}</button>
    : <span className={className} title={item.tooltip?.()}>{content}</span>;
}

export function StatusBar() {
  const count = notifications().length;
  const bell = doNotDisturb() ? 'bell-slash' : count ? 'bell-dot' : 'bell';
  return (
    <footer className="statusbar" aria-label="Status Bar">
      <div className="statusbar-left">{statusBarItems('left').map(i => <Item key={i.id} item={i} />)}</div>
      <div className="statusbar-right">
        {statusBarItems('right').map(i => <Item key={i.id} item={i} />)}
        <button className={`statusbar-item clickable${centerOpen() ? ' checked' : ''}`}
          title={count ? `${count} New Notification${count > 1 ? 's' : ''}` : 'No Notifications'} onClick={toggleCenter}>
          <Codicon name={bell} />
        </button>
      </div>
    </footer>
  );
}
