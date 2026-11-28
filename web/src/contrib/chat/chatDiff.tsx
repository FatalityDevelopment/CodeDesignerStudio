// "What did Claude change in this file?": Monaco's diff editor with the file as it was before the turn on the left
// and the file as it is now on the right (its live model, so it can still be edited), as VS Code's chat edits view.

import { useEffect, useRef, useState } from 'react';
import { executeCommand, registerCommand } from '../../platform/commands';
import { registerEditorTitleAction, registerEditorType } from '../../platform/contributions';
import { basename } from '../../platform/fileSystem';
import type { EditorInput } from '../../workbench/editors';
import * as editors from '../../workbench/editorService';
import { editorOptions } from '../files/codeEditor';
import { languageFor, loadFile, loadMonaco } from '../files/textFiles';
import { keepEdits, originalContent, undoEdits } from './chatService';
import type * as Monaco from 'monaco-editor';

export const CHAT_DIFF = 'chat.diff';

interface DiffOptions { chatId: string; turn: number; path: string }

export function openChatDiff(chatId: string, turn: number, path: string): void {
  editors.openEditor({
    typeId: CHAT_DIFF, resource: `${chatId}|${turn}|${path}`, title: `${basename(path)} (Claude's changes)`, icon: 'diff',
    description: path, options: { chatId, turn, path },
  });
}

function ChatDiff({ input }: { input: EditorInput }) {
  const { chatId, turn, path } = input.options as unknown as DiffOptions;
  const host = useRef<HTMLDivElement>(null);
  const [problem, setProblem] = useState<string | null>(null);

  useEffect(() => {
    let disposed = false;
    let diff: Monaco.editor.IStandaloneDiffEditor | null = null;
    let original: Monaco.editor.ITextModel | null = null;
    void (async () => {
      try {
        const [monaco, before, state] = await Promise.all([loadMonaco(), originalContent(chatId, turn, path), loadFile(path, { asText: true })]);
        if (disposed || !host.current) { return; }
        if (state.status !== 'text') { setProblem(state.status === 'error' ? state.message : 'The file is not text.'); return; }
        original = monaco.editor.createModel(before ?? '', languageFor(monaco, path));
        diff = monaco.editor.createDiffEditor(host.current, {
          ...editorOptions(), automaticLayout: true, renderSideBySide: true, originalEditable: false, theme: 'dark-modern',
        });
        diff.setModel({ original, modified: state.file.model });
      } catch (err) {
        if (!disposed) { setProblem(err instanceof Error ? err.message : String(err)); }
      }
    })();
    return () => { disposed = true; diff?.dispose(); original?.dispose(); };
  }, [chatId, turn, path]);

  if (problem) { return <div className="editor-message">{problem}</div>; }
  return <div className="code-editor" ref={host} />;
}

function diffInput(arg: unknown): DiffOptions | undefined {
  const input = (arg as EditorInput | undefined) ?? editors.activeInput();
  return input?.typeId === CHAT_DIFF ? input.options as unknown as DiffOptions : undefined;
}

export function activateChatDiff(): void {
  registerEditorType({ typeId: CHAT_DIFF, render: input => <ChatDiff input={input} /> });
  registerCommand({
    id: 'chat.edits.keep', title: 'Keep Changes', category: 'Chat', hidden: true,
    run: arg => { const d = diffInput(arg); if (d) { keepEdits(d.turn, d.path); void executeCommand('workbench.action.closeActiveEditor'); } },
  });
  registerCommand({
    id: 'chat.edits.undo', title: 'Undo Changes', category: 'Chat', hidden: true,
    run: arg => { const d = diffInput(arg); if (d) { undoEdits(d.turn, d.path); void executeCommand('workbench.action.closeActiveEditor'); } },
  });
  registerEditorTitleAction({ command: 'chat.edits.keep', icon: 'check', title: 'Keep Changes', order: 1, when: i => i.typeId === CHAT_DIFF });
  registerEditorTitleAction({ command: 'chat.edits.undo', icon: 'discard', title: 'Undo Changes', order: 2, when: i => i.typeId === CHAT_DIFF });
}
