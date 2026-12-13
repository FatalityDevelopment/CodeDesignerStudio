// Every feature registers itself here, in order. A feature moved over from Code Designer becomes one more
// activate call.

import { setCommandErrorHandler } from '../platform/commands';
import { settingsJsonSchema, startSettings, userSettingsPath } from '../platform/configuration';
import { error, warn } from '../platform/notifications';
import { activateAccounts } from './accounts/accountsEditor';
import { activateChat } from './chat/chat';
import { activateCheats } from './cheats/cheatConverter';
import { activateConsole } from './console/console';
import { activateCds } from './console/cdsEditor';
import { activatePacks } from './packs/packs';
import { activatePresence } from './presence/presence';
import { followCapabilities } from './chat/claudeInfo';
import { activateDebugCommands } from './debugCommands/debugCommands';
import { activateCustomizations } from './customizations/customizationsEditor';
import { activateMcp } from './mcp/mcpEditor';
import { activateExplorer } from './explorer/explorer';
import { activateFiles } from './files/files';
import { loadMonaco } from './files/textFiles';
import { activateKeybindingsEditor } from './keybindings/keybindingsEditor';
import { activateMarkdown } from './markdown/markdownPreview';
import { activateNetwork } from './network/network';
import { activateOnline } from './online/online';
import { activateOutput } from './output/outputView';
import { registerCoreSettings } from './settings/coreSettings';
import { activateSettingsEditor } from './settings/settingsEditor';
import { activateTerminal } from './terminal/terminalView';
import { activateWelcome, openStartupEditor } from './welcome/welcome';
import { activateContainerCommands, activateWorkbenchActions } from './workbench/workbenchActions';
import { activateUiControl } from './uiControl/uiControl';
import { activateFollowAi } from './uiControl/followAi';

export function activateContributions(): void {
  setCommandErrorHandler((command, err) => error(`${command.title} failed: ${err instanceof Error ? err.message : String(err)}`));
  registerCoreSettings();
  activateWorkbenchActions();
  activateExplorer();
  activateFiles();
  activateMarkdown();
  activateOutput();
  activateTerminal();
  activateConsole();
  activateCds();
  activateNetwork();
  activateDebugCommands();
  activateOnline();
  activatePacks();
  activateCheats();
  activateChat();
  activateUiControl();
  activateFollowAi();
  activatePresence();
  activateAccounts();
  activateMcp();
  activateCustomizations();
  activateSettingsEditor();
  activateKeybindingsEditor();
  activateWelcome();
  // After every container is registered.
  activateContainerCommands();
  followCapabilities();

  // Settings load from settings.json (through the server); until then, defaults apply.
  void startSettings()
    .catch(() => warn('The Code Designer server is not running, so files, settings and terminals are unavailable. Start it with npm start in server/.'))
    .finally(openStartupEditor);
  // settings.json gets completions and checks for every registered setting once Monaco is loaded.
  void Promise.all([import('./files/monaco'), userSettingsPath(), loadMonaco()])
    .then(([m, path]) => m.setSettingsSchema(path, settingsJsonSchema()))
    .catch(() => {});
}
