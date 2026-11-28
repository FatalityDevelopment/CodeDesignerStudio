// A sash: the thin draggable edge between two parts (side bar and editor, editor and panel, two editor groups).
// It reports the pointer's movement since the drag started; the owner turns that into a size.

import { useRef } from 'react';

interface SashProps {
  orientation: 'vertical' | 'horizontal';
  onStart?: () => void;
  /** Pixels moved since the drag started (x for vertical sashes, y for horizontal ones). */
  onDrag: (delta: number) => void;
  onEnd?: () => void;
  /** Double-click (VS Code resets the size). */
  onReset?: () => void;
  className?: string;
}

export function Sash({ orientation, onStart, onDrag, onEnd, onReset, className }: SashProps) {
  const start = useRef(0);
  return (
    <div
      className={`sash sash-${orientation}${className ? ` ${className}` : ''}`}
      role="separator"
      aria-orientation={orientation}
      onDoubleClick={onReset}
      onPointerDown={e => {
        if (e.button !== 0) { return; }
        e.preventDefault();
        const el = e.currentTarget;
        el.setPointerCapture(e.pointerId);
        el.classList.add('active');
        document.body.classList.add(`sash-dragging-${orientation}`);
        start.current = orientation === 'vertical' ? e.clientX : e.clientY;
        onStart?.();
      }}
      onPointerMove={e => {
        if (!e.currentTarget.hasPointerCapture(e.pointerId)) { return; }
        onDrag((orientation === 'vertical' ? e.clientX : e.clientY) - start.current);
      }}
      onPointerUp={e => {
        if (!e.currentTarget.hasPointerCapture(e.pointerId)) { return; }
        e.currentTarget.releasePointerCapture(e.pointerId);
        e.currentTarget.classList.remove('active');
        document.body.classList.remove(`sash-dragging-${orientation}`);
        onEnd?.();
      }}
    />
  );
}
