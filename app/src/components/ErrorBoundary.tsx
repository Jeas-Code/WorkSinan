import { Component } from "react";
import type { ErrorInfo, ReactNode } from "react";
import { AlertTriangle, RefreshCw } from "lucide-react";

interface Props {
  children: ReactNode;
  scope?: string;
}

interface State {
  error: Error | null;
}

/**
 * 视图级与全局错误边界：捕获渲染期异常，防止单个页面出错导致整个桌面窗口白屏。
 */
export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error(`[ErrorBoundary:${this.props.scope ?? "app"}]`, error, info.componentStack);
  }

  private handleReset = () => {
    this.setState({ error: null });
  };

  render() {
    if (!this.state.error) return this.props.children;
    return (
      <div className="flex h-full items-center justify-center bg-slate-50 p-8">
        <div className="max-w-lg rounded-2xl border border-rose-200 bg-white p-8 text-center shadow-card">
          <AlertTriangle className="mx-auto mb-3 text-rose-500" size={34} />
          <h2 className="text-base font-semibold text-slate-900">
            {this.props.scope ? `「${this.props.scope}」页面渲染异常` : "页面渲染异常"}
          </h2>
          <p className="mt-2 break-words text-xs leading-5 text-slate-500">
            {this.state.error.message || "发生了未预期的界面错误，已隔离以避免影响其他模块。"}
          </p>
          <div className="mt-5 flex items-center justify-center gap-2">
            <button
              type="button"
              onClick={this.handleReset}
              className="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white transition hover:bg-indigo-500"
            >
              <RefreshCw size={13} /> 重试当前页面
            </button>
            <button
              type="button"
              onClick={() => window.location.reload()}
              className="rounded-lg border border-slate-200 bg-white px-4 py-2 text-xs font-medium text-slate-600 transition hover:bg-slate-50"
            >
              重新加载窗口
            </button>
          </div>
        </div>
      </div>
    );
  }
}
