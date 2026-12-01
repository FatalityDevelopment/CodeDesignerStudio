// A long list (thousands of games) that draws only the rows in view, each `rowHeight` pixels tall, and keeps the
// selected row in view.

import { useEffect, useRef, useState, type ReactNode } from 'react';

/** A long list drawing only the rows in view. */
export function VirtualList<T>({ items, render, selectedIndex, rowHeight: ROW, className }: {
  items: T[]; render: (item: T, index: number) => ReactNode; selectedIndex: number; rowHeight: number; className?: string;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(0);
  const [height, setHeight] = useState(600);
  useEffect(() => {
    const el = box.current;
    if (!el) { return; }
    const observer = new ResizeObserver(() => setHeight(el.clientHeight));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    const el = box.current;
    if (!el || selectedIndex < 0) { return; }
    const y = selectedIndex * ROW;
    if (y < el.scrollTop) { el.scrollTop = y; } else if (y + ROW > el.scrollTop + el.clientHeight) { el.scrollTop = y + ROW - el.clientHeight; }
  }, [selectedIndex, ROW]);
  const first = Math.max(0, Math.floor(top / ROW) - 4);
  const last = Math.min(items.length, Math.ceil((top + height) / ROW) + 4);
  return (
    <div ref={box} className={className} role="listbox" style={{ overflow: 'auto' }} onScroll={e => setTop(e.currentTarget.scrollTop)}>
      <div style={{ height: items.length * ROW, position: 'relative' }}>
        {items.slice(first, last).map((item, k) => (
          <div key={first + k} style={{ position: 'absolute', top: (first + k) * ROW, left: 0, right: 0, height: ROW }}>{render(item, first + k)}</div>
        ))}
      </div>
    </div>
  );
}
