import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '@vscode/codicons/dist/codicon.css';
import './styles/theme.css';
import './styles/workbench.css';
import './styles/editors.css';
import './styles/chat.css';
import './styles/mcp.css';
import './styles/console.css';
import './styles/network.css';
import './styles/online.css';
import { activateContributions } from './contrib';
import { Workbench } from './workbench/Workbench';

// Features register their views, editors and commands before the first render.
activateContributions();

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <Workbench />
  </StrictMode>,
);
