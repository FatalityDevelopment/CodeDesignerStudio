// The canvas a save or partition icon is drawn in, shared by the memory card and hard disk editors: every icon on
// the page goes through one WebGL stage (iconRenderer.ts).

import type { PackApi } from '../../../web/src/contrib/packs/packService';
import { IconStage, type IconView } from './iconRenderer';

let stage: IconStage | null | undefined;

/** The page's stage; null when WebGL 2 is not available. */
function stageOf(): IconStage | null {
  if (stage === undefined) {
    try { stage = new IconStage(); } catch { stage = null; }
  }
  return stage;
}

/** A component drawing `view` into a canvas of class `className`; a codicon when there is nothing to draw. */
export function iconCanvas(api: PackApi) {
  const { React, h } = api;
  return function Icon({ view, className, fallback = 'save' }: { view: IconView; className: string; fallback?: string }) {
    const ref = React.useRef<HTMLCanvasElement>(null);
    const s = view.model || view.background ? stageOf() : null;
    React.useEffect(() => (ref.current && s ? s.show(ref.current, view) : undefined), [s, view.model, view.sys, view.background]);
    if (!s) { return h('div', { className: `${className} ps2mc-noicon` }, h('span', { className: `codicon codicon-${fallback}` })); }
    return h('canvas', { ref, className });
  };
}
