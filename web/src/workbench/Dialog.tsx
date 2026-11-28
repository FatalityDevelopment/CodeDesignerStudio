// The modal message box (platform/dialogs.ts): icon, message, detail and buttons, over a dimmed workbench.

import { useEffect, useRef } from 'react';
import { Codicon } from '../base/Codicon';
import { dialog } from '../platform/dialogs';

const ICONS = { info: 'info', warning: 'warning', error: 'error', question: 'question' } as const;

export function Dialog() {
  const request = dialog();
  const first = useRef<HTMLButtonElement>(null);
  useEffect(() => { first.current?.focus(); }, [request]);
  if (!request) { return null; }
  const type = request.type ?? 'info';
  return (
    <div className="dialog-modal-block" onKeyDown={e => {
      if (e.key === 'Escape') { e.preventDefault(); request.resolve(request.cancelId); }
      e.stopPropagation();
    }}>
      <div className="dialog-box" role="dialog" aria-modal="true" aria-label={request.message}>
        <div className="dialog-toolbar">
          <button className="action" title="Close Dialog" onClick={() => request.resolve(request.cancelId)}><Codicon name="close" /></button>
        </div>
        <div className="dialog-message-row">
          <Codicon name={ICONS[type]} className={`dialog-icon ${type}`} />
          <div className="dialog-message-container">
            <div className="dialog-message">{request.message}</div>
            {request.detail && <div className="dialog-detail">{request.detail}</div>}
          </div>
        </div>
        <div className="dialog-buttons">
          {request.buttons.map((label, i) => (
            <button key={label} ref={i === 0 ? first : undefined} className={`button${i === 0 ? '' : ' secondary'}`}
              onClick={() => request.resolve(i)}>{label}</button>
          ))}
        </div>
      </div>
    </div>
  );
}
