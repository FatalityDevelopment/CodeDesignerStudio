// A game's box cover, from its console pack's cover source (cached by the server). Without one, or while it loads
// and when the source has none, a plain case with the game's initials stands in.

import { useEffect, useState } from 'react';
import { coverUrl } from '../../platform/gameInfo';

export function GameCover({ console: consoleId, serial, title, className }: {
  console: string; serial?: string; title?: string; className?: string;
}) {
  const url = coverUrl(consoleId, serial);
  const [failed, setFailed] = useState(false);
  const [loaded, setLoaded] = useState(false);
  useEffect(() => { setFailed(false); setLoaded(false); }, [url]);
  const initials = (title ?? serial ?? '?').split(/[\s\-:]+/).filter(w => /^[A-Za-z0-9]/.test(w)).slice(0, 2).map(w => w[0]).join('').toUpperCase();
  return (
    <div className={`game-cover${className ? ` ${className}` : ''}`} title={title ?? serial}>
      {(!url || failed || !loaded) && <span className="game-cover-blank">{initials || '?'}</span>}
      {url && !failed && <img src={url} alt="" loading="lazy" draggable={false} style={loaded ? undefined : { opacity: 0 }}
        onLoad={() => setLoaded(true)} onError={() => setFailed(true)} />}
    </div>
  );
}
