// The editor for files: Monaco for text, a preview for images, a hex view for binary files.

import { useEffect, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { extname, fs } from '../../platform/fileSystem';
import type { EditorInput } from '../../workbench/editors';
import { CodeEditor } from './codeEditor';
import { HexView } from './hexView';
import { collectUnused, fileState, IMAGE_EXTENSIONS, loadFile } from './textFiles';

function ImagePreview({ path }: { path: string }) {
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  const [failed, setFailed] = useState(false);
  const [file, setFile] = useState<{ size: number; mtime: number } | null>(null);
  useEffect(() => { void fs.stat(path).then(s => setFile(s), () => setFailed(true)); }, [path]);
  if (failed) { return <div className="editor-message">The image could not be shown.</div>; }
  if (!file) { return <div className="editor-loading" />; }
  const bytes = file.size;
  return (
    <div className="image-preview">
      <div className="image-preview-canvas">
        {/* The modification time makes a changed image load again rather than from the cache. */}
        <img src={`${fs.url(path)}&t=${file.mtime}`} alt="" onLoad={e => setSize({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
          onError={() => setFailed(true)} />
      </div>
      <div className="image-preview-info">
        {size && `${size.w} × ${size.h} · `}{bytes < 1024 ? `${bytes} B` : `${(bytes / 1024).toFixed(1)} KB`}
      </div>
    </div>
  );
}

export function FileEditor({ input, groupId }: { input: EditorInput; groupId: number }) {
  const resource = input.resource;
  const image = IMAGE_EXTENSIONS.has(extname(resource));
  const state = image ? undefined : fileState(resource);

  useEffect(() => {
    if (!image) { void loadFile(resource); }
    // Models no editor shows any more are freed when an editor goes away.
    return () => { setTimeout(collectUnused, 0); };
  }, [resource, image]);

  if (image) { return <ImagePreview path={resource} />; }
  if (!state || state.status === 'loading') { return <div className="editor-loading" />; }
  if (state.status === 'error') {
    return (
      <div className="editor-message">
        <p>The editor could not be opened: {state.message}</p>
        <button className="button secondary" onClick={() => void loadFile(resource)}>Try Again</button>
      </div>
    );
  }
  if (state.status === 'binary') {
    return (
      <div className="binary-editor">
        <div className="editor-notice">
          <Codicon name="file-binary" />
          <span>This file is binary, so its bytes are shown.</span>
          <button className="link-button" onClick={() => void loadFile(resource, { asText: true })}>Open as Text</button>
        </div>
        <HexView bytes={state.bytes} />
      </div>
    );
  }
  return <CodeEditor key={state.file.model.id} file={state.file} groupId={groupId} />;
}
