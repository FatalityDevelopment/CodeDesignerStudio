// Monaco, VS Code's editor, loaded on demand (it is most of the bundle): its web workers, a theme matching the
// workbench's Dark Modern colours, and JSON checking of settings.json against the registered settings.

import * as monaco from 'monaco-editor';
import EditorWorker from 'monaco-editor/esm/vs/editor/editor.worker?worker';
import JsonWorker from 'monaco-editor/esm/vs/language/json/json.worker?worker';
import CssWorker from 'monaco-editor/esm/vs/language/css/css.worker?worker';
import HtmlWorker from 'monaco-editor/esm/vs/language/html/html.worker?worker';
import TsWorker from 'monaco-editor/esm/vs/language/typescript/ts.worker?worker';

self.MonacoEnvironment = {
  getWorker(_id: string, label: string) {
    switch (label) {
      case 'json': return new JsonWorker();
      case 'css': case 'scss': case 'less': return new CssWorker();
      case 'html': case 'handlebars': case 'razor': return new HtmlWorker();
      case 'typescript': case 'javascript': return new TsWorker();
      default: return new EditorWorker();
    }
  },
};

/** VS Code's Dark Modern editor colours over Monaco's Dark+ token colours. */
monaco.editor.defineTheme('dark-modern', {
  base: 'vs-dark',
  inherit: true,
  rules: [],
  colors: {
    'editor.background': '#1f1f1f',
    'editor.foreground': '#cccccc',
    'editorLineNumber.foreground': '#6e7681',
    'editorLineNumber.activeForeground': '#cccccc',
    'editorCursor.foreground': '#aeafad',
    'editor.selectionBackground': '#264f78',
    'editor.inactiveSelectionBackground': '#3a3d41',
    'editor.lineHighlightBorder': '#282828',
    'editorIndentGuide.background1': '#404040',
    'editorIndentGuide.activeBackground1': '#707070',
    'editorWidget.background': '#202020',
    'editorWidget.border': '#313131',
    'editorSuggestWidget.background': '#202020',
    'editorStickyScroll.background': '#1f1f1f',
    'editorGutter.background': '#1f1f1f',
    'scrollbarSlider.background': '#79797966',
    'scrollbarSlider.hoverBackground': '#646464b3',
    'input.background': '#313131',
    'focusBorder': '#0078d4',
  },
});
monaco.editor.setTheme('dark-modern');

/** Checks settings.json against the registered settings, with comments and trailing commas allowed. */
export function setSettingsSchema(settingsPath: string, schema: object): void {
  monaco.json.jsonDefaults.setDiagnosticsOptions({
    validate: true,
    allowComments: true,
    trailingCommas: 'ignore',
    // The JSON service matches globs against the unencoded URI (file:///c:/Users/...), so the pattern is the path
    // in that form, without the scheme.
    schemas: [{
      uri: 'cds://schemas/settings',
      fileMatch: [monaco.Uri.file(settingsPath).toString(true).replace(/^file:\/\/\//, '')],
      schema,
    }],
  });
}

export { monaco };
