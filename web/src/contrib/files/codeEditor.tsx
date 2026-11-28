// A Monaco code editor showing a file's model, with options from the settings, its view state (cursor, scroll,
// folding) kept per group, and the cursor reported for the status bar.

import { useEffect, useRef } from 'react';
import { effect, signal } from '../../base/signals';
import { getSetting } from '../../platform/configuration';
import { loadMonaco, saveOnFocusChange, type MonacoApi, type TextFile } from './textFiles';
import type * as Monaco from 'monaco-editor';

/** The code editors on screen, by `${groupId}:${resource}`. */
const instances = new Map<string, Monaco.editor.ICodeEditor>();
const viewStates = new Map<string, Monaco.editor.ICodeEditorViewState>();
/** Bumped on cursor and model-option changes, so status-bar items re-read. */
export const cursorVersion = signal(0);
/** Bumped when instances come and go. */
export const instancesVersion = signal(0);

export function codeEditorFor(groupId: number, resource: string): Monaco.editor.ICodeEditor | undefined {
  instancesVersion();
  return instances.get(`${groupId}:${resource}`);
}

/** Monaco's options from the settings (VS Code's editor.* keys map onto them almost one to one). */
export function editorOptions(): Monaco.editor.IEditorOptions {
  const fontSize = getSetting<number>('editor.fontSize');
  return {
    fontSize,
    fontFamily: getSetting<string>('editor.fontFamily'),
    fontLigatures: getSetting<boolean>('editor.fontLigatures'),
    lineHeight: getSetting<number>('editor.lineHeight') || 0,
    wordWrap: getSetting<'off' | 'on' | 'wordWrapColumn' | 'bounded'>('editor.wordWrap'),
    wordWrapColumn: getSetting<number>('editor.wordWrapColumn'),
    lineNumbers: getSetting<'off' | 'on' | 'relative' | 'interval'>('editor.lineNumbers'),
    minimap: { enabled: getSetting<boolean>('editor.minimap.enabled') },
    renderWhitespace: getSetting<'none' | 'boundary' | 'selection' | 'trailing' | 'all'>('editor.renderWhitespace'),
    rulers: getSetting<number[]>('editor.rulers'),
    cursorStyle: getSetting<'line' | 'block' | 'underline' | 'line-thin' | 'block-outline' | 'underline-thin'>('editor.cursorStyle'),
    cursorBlinking: getSetting<'blink' | 'smooth' | 'phase' | 'expand' | 'solid'>('editor.cursorBlinking'),
    renderLineHighlight: getSetting<'none' | 'gutter' | 'line' | 'all'>('editor.renderLineHighlight'),
    smoothScrolling: getSetting<boolean>('editor.smoothScrolling'),
    mouseWheelZoom: getSetting<boolean>('editor.mouseWheelZoom'),
    stickyScroll: { enabled: getSetting<boolean>('editor.stickyScroll.enabled') },
    bracketPairColorization: { enabled: getSetting<boolean>('editor.bracketPairColorization.enabled') },
    guides: { bracketPairs: getSetting<boolean>('editor.guides.bracketPairs') },
    folding: getSetting<boolean>('editor.folding'),
    scrollBeyondLastLine: getSetting<boolean>('editor.scrollBeyondLastLine'),
    autoClosingBrackets: getSetting<'always' | 'languageDefined' | 'beforeWhitespace' | 'never'>('editor.autoClosingBrackets'),
    quickSuggestions: getSetting<boolean>('editor.quickSuggestions'),
    links: getSetting<boolean>('editor.links'),
    matchBrackets: getSetting<'always' | 'near' | 'never'>('editor.matchBrackets'),
  };
}

interface Props {
  file: TextFile;
  groupId: number;
}

export function CodeEditor({ file, groupId }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const key = `${groupId}:${file.resource}`;

  useEffect(() => {
    let disposed = false;
    let editor: Monaco.editor.IStandaloneCodeEditor | null = null;
    let settings: { destroy(): void } | null = null;
    void loadMonaco().then((monaco: MonacoApi) => {
      if (disposed || !host.current) { return; }
      editor = monaco.editor.create(host.current, {
        model: file.model,
        theme: 'dark-modern',
        automaticLayout: true,
        fixedOverflowWidgets: true,
        ...editorOptions(),
      });
      const saved = viewStates.get(key);
      if (saved) { editor.restoreViewState(saved); }
      instances.set(key, editor);
      instancesVersion.update(v => v + 1);
      const bump = () => cursorVersion.update(v => v + 1);
      editor.onDidChangeCursorSelection(bump);
      editor.onDidChangeModelOptions(bump);
      editor.onDidChangeModelLanguage(bump);
      editor.onDidFocusEditorText(bump);
      editor.onDidBlurEditorWidget(() => saveOnFocusChange(file.resource));
      settings = effect(() => { editor?.updateOptions(editorOptions()); });
      // A newly opened editor takes the focus, as in VS Code.
      editor.focus();
      bump();
    });
    return () => {
      disposed = true;
      settings?.destroy();
      if (editor) {
        const state = editor.saveViewState();
        if (state) { viewStates.set(key, state); }
        instances.delete(key);
        instancesVersion.update(v => v + 1);
        editor.dispose();
      }
    };
  }, [file, key]);

  return <div className="code-editor" ref={host} />;
}
