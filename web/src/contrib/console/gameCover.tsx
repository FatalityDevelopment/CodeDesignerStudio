// A game's box cover: from your artwork folder for its console, else PX86's game database, else its console pack's
// cover source (the last two cached by the server). Without either, or while it loads and when neither has one, a plain case with the game's initials stands in.

import { useEffect, useState } from 'react';
import { coverUrls } from '../../platform/gameInfo';

export function GameCover({ console: consoleId, serial, title, file, className }: {
  /** `file`: the game's file (its name finds it in an artwork folder named as No-Intro names games). */
  console: string; serial?: string; title?: string; file?: string; className?: string;
}) {
  const urls = coverUrls(consoleId, serial, title, file);
  const sources = urls.join('\n');
  // The source being tried: the next one when it has no picture, past the last when none has.
  const [tried, setTried] = useState(0);
  const [loaded, setLoaded] = useState(false);
  useEffect(() => { setTried(0); setLoaded(false); }, [sources]);
  const url = urls[tried];
  const initials = (title ?? serial ?? '?').split(/[\s\-:]+/).filter(w => /^[A-Za-z0-9]/.test(w)).slice(0, 2).map(w => w[0]).join('').toUpperCase();
  return (
    <div className={`game-cover${className ? ` ${className}` : ''}`} title={title ?? serial}>
      {(!url || !loaded) && <span className="game-cover-blank">{initials || '?'}</span>}
      {url && <img key={url} src={url} alt="" loading="lazy" draggable={false} style={loaded ? undefined : { opacity: 0 }}
        onLoad={() => setLoaded(true)} onError={() => { setLoaded(false); setTried(t => t + 1); }} />}
    </div>
  );
}
