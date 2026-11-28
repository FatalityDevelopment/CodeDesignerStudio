// Every feature registers itself here, in order. A feature moved over from Code Designer becomes one more
// activate call.

import { setCommandErrorHandler } from '../platform/commands';
import { error } from '../platform/notifications';
import { activateExplorer } from './explorer/explorer';
import { activateKeybindingsEditor } from './keybindings/keybindingsEditor';
import { activateOutput } from './output/outputView';
import { activateTerminal } from './terminal/terminalView';
import { activateWelcome } from './welcome/welcome';
import { activateContainerCommands, activateWorkbenchActions } from './workbench/workbenchActions';

export function activateContributions(): void {
  setCommandErrorHandler((command, err) => error(`${command.title} failed: ${err instanceof Error ? err.message : String(err)}`));
  activateWorkbenchActions();
  activateExplorer();
  activateOutput();
  activateTerminal();
  activateKeybindingsEditor();
  activateWelcome();
  // After every container is registered.
  activateContainerCommands();
}
