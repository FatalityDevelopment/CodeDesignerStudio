// The chat: a container in the secondary side bar (as VS Code's chat), its commands and its settings.

import { registerCommand } from '../../platform/commands';
import { registerConfiguration } from '../../platform/configuration';
import { registerView, registerViewContainer } from '../../platform/contributions';
import { confirm } from '../../platform/dialogs';
import { registerKeybinding } from '../../platform/keybindings';
import { showQuickPick } from '../../platform/quickInput';
import { layout, showAuxiliaryContainer, updateLayout } from '../../workbench/layout';
import { activeChatId, chatState, deleteChat, interrupt, listChats, newChat, openChat } from './chatService';
import { activateChatDiff } from './chatDiff';
import { askAboutCode, askAboutTerminalText, attachSelection, CODE_ACTIONS, inlineAsk, pickFileToAttach } from './chatContext';
import { activeCode } from '../files/files';
import { loadMonaco } from '../files/textFiles';
import { ChatView } from './chatView';
import { activateUsage } from './usageEditor';
import { packSettingsSection } from '../packs/manifest';

function when(ms: number): string {
  const minutes = Math.round((Date.now() - ms) / 60_000);
  if (minutes < 1) { return 'just now'; }
  if (minutes < 60) { return `${minutes} min ago`; }
  if (minutes < 24 * 60) { return `${Math.round(minutes / 60)} h ago`; }
  return new Date(ms).toLocaleDateString();
}

export function activateChat(): void {
  registerConfiguration({
    id: 'chat', title: 'Chat', order: 45, properties: {
      'chat.claude.account': {
        type: 'string', default: 'subscription', common: true, order: 1,
        description: 'Which account the chat uses: "subscription" (Claude Code\'s own sign-in), "claude:<id>" (a Claude account added in Accounts, each with its own sign-in) or "apiKey" (the Anthropic API key, billed per token). Pick and manage them in Accounts.',
      },
      'chat.claude.model': {
        type: 'string', default: 'default', order: 2,
        description: 'The model the chat uses: one Claude Code offers (the chat\'s model picker lists them with the exact model each runs, e.g. opus = claude-opus-5-5), or a full model name. default is Claude Code\'s own choice for your account.',
      },
      'chat.claude.agent': {
        type: 'string', default: '', order: 2.5,
        description: 'Run the chat as this Claude Code agent (Agents & Skills lists them). Empty runs plain Claude.',
      },
      'chat.claude.effort': {
        type: 'string', default: 'default', enum: ['default', 'low', 'medium', 'high', 'xhigh', 'max'], order: 3,
        description: 'How hard Claude thinks before answering: higher is more thorough and slower.',
      },
      'chat.claude.permissionMode': {
        type: 'string', default: 'ask', enum: ['ask', 'acceptEdits', 'auto', 'plan'], order: 4,
        enumDescriptions: [
          'Ask before editing files or running commands.',
          'Edit files without asking; still ask before running commands.',
          'Claude Code decides which actions are safe to run without asking.',
          'Only read and plan; change nothing.',
        ],
        description: 'What Claude may do without asking.',
      },
      'chat.claude.path': { type: 'string', default: '', order: 5, description: 'Path to the Claude Code executable (claude.exe). Empty finds it on PATH or where its installers put it.' },
      'chat.disabledTools': {
        type: 'array', items: { type: 'string' }, default: [], order: 5.5,
        description: "Tools Claude may not use in new chats (set by the chat's tools picker): built-in tool names such as Bash or WebFetch, or MCP tools as mcp__server__tool.",
      },
      'chat.disabledMcpServers': {
        type: 'array', items: { type: 'string' }, default: [], order: 6,
        description: "MCP servers kept out of the chat, by name (set by the MCP Servers page's In chat switches): their tools are not sent, which saves tokens. Code Designer's own (studio, ps2emulator, ndsemulator) are not started at all.",
      },
    },
  });
  registerConfiguration({
    id: 'ps2Emulator', title: 'Ps2Emulator', order: 15, parent: packSettingsSection('ps2'), properties: {
      'ps2Emulator.path': { type: 'string', default: '', common: true, order: 1, description: 'Path to Ps2Emulator (ps2.exe).' },
      'ps2Emulator.debugServer': { type: 'string', default: '127.0.0.1:28100', order: 2, description: 'Address of Ps2Emulator\'s debug server (ps2 … --debug-server).' },
      'ps2Emulator.bios': { type: 'string', default: '', common: true, order: 3, description: 'The PS2 BIOS image the launch configurations start (scphNNNNN.bin). Never shipped with Code Designer: use your own dump.' },
      'ps2Emulator.nvram': { type: 'string', default: '', order: 4, description: 'The NVRAM file beside the BIOS (scphNNNNN.nvm). Empty: Ps2Emulator uses its own.' },
      'ps2Emulator.memoryCard1': { type: 'string', default: '', common: true, order: 4.1, description: 'The memory card in slot 1 when Studio starts Ps2Emulator (--memcard): a card image (.ps2) or a folder of saves, as PCSX2\'s folder memory cards. Created blank if missing; saved when the emulator stops. Empty: the slot starts empty (a console workspace\'s cards still go in).' },
      'ps2Emulator.memoryCard2': { type: 'string', default: '', order: 4.2, description: 'The memory card in slot 2 (--memcard2): a card image or a folder of saves, as for slot 1.' },
      'ps2Emulator.fastBoot': { type: 'boolean', default: true, common: true, order: 4.5, description: 'Skip the BIOS logo and browser when Studio starts a game disc (--fast-boot): the BIOS boots its kernels, then the game starts where it would start the browser, with the console\'s language and region settings from NVRAM. Off: the full BIOS boot, as on a console.' },
      'ps2Emulator.renderer': { type: 'string', default: 'auto', enum: ['auto', 'gpu', 'cpu'], enumDescriptions: ['Automatic: the GPU renderer when a Vulkan device can run it, else the software renderer.', 'The GPU renderer (Vulkan compute), falling back to the software renderer without a usable device.', 'The software renderer on the CPU: slower, but the reference, and independent of the graphics card and its driver.'], order: 4.6, description: 'How Ps2Emulator draws the PS2\'s graphics (--renderer). Takes effect at the next start.' },
      'ps2Emulator.gpu': { type: 'string', default: '', order: 4.7, description: 'The graphics card the GPU renderer uses (--gpu): part of its name, any case, e.g. Radeon, GeForce or Intel; `ps2 gpus` lists the cards Ps2Emulator sees. Empty: automatic (an integrated GPU before a dedicated one). A name no card here has falls back to automatic. Takes effect at the next start.' },
      'ps2Emulator.network': { type: 'boolean', default: false, common: true, order: 5, description: 'Plug in the network adapter (DEV9) when Studio starts Ps2Emulator (--network): games go online through its built-in NAT. Takes effect at the next start.' },
      'ps2Emulator.online': { type: 'boolean', default: false, common: true, order: 5.5, description: 'Run the private online servers (DNAS, and the Medius servers SOCOM II and other games use) inside Ps2Emulator when Studio starts it (--online, which plugs in the network adapter too): the console finds them where it found Sony\'s. Their settings are under PS2 Online, their log is the PS2 Online output channel, and their state the Online Servers screen (Run > Online Servers). Takes effect at the next start.' },
      'ps2Emulator.hdd': { type: 'string', default: '', common: true, order: 6, description: 'A hard disk image (a raw image, as PCSX2\'s DEV9hdd.raw) for the network adapter\'s hard disk (--hdd). Empty: no hard disk. Console Setup > Memory Cards & Storage creates one while the emulator runs.' },
    },
  });

  registerViewContainer({ id: 'chat', title: 'Chat', icon: 'comment-discussion', location: 'auxiliarybar', order: 0 });
  registerView({
    id: 'workbench.panel.chat', containerId: 'chat', order: 0,
    get name() { const s = chatState(); return s && s.title !== 'New Chat' ? s.title : 'Chat'; },
    render: () => <ChatView />,
    actions: [
      { command: 'workbench.action.chat.newChat', icon: 'add', title: 'New Chat' },
      { command: 'workbench.action.chat.history', icon: 'history', title: 'Show Chats...' },
      { command: 'workbench.action.chat.usage', icon: 'dashboard', title: 'Token Usage' },
      { command: 'workbench.action.chat.customizations', icon: 'hubot', title: 'Agents & Skills' },
      { command: 'workbench.mcp.listServer', icon: 'plug', title: 'MCP Servers' },
      { command: 'workbench.action.openAccounts', icon: 'account', title: 'Accounts' },
    ],
  });

  registerCommand({
    id: 'workbench.action.chat.open', title: 'Open Chat', category: 'Chat',
    run: () => {
      const l = layout();
      if (l.auxiliaryBarVisible && l.auxiliaryBarContainer === 'chat') { updateLayout({ auxiliaryBarVisible: false }); return; }
      showAuxiliaryContainer('chat');
      setTimeout(() => document.querySelector<HTMLTextAreaElement>('.chat-input')?.focus(), 0);
    },
  });
  registerCommand({
    id: 'workbench.action.chat.show', title: 'Show Chat', category: 'Chat', hidden: true,
    run: () => { showAuxiliaryContainer('chat'); },
  });
  registerCommand({ id: 'workbench.action.chat.attachFile', title: 'Add File to Chat...', category: 'Chat', run: () => { showAuxiliaryContainer('chat'); pickFileToAttach(); } });
  registerCommand({
    id: 'workbench.action.chat.attachSelection', title: 'Add Selection to Chat', category: 'Chat', enabled: () => !!activeCode(),
    run: () => { showAuxiliaryContainer('chat'); attachSelection(); },
  });
  registerCommand({ id: 'chat.inlineAsk', title: 'Ask Claude about This Code...', category: 'Chat', enabled: () => !!activeCode(), run: inlineAsk });
  for (const a of CODE_ACTIONS) {
    registerCommand({ id: a.id, title: `${a.title} This Code`, category: 'Claude', enabled: () => !!activeCode(), run: () => askAboutCode(a.prompt) });
  }
  registerCommand({
    id: 'chat.terminal.askAboutSelection', title: 'Ask Claude about Terminal Selection', category: 'Chat', hidden: true,
    run: arg => askAboutTerminalText(typeof arg === 'string' ? arg : ''),
  });
  registerCommand({ id: 'workbench.action.chat.newChat', title: 'New Chat', category: 'Chat', run: () => { showAuxiliaryContainer('chat'); newChat(); } });
  registerCommand({ id: 'workbench.action.chat.stop', title: 'Stop', category: 'Chat', enabled: () => !!chatState()?.busy, run: interrupt });
  registerCommand({
    id: 'workbench.action.chat.history', title: 'Show Chats...', category: 'Chat',
    run: async () => {
      const chats = await listChats();
      const picked = await showQuickPick(chats.map(c => ({
        label: c.title, description: when(c.updated), icon: c.id === activeChatId() ? 'comment-discussion' : 'comment', data: c.id,
      })), chats.length ? 'Select a chat' : 'No saved chats yet');
      if (picked) { showAuxiliaryContainer('chat'); openChat(picked.data as string); }
    },
  });
  registerCommand({
    id: 'workbench.action.chat.delete', title: 'Delete This Chat', category: 'Chat',
    run: async () => {
      if (await confirm(`Delete the chat '${chatState()?.title ?? 'New Chat'}'?`, 'Its messages are removed from this machine.', 'Delete')) {
        await deleteChat(activeChatId());
      }
    },
  });
  registerKeybinding({ key: 'ctrl+alt+i', command: 'workbench.action.chat.open' });
  activateChatDiff();
  activateUsage();
  void loadMonaco().then(addEditorActions).catch(() => {});
}

/** Claude's actions in every code editor's context menu, and Ctrl+I, as VS Code's Copilot editor actions. */
function addEditorActions(monaco: typeof import('monaco-editor')): void {
  monaco.editor.onDidCreateEditor(created => {
    // Code editors are standalone editors (with addAction); read-only ones (a diff's original side) get none.
    const editor = created as import('monaco-editor').editor.IStandaloneCodeEditor;
    queueMicrotask(() => {
      if (typeof editor.addAction !== 'function' || editor.getOption(monaco.editor.EditorOption.readOnly)) { return; }
      editor.addAction({
        id: 'chat.inlineAsk', label: 'Claude: Ask about This Code...', keybindings: [monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyI],
        contextMenuGroupId: '0_claude', contextMenuOrder: 0, run: () => void inlineAsk(),
      });
      CODE_ACTIONS.forEach((a, i) => editor.addAction({
        id: a.id, label: `Claude: ${a.title}`, contextMenuGroupId: '0_claude', contextMenuOrder: i + 1, run: () => askAboutCode(a.prompt),
      }));
      editor.addAction({
        id: 'chat.attachSelection', label: 'Claude: Add Selection to Chat', contextMenuGroupId: '0_claude', contextMenuOrder: 9,
        run: () => { showAuxiliaryContainer('chat'); attachSelection(); },
      });
    });
  });
}
