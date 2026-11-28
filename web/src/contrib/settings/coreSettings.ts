// The workbench's own settings, with VS Code's keys and defaults. Features add theirs with registerConfiguration
// in their own folders.

import { registerConfiguration } from '../../platform/configuration';

export function registerCoreSettings(): void {
  registerConfiguration({
    id: 'editor', title: 'Text Editor', order: 10, properties: {
      'editor.fontSize': { type: 'number', default: 14, minimum: 6, maximum: 100, common: true, order: 1, description: 'Controls the font size in pixels.' },
      'editor.fontFamily': { type: 'string', default: "Consolas, 'Courier New', monospace", common: true, order: 2, description: 'Controls the font family.' },
      'editor.fontLigatures': { type: 'boolean', default: false, order: 3, description: 'Enables font ligatures.' },
      'editor.lineHeight': { type: 'number', default: 0, minimum: 0, maximum: 150, order: 4, description: 'Controls the line height. 0 computes it from the font size.' },
      'editor.tabSize': { type: 'integer', default: 4, minimum: 1, maximum: 16, common: true, order: 5, description: 'The number of spaces a tab is equal to. Overridden by the file\'s content when Detect Indentation is on.' },
      'editor.insertSpaces': { type: 'boolean', default: true, common: true, order: 6, description: 'Insert spaces when pressing Tab.' },
      'editor.detectIndentation': { type: 'boolean', default: true, order: 7, description: 'Controls whether Tab Size and Insert Spaces are detected from the file\'s content.' },
      'editor.wordWrap': {
        type: 'string', default: 'off', enum: ['off', 'on', 'wordWrapColumn', 'bounded'], common: true, order: 8,
        enumDescriptions: ['Lines will never wrap.', 'Lines will wrap at the viewport width.', 'Lines will wrap at Word Wrap Column.', 'Lines will wrap at the minimum of viewport and Word Wrap Column.'],
        description: 'Controls how lines should wrap.',
      },
      'editor.wordWrapColumn': { type: 'integer', default: 80, minimum: 1, order: 9, description: 'Controls the wrapping column when Word Wrap is wordWrapColumn or bounded.' },
      'editor.lineNumbers': { type: 'string', default: 'on', enum: ['off', 'on', 'relative', 'interval'], order: 10, description: 'Controls the display of line numbers.' },
      'editor.minimap.enabled': { type: 'boolean', default: true, order: 11, description: 'Controls whether the minimap is shown.' },
      'editor.renderWhitespace': {
        type: 'string', default: 'selection', enum: ['none', 'boundary', 'selection', 'trailing', 'all'], common: true, order: 12,
        description: 'Controls how the editor renders whitespace characters.',
      },
      'editor.rulers': { type: 'array', items: { type: 'number' }, default: [], order: 13, description: 'Render vertical rulers after a certain number of monospace characters.' },
      'editor.cursorStyle': { type: 'string', default: 'line', enum: ['line', 'block', 'underline', 'line-thin', 'block-outline', 'underline-thin'], order: 14, description: 'Controls the cursor style.' },
      'editor.cursorBlinking': { type: 'string', default: 'blink', enum: ['blink', 'smooth', 'phase', 'expand', 'solid'], order: 15, description: 'Controls the cursor animation style.' },
      'editor.renderLineHighlight': { type: 'string', default: 'line', enum: ['none', 'gutter', 'line', 'all'], order: 16, description: 'Controls how the current line is highlighted.' },
      'editor.smoothScrolling': { type: 'boolean', default: false, order: 17, description: 'Controls whether the editor scrolls using an animation.' },
      'editor.mouseWheelZoom': { type: 'boolean', default: false, order: 18, description: 'Zoom the font with the mouse wheel while holding Ctrl.' },
      'editor.stickyScroll.enabled': { type: 'boolean', default: true, order: 19, description: 'Shows the nested current scopes at the top of the editor while scrolling.' },
      'editor.bracketPairColorization.enabled': { type: 'boolean', default: true, order: 20, description: 'Controls whether bracket pair colorization is enabled.' },
      'editor.guides.bracketPairs': { type: 'boolean', default: false, order: 21, description: 'Controls whether bracket pair guides are shown.' },
      'editor.folding': { type: 'boolean', default: true, order: 22, description: 'Controls whether the editor has code folding enabled.' },
      'editor.scrollBeyondLastLine': { type: 'boolean', default: true, order: 23, description: 'Controls whether the editor will scroll beyond the last line.' },
      'editor.autoClosingBrackets': { type: 'string', default: 'languageDefined', enum: ['always', 'languageDefined', 'beforeWhitespace', 'never'], order: 24, description: 'Controls whether the editor should automatically close brackets after the user adds an opening bracket.' },
      'editor.quickSuggestions': { type: 'boolean', default: true, order: 25, description: 'Controls whether suggestions should automatically show up while typing.' },
      'editor.links': { type: 'boolean', default: true, order: 26, description: 'Controls whether the editor should detect links and make them clickable.' },
      'editor.matchBrackets': { type: 'string', default: 'always', enum: ['always', 'near', 'never'], order: 27, description: 'Highlight matching brackets.' },
    },
  });

  registerConfiguration({
    id: 'workbench', title: 'Workbench', order: 20, properties: {
      'workbench.startupEditor': {
        type: 'string', default: 'welcomePage', enum: ['none', 'welcomePage'], order: 1,
        enumDescriptions: ['Start without an editor.', 'Open the Welcome page when no editors were open.'],
        description: 'Controls which editor is shown at startup, if none are restored from the previous session.',
      },
      'workbench.editor.enablePreview': { type: 'boolean', default: true, common: true, order: 2, description: 'Controls whether opened editors show as preview editors (italic tab), which are replaced by the next one opened until kept open.' },
      'workbench.editor.showTabs': { type: 'boolean', default: true, order: 3, description: 'Controls whether opened editors should show in tabs.' },
      'workbench.statusBar.visible': { type: 'boolean', default: true, order: 4, description: 'Controls the visibility of the status bar.' },
    },
  });

  registerConfiguration({
    id: 'window', title: 'Window', order: 25, properties: {
      'window.zoomLevel': { type: 'number', default: 0, minimum: -8, maximum: 8, common: true, order: 1, description: 'Adjust the zoom level of the window. Each step up or down is 20% larger or smaller.' },
    },
  });

  registerConfiguration({
    id: 'files', title: 'Files', order: 30, properties: {
      'files.autoSave': {
        type: 'string', default: 'off', enum: ['off', 'afterDelay', 'onFocusChange'], common: true, order: 1,
        enumDescriptions: ['An editor with changes is never saved automatically.', 'An editor with changes is saved after Auto Save Delay.', 'An editor with changes is saved when it loses focus.'],
        description: 'Controls auto save of editors that have unsaved changes.',
      },
      'files.autoSaveDelay': { type: 'number', default: 1000, minimum: 0, order: 2, description: 'Controls the delay in milliseconds after which an editor with unsaved changes is saved, with Auto Save afterDelay.' },
      'files.exclude': { type: 'array', items: { type: 'string' }, default: ['.git', 'node_modules', '.vs'], order: 3, description: 'Folder and file names the Explorer and quick open leave out.' },
      'files.trimTrailingWhitespace': { type: 'boolean', default: false, order: 4, description: 'When enabled, will trim trailing whitespace when saving a file.' },
      'files.insertFinalNewline': { type: 'boolean', default: false, order: 5, description: 'When enabled, insert a final new line at the end of the file when saving it.' },
      'files.eol': {
        type: 'string', default: 'auto', enum: ['auto', '\n', '\r\n'], order: 6,
        enumDescriptions: ['The operating system\'s line ending.', 'LF', 'CRLF'],
        description: 'The default end of line character for new files.',
      },
    },
  });

  registerConfiguration({
    id: 'explorer', title: 'Explorer', order: 35, properties: {
      'explorer.confirmDelete': { type: 'boolean', default: true, order: 1, description: 'Controls whether the Explorer asks for confirmation when deleting a file.' },
    },
  });

  registerConfiguration({
    id: 'terminal', title: 'Terminal', order: 40, properties: {
      'terminal.integrated.fontSize': { type: 'number', default: 14, minimum: 6, maximum: 100, common: true, order: 1, description: 'Controls the font size in pixels of the terminal.' },
      'terminal.integrated.fontFamily': { type: 'string', default: '', order: 2, description: 'Controls the font family of the terminal. Empty uses Editor: Font Family.' },
      'terminal.integrated.cursorBlinking': { type: 'boolean', default: true, order: 3, description: 'Controls whether the terminal cursor blinks.' },
      'terminal.integrated.cursorStyle': { type: 'string', default: 'block', enum: ['block', 'line', 'underline'], order: 4, description: 'Controls the style of terminal cursor.' },
      'terminal.integrated.scrollback': { type: 'integer', default: 1000, minimum: 0, maximum: 1000000, order: 5, description: 'Controls the maximum number of lines the terminal keeps in its buffer.' },
      'terminal.integrated.defaultProfile.windows': { type: 'string', default: '', order: 6, description: 'The terminal profile to use by default (its name, e.g. PowerShell, Command Prompt, Git Bash). Empty uses the first one found.' },
      'terminal.integrated.copyOnSelection': { type: 'boolean', default: false, order: 7, description: 'Controls whether text selected in the terminal will be copied to the clipboard.' },
    },
  });

  registerConfiguration({
    id: 'markdown', title: 'Markdown', order: 50, properties: {
      'markdown.preview.fontSize': { type: 'number', default: 14, minimum: 8, maximum: 40, order: 1, description: 'Controls the font size in pixels used in the Markdown preview.' },
      'markdown.preview.lineHeight': { type: 'number', default: 1.6, minimum: 1, maximum: 3, order: 2, description: 'Controls the line height used in the Markdown preview.' },
      'markdown.preview.breaks': { type: 'boolean', default: false, order: 3, description: 'Sets how line breaks are rendered in the Markdown preview: on renders a line break for every newline.' },
    },
  });
}
