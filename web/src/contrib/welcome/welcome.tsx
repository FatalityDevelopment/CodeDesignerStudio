// The Welcome editor, as VS Code's: what the app is, and shortcuts into the workbench. Opened on first start.

import { Codicon } from '../../base/Codicon';
import { executeCommand, registerCommand } from '../../platform/commands';
import { registerEditorType, registerMenuItem } from '../../platform/contributions';
import { keybindingFor } from '../../platform/keybindings';
import { getSetting } from '../../platform/configuration';
import * as editors from '../../workbench/editorService';
import type { EditorInput } from '../../workbench/editors';

export const WELCOME: EditorInput = { typeId: 'workbench.welcome', resource: 'welcome', title: 'Welcome', icon: 'home' };

function Link({ icon, label, command }: { icon: string; label: string; command: string }) {
  const key = keybindingFor(command);
  return (
    <li>
      <button className="welcome-link" onClick={() => void executeCommand(command)}>
        <Codicon name={icon} />
        <span>{label}</span>
        {key && <kbd>{key}</kbd>}
      </button>
    </li>
  );
}

function Welcome() {
  return (
    <div className="welcome">
      <div className="welcome-inner">
        <header>
          <h1>Code Designer</h1>
          <p className="welcome-subtitle">A PlayStation 2 debugger workbench for Ps2Emulator</p>
        </header>
        <section>
          <h2>Start</h2>
          <ul className="welcome-links">
            <Link icon="new-file" label="New File..." command="workbench.action.files.newUntitledFile" />
            <Link icon="go-to-file" label="Open File..." command="workbench.action.files.openFile" />
            <Link icon="folder-opened" label="Open Folder..." command="workbench.action.files.openFolder" />
            <Link icon="terminal" label="New Terminal" command="workbench.action.terminal.new" />
            <Link icon="symbol-misc" label="Show All Commands" command="workbench.action.showCommands" />
            <Link icon="settings-gear" label="Settings" command="workbench.action.openSettings" />
          </ul>
        </section>
        <section>
          <h2>Coming over from Code Designer</h2>
          <p className="welcome-note">
            Features move into this workbench one at a time, starting with the debugger and its memory regions,
            talking to Ps2Emulator's debug server directly.
          </p>
        </section>
      </div>
    </div>
  );
}

export function activateWelcome(): void {
  registerEditorType({ typeId: WELCOME.typeId, render: () => <Welcome /> });
  registerCommand({ id: 'workbench.action.openWelcome', title: 'Welcome', category: 'Help', run: () => editors.openEditor(WELCOME) });
  registerMenuItem({ menu: 'help', group: '1_welcome', order: 0, command: 'workbench.action.openWelcome' });
}

/** workbench.startupEditor: the Welcome page when no editors came back from the last session. */
export function openStartupEditor(): void {
  if (!editors.hasActiveEditor() && getSetting<string>('workbench.startupEditor') === 'welcomePage') { editors.openEditor(WELCOME); }
}
