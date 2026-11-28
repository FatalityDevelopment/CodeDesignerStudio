// Keeps one broken view or editor from taking the whole workbench down: it shows the error in its place.

import { Component, type ErrorInfo, type ReactNode } from 'react';

interface Props { name: string; children: ReactNode }
interface State { error: Error | null }

export class ViewBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error(`${this.props.name} failed`, error, info);
  }

  render() {
    if (this.state.error) {
      return (
        <div className="view-error" role="alert">
          <p>{this.props.name} could not be shown.</p>
          <pre>{this.state.error.message}</pre>
          <button className="button secondary" onClick={() => this.setState({ error: null })}>Try Again</button>
        </div>
      );
    }
    return this.props.children;
  }
}
