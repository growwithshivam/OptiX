import { Component, type ErrorInfo, type ReactNode } from "react";

/** Contains a crash to one part of the screen. The error goes to the console for developers, never to the page. */
export class ErrorBoundary extends Component<{ what: string; children: ReactNode }, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error(`Crash while showing ${this.props.what}`, error, info.componentStack);
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div role="alert" className="panel space-y-3 p-5">
        <p className="font-semibold">Something went wrong showing {this.props.what}.</p>
        <p className="hint">The rest of the app still works. Your data is not affected.</p>
        <button type="button" className="btn-secondary btn-sm" onClick={() => this.setState({ failed: false })}>
          Try again
        </button>
      </div>
    );
  }
}
