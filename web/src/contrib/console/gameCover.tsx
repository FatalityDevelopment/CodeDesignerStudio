// A game's box cover: from your artwork folder for its console, else PX86's game database, else its console pack's
// cover source (the last two cached by the server). Without any, or while it loads and when none has one, a plain
// case with the game's initials stands in. The box is as wide as its size says and takes the picture's own shape (a
// PS2 case is tall, a DS box nearly square), so the whole picture shows.

import { useEffect, useState } from 'react';
import { coverUrls } from '../../platform/gameInfo';

/** A PS2 case, width over height: the shape of the box before a picture loads, and of the initials' case. */
export const CASE_ASPECT = 0.71;

/**
 * The box's shape (width over height) for a picture of `width` × `height`: the picture's own, kept between a very
 * tall case and a wide one so a stray banner or strip does not make the box a sliver.
 */
export function coverAspect(width: number, height: number): number {
  if (!(width > 0) || !(height > 0)) { return CASE_ASPECT; }
  return Math.min(1.6, Math.max(0.5, width / height));
}

export function GameCover({ console: consoleId, serial, title, file, className }: {
  /** `file`: the game's file (its name finds it in an artwork folder named as No-Intro names games). */
  console: string; serial?: string; title?: string; file?: string; className?: string;
}) {
  const urls = coverUrls(consoleId, serial, title, file);
  const sources = urls.join('\n');
  // The source being tried: the next one when it has no picture, past the last when none has.
  const [tried, setTried] = useState(0);
  // The loaded picture's shape; undefined while none has loaded.
  const [aspect, setAspect] = useState<number | undefined>();
  useEffect(() => { setTried(0); setAspect(undefined); }, [sources]);
  const url = urls[tried];
  const loaded = aspect !== undefined;
  const initials = (title ?? serial ?? '?').split(/[\s\-:]+/).filter(w => /^[A-Za-z0-9]/.test(w)).slice(0, 2).map(w => w[0]).join('').toUpperCase();
  return (
    <div className={`game-cover${className ? ` ${className}` : ''}`} title={title ?? serial} style={{ aspectRatio: String(aspect ?? CASE_ASPECT) }}>
      {(!url || !loaded) && <span className="game-cover-blank">{initials || '?'}</span>}
      {url && <img key={url} src={url} alt="" loading="lazy" draggable={false} style={loaded ? undefined : { opacity: 0 }}
        onLoad={e => setAspect(coverAspect(e.currentTarget.naturalWidth, e.currentTarget.naturalHeight))}
        onError={() => { setAspect(undefined); setTried(t => t + 1); }} />}
    </div>
  );
}
