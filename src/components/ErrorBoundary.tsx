import { Component, ReactNode } from 'react'

interface Props {
  children: ReactNode
}

interface State {
  error: Error | null
}

/** Catches render errors in a page so a crash shows a recoverable message
    instead of unmounting the entire app (a fully blank window). Remounted
    via key={page} in App, so navigating away automatically clears it. */
export default class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null }

  static getDerivedStateFromError(error: Error): State {
    return { error }
  }

  componentDidCatch(error: Error, info: { componentStack?: string | null }): void {
    console.error('Page crashed:', error, info.componentStack)
  }

  render(): ReactNode {
    if (!this.state.error) return this.props.children
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center">
        <div className="text-sm font-semibold">This page hit an error</div>
        <div className="max-w-md break-words text-[11px] text-ink-faint">
          {this.state.error.message}
        </div>
        <button
          onClick={() => this.setState({ error: null })}
          className="rounded-md border border-line bg-raised px-3 py-1.5 text-[13px] hover:border-line-strong"
        >
          Try again
        </button>
      </div>
    )
  }
}
