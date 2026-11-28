// The Markdown preview, as VS Code's: rendered from the editor's text as you type (unsaved changes included),
// code blocks highlighted by Monaco's own colorizer, relative images and links resolved against the file, links
// to other Markdown files opening their preview. The HTML is sanitized (DOMPurify) before it is shown.

import { useEffect, useMemo, useRef, useState } from 'react';
import DOMPurify from 'dompurify';
import { Marked } from 'marked';
import { registerCommand } from '../../platform/commands';
import { getSetting } from '../../platform/configuration';
import { registerEditorTitleAction, registerEditorType } from '../../platform/contributions';
import { basename, dirname, extname, fs, resolvePath } from '../../platform/fileSystem';
import { registerKeybinding } from '../../platform/keybindings';
import type { EditorInput } from '../../workbench/editors';
import * as editors from '../../workbench/editorService';
import { openFile } from '../files/files';
import { FILE_EDITOR, fileState, loadFile, loadMonaco } from '../files/textFiles';

export const MARKDOWN_PREVIEW = 'markdown.preview';
const MARKDOWN_EXTENSIONS = new Set(['md', 'markdown', 'mdown', 'mkd', 'mdx']);

export function isMarkdown(path: string): boolean {
  return MARKDOWN_EXTENSIONS.has(extname(path));
}

function previewInput(path: string): EditorInput {
  return { typeId: MARKDOWN_PREVIEW, resource: path, title: `Preview ${basename(path)}`, icon: 'open-preview' };
}

function escapeHtml(text: string): string {
  return text.replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);
}

/** GitHub's heading anchors (what VS Code's preview uses): lower case, punctuation dropped, spaces to dashes. */
export function slugify(text: string): string {
  return text.trim().toLowerCase().replace(/<[^>]*>/g, '').replace(/[^\p{L}\p{N}\s-]/gu, '').replace(/\s/g, '-');
}

/** Markdown to (unsanitized) HTML, with heading anchors and code blocks marked for colorizing. */
export function renderMarkdown(text: string, breaks: boolean): string {
  const slugs = new Map<string, number>();
  const marked = new Marked({ gfm: true, breaks });
  marked.use({
    renderer: {
      heading({ tokens, depth }) {
        const inner = this.parser.parseInline(tokens);
        const base = slugify(inner);
        const n = slugs.get(base) ?? 0;
        slugs.set(base, n + 1);
        return `<h${depth} id="${n ? `${base}-${n}` : base}">${inner}</h${depth}>\n`;
      },
      code({ text: code, lang }) {
        const language = (lang ?? '').split(/\s/)[0];
        return `<pre class="md-code"><code data-lang="${escapeHtml(language)}">${escapeHtml(code)}</code></pre>\n`;
      },
    },
  });
  return marked.parse(text, { async: false });
}

/** Sanitized HTML with relative image sources pointed at the file system (other links are handled on click). */
export function toSafeHtml(html: string, baseFolder: string): string {
  const clean = DOMPurify.sanitize(html, { ADD_ATTR: ['data-lang'], FORBID_TAGS: ['style'] });
  const template = document.createElement('template');
  template.innerHTML = clean;
  for (const img of template.content.querySelectorAll('img')) {
    const src = img.getAttribute('src') ?? '';
    if (src && !/^(https?:|data:)/i.test(src)) { img.setAttribute('src', fs.url(resolvePath(baseFolder, decodeURI(src.split('#')[0])))); }
  }
  return template.innerHTML;
}

/** Colorizes the code blocks with Monaco's tokenizers, as VS Code's preview does with its grammars. */
export async function colorize(root: HTMLElement, cancelled: () => boolean): Promise<void> {
  const blocks = [...root.querySelectorAll<HTMLElement>('code[data-lang]')].filter(b => b.dataset.lang);
  if (!blocks.length) { return; }
  const monaco = await loadMonaco();
  const languages = monaco.languages.getLanguages();
  for (const block of blocks) {
    const wanted = block.dataset.lang!.toLowerCase();
    const language = languages.find(l => l.id === wanted || l.aliases?.some(a => a.toLowerCase() === wanted)
      || l.extensions?.some(e => e === `.${wanted}`));
    if (!language) { continue; }
    const html = await monaco.editor.colorize(block.textContent ?? '', language.id, { tabSize: 4 });
    if (cancelled()) { return; }
    block.innerHTML = html;
  }
}

function MarkdownPreview({ input }: { input: EditorInput }) {
  const path = input.resource;
  const state = fileState(path);
  const [text, setText] = useState<string | null>(null);
  const body = useRef<HTMLDivElement>(null);
  const breaks = getSetting<boolean>('markdown.preview.breaks');
  const fontSize = getSetting<number>('markdown.preview.fontSize');
  const lineHeight = getSetting<number>('markdown.preview.lineHeight');

  useEffect(() => { void loadFile(path, { asText: true }); }, [path]);

  // Follows the model, so the preview shows unsaved edits as they are typed.
  const model = state?.status === 'text' ? state.file.model : null;
  useEffect(() => {
    if (!model) { return; }
    setText(model.getValue());
    let timer: ReturnType<typeof setTimeout> | undefined;
    const sub = model.onDidChangeContent(() => {
      clearTimeout(timer);
      timer = setTimeout(() => setText(model.getValue()), 120);
    });
    return () => { sub.dispose(); clearTimeout(timer); };
  }, [model]);

  const html = useMemo(() => (text === null ? '' : toSafeHtml(renderMarkdown(text, breaks), dirname(path))), [text, breaks, path]);

  useEffect(() => {
    const el = body.current;
    if (!el) { return; }
    let cancelled = false;
    void colorize(el, () => cancelled);
    return () => { cancelled = true; };
  }, [html]);

  if (state?.status === 'error') { return <div className="editor-message">The preview could not be shown: {state.message}</div>; }

  return (
    <div className="markdown-preview" style={{ fontSize, lineHeight }}
      onClick={e => {
        const link = (e.target as HTMLElement).closest('a');
        const href = link?.getAttribute('href');
        if (!link || !href) { return; }
        e.preventDefault();
        if (href.startsWith('#')) {
          body.current?.querySelector(`#${CSS.escape(decodeURIComponent(href.slice(1)))}`)?.scrollIntoView();
        } else if (/^(https?:|mailto:)/i.test(href)) {
          window.open(href, '_blank', 'noopener,noreferrer');
        } else {
          const target = resolvePath(dirname(path), decodeURI(href.split('#')[0]));
          if (isMarkdown(target)) { editors.openEditor(previewInput(target)); } else { openFile(target, { pinned: true }); }
        }
      }}>
      <div className="markdown-body" ref={body} dangerouslySetInnerHTML={{ __html: html }} />
    </div>
  );
}

function activeMarkdownFile(arg?: unknown): string | undefined {
  const input = (arg as EditorInput | undefined) ?? editors.activeInput();
  return input && (input.typeId === FILE_EDITOR || input.typeId === MARKDOWN_PREVIEW) && isMarkdown(input.resource) ? input.resource : undefined;
}

export function activateMarkdown(): void {
  registerEditorType({ typeId: MARKDOWN_PREVIEW, render: input => <MarkdownPreview input={input} /> });
  const enabled = () => !!activeMarkdownFile();
  registerCommand({
    id: 'markdown.showPreview', title: 'Open Preview', category: 'Markdown', enabled,
    run: arg => { const p = activeMarkdownFile(arg); if (p) { editors.openEditor(previewInput(p)); } },
  });
  registerCommand({
    id: 'markdown.showPreviewToSide', title: 'Open Preview to the Side', category: 'Markdown', enabled,
    run: arg => { const p = activeMarkdownFile(arg); if (p) { editors.openEditor(previewInput(p), { group: 'side' }); } },
  });
  registerCommand({
    id: 'markdown.showSource', title: 'Show Source', category: 'Markdown', enabled,
    run: arg => { const p = activeMarkdownFile(arg); if (p) { openFile(p, { pinned: true }); } },
  });
  registerKeybinding({ key: 'ctrl+shift+v', command: 'markdown.showPreview' });
  registerEditorTitleAction({
    command: 'markdown.showPreviewToSide', icon: 'open-preview', title: 'Open Preview to the Side', order: 1,
    when: input => input.typeId === FILE_EDITOR && isMarkdown(input.resource),
  });
  registerEditorTitleAction({
    command: 'markdown.showSource', icon: 'go-to-file', title: 'Show Source', order: 1,
    when: input => input.typeId === MARKDOWN_PREVIEW,
  });
}
