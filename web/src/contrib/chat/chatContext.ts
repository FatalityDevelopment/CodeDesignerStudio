// What goes with a chat message besides its text, and the ways to start one from elsewhere in the workbench, as
// VS Code's chat: Add Context (workspace files, the editor's selection), "Ask Claude" from the editor's context menu
// and Ctrl+I, and "Ask Claude about Selection" in the terminal.

import { signal } from '../../base/signals';
import { executeCommand } from '../../platform/commands';
import { basename } from '../../platform/fileSystem';
import { info } from '../../platform/notifications';
import { fuzzyScore, quickInput, showInputBox, type QuickPickItem } from '../../platform/quickInput';
import { activeCode } from '../files/files';
import { workspaceFiles, workspaceFolder } from '../files/workspace';
import { attach, attachments, chatState, composeMessage, sendMessage, type Attachment } from './chatService';

/** Text waiting in the chat input (put there by actions that start a message). */
export const draft = signal<string | null>(null);

/** The active editor's selection as an attachment; undefined without one. */
export function selectionAttachment(): Attachment | undefined {
  const code = activeCode();
  const sel = code?.editor.getSelection();
  const model = code?.editor.getModel();
  if (!code || !sel || !model || sel.isEmpty()) { return undefined; }
  const path = code.file.resource;
  // A selection ending at a line's first column does not include that line.
  const endLine = sel.endColumn === 1 && sel.endLineNumber > sel.startLineNumber ? sel.endLineNumber - 1 : sel.endLineNumber;
  return {
    kind: 'selection', path, label: `${basename(path)}:${sel.startLineNumber}${endLine > sel.startLineNumber ? `-${endLine}` : ''}`, lines: [sel.startLineNumber, endLine],
    text: model.getValueInRange(sel), language: model.getLanguageId(),
  };
}

export function attachSelection(): void {
  const a = selectionAttachment();
  if (a) { attach(a); } else { info('Select some code in an editor first.'); }
}

/** Add Context > Files: the workspace's files, best matches first, as quick open lists them. */
export function pickFileToAttach(): void {
  const folder = workspaceFolder();
  if (!folder) { info('Open a folder to attach its files.'); return; }
  const sep = folder.includes('\\') ? '\\' : '/';
  const full = (rel: string) => `${folder.replace(/[\\/]+$/, '')}${sep}${rel.split('/').join(sep)}`;
  quickInput()?.resolve?.(undefined);
  quickInput.set({
    mode: 'pick', value: '', placeholder: 'Search for files to attach',
    provide: async query => {
      const files = await workspaceFiles();
      const ranked = query.trim()
        ? files.map(rel => ({ rel, score: fuzzyScore(rel, query) })).filter(m => m.score !== null).sort((a, b) => b.score! - a.score!).map(m => m.rel)
        : files;
      return ranked.slice(0, 100).map((rel): QuickPickItem => ({
        label: basename(rel), description: rel.includes('/') ? rel.slice(0, rel.lastIndexOf('/')) : '', icon: 'file', data: full(rel),
      }));
    },
    resolve: picked => {
      const path = picked?.data as string | undefined;
      if (path) { attach({ kind: 'file', path, label: basename(path) }); }
      focusChatInput();
    },
  });
}

export function focusChatInput(): void {
  setTimeout(() => document.querySelector<HTMLTextAreaElement>('.chat-input')?.focus(), 0);
}

/** Opens the chat (without toggling it closed) and puts `text` in its input. */
function showChat(text?: string): void {
  void executeCommand('workbench.action.chat.show');
  if (text !== undefined) { draft.set(text); }
  focusChatInput();
}

/**
 * Sends `prompt` with the editor's selection attached (or the whole file when nothing is selected), as VS Code's
 * editor chat actions do. Sending waits for a busy chat: the prompt goes into the input instead.
 */
export function askAboutCode(prompt: string): void {
  const code = activeCode();
  if (!code) { info('Open a file first.'); return; }
  const context: Attachment = selectionAttachment() ?? { kind: 'file', path: code.file.resource, label: basename(code.file.resource) };
  if (chatState()?.busy) { attach(context); showChat(prompt); return; }
  void executeCommand('workbench.action.chat.show');
  const message = composeMessage(prompt, [...attachments(), context]);
  if (sendMessage(message)) { attachments.set([]); } else { attach(context); draft.set(prompt); }
}

/** Ctrl+I in an editor: a question about the selection, typed in a box at the top. */
export async function inlineAsk(): Promise<void> {
  const code = activeCode();
  if (!code) { showChat(); return; }
  const sel = selectionAttachment();
  const question = await showInputBox({
    title: sel ? `Ask Claude about ${sel.label}` : `Ask Claude about ${basename(code.file.resource)}`,
    placeholder: 'What should Claude do? (e.g. "make this faster", "why does this crash?")',
  });
  if (question?.trim()) { askAboutCode(question.trim()); }
}

/** The terminal's selection, sent as a block for Claude to explain. */
export function askAboutTerminalText(text: string): void {
  const trimmed = text.trim();
  if (!trimmed) { info('Select some terminal output first.'); return; }
  const fence = trimmed.includes('```') ? '````' : '```';
  showChat(`Explain this terminal output${/error|fail|exception/i.test(trimmed) ? ' and how to fix it' : ''}:\n${fence}\n${trimmed}\n${fence}\n`);
}

/** The editor actions, as VS Code's "Copilot" submenu: each sends a prompt with the code. */
export const CODE_ACTIONS: Array<{ id: string; title: string; prompt: string }> = [
  { id: 'chat.code.explain', title: 'Explain', prompt: 'Explain what this code does.' },
  { id: 'chat.code.fix', title: 'Fix', prompt: 'Find and fix the bugs in this code.' },
  { id: 'chat.code.tests', title: 'Write Tests', prompt: 'Write tests for this code, following the project\'s existing tests.' },
  { id: 'chat.code.docs', title: 'Add Documentation', prompt: 'Add documentation comments to this code, in the project\'s style.' },
  { id: 'chat.code.review', title: 'Review', prompt: 'Review this code for bugs, unclear parts and missing edge cases. Do not change anything yet.' },
];
