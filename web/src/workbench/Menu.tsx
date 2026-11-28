// A drop-down menu (title bar menus, context menus, the Manage menu), keyboard-driven as VS Code's: arrows move,
// Enter runs, Escape closes. Menus close when the pointer goes down anywhere outside them.

import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Codicon } from '../base/Codicon';
import type { MenuEntries, MenuEntry } from '../platform/contextMenu';

interface MenuProps {
  entries: MenuEntries;
  x: number;
  y: number;
  onClose: () => void;
  /** Left/Right arrows (the title bar moves to the neighbouring menu). */
  onNavigate?: (direction: -1 | 1) => void;
  label?: string;
}

export function Menu({ entries, x, y, onClose, onNavigate, label }: MenuProps) {
  const ref = useRef<HTMLDivElement>(null);
  const [active, setActive] = useState(-1);
  const [position, setPosition] = useState({ left: x, top: y });
  const runnable = entries.map((e, i) => (e && !e.disabled ? i : -1)).filter(i => i >= 0);

  // Keep the menu inside the window.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) { return; }
    const r = el.getBoundingClientRect();
    setPosition({
      left: Math.max(0, Math.min(x, window.innerWidth - r.width - 4)),
      top: Math.max(0, Math.min(y, window.innerHeight - r.height - 4)),
    });
    el.focus();
  }, [x, y]);

  useEffect(() => {
    const down = (e: PointerEvent) => { if (!ref.current?.contains(e.target as Node)) { onClose(); } };
    const blur = () => onClose();
    window.addEventListener('pointerdown', down, true);
    window.addEventListener('blur', blur);
    return () => { window.removeEventListener('pointerdown', down, true); window.removeEventListener('blur', blur); };
  }, [onClose]);

  const run = (entry: MenuEntry | null) => {
    if (!entry || entry.disabled) { return; }
    onClose();
    entry.run?.();
  };

  const move = (delta: number) => {
    if (!runnable.length) { return; }
    const at = runnable.indexOf(active);
    setActive(runnable[(at + delta + runnable.length) % runnable.length] ?? runnable[0]);
  };

  return (
    <div ref={ref} className="menu" role="menu" aria-label={label} tabIndex={-1} style={position}
      onKeyDown={e => {
        if (e.key === 'ArrowDown') { e.preventDefault(); move(active < 0 ? 0 : 1); }
        else if (e.key === 'ArrowUp') { e.preventDefault(); move(-1); }
        else if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); run(entries[active] ?? null); }
        else if (e.key === 'Escape') { e.preventDefault(); onClose(); }
        else if (e.key === 'ArrowLeft' && onNavigate) { e.preventDefault(); onNavigate(-1); }
        else if (e.key === 'ArrowRight' && onNavigate) { e.preventDefault(); onNavigate(1); }
        e.stopPropagation();
      }}
      onContextMenu={e => e.preventDefault()}>
      {entries.map((entry, i) => entry === null
        ? <div key={`sep${i}`} className="menu-separator" role="separator" />
        : (
          <div key={`${entry.label}${i}`} role="menuitem" aria-disabled={entry.disabled || undefined}
            className={`menu-item${i === active ? ' active' : ''}${entry.disabled ? ' disabled' : ''}`}
            onPointerEnter={() => setActive(entry.disabled ? -1 : i)} onPointerLeave={() => setActive(-1)}
            onClick={() => run(entry)}>
            <span className="menu-check">{entry.checked && <Codicon name="check" />}</span>
            <span className="menu-label">{entry.label}</span>
            {entry.keybinding && <span className="menu-keybinding">{entry.keybinding}</span>}
          </div>
        ))}
    </div>
  );
}
