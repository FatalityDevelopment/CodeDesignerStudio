// VS Code's own icon font (@vscode/codicons, CC BY 4.0): the workbench chrome uses it, so the shell looks like
// VS Code. Names are the codicon ids without the `codicon-` prefix (`files`, `search`, `debug-alt`, ...).

interface CodiconProps {
  name: string;
  className?: string;
  title?: string;
}

export function Codicon({ name, className, title }: CodiconProps) {
  return (
    <i aria-hidden={title ? undefined : true} title={title}
      className={`codicon codicon-${name}${className ? ` ${className}` : ''}`} />
  );
}
