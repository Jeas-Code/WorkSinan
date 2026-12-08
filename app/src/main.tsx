import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import QuickCaptureApp from "./views/QuickCaptureApp";
import "./index.css";

const params = new URLSearchParams(window.location.search);
const isQuickCapture = params.get("window") === "quick-capture";

if (isQuickCapture) {
  document.documentElement.style.background = "transparent";
  document.body.style.background = "transparent";
  document.body.style.overflow = "hidden";
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {isQuickCapture ? <QuickCaptureApp /> : <App />}
  </React.StrictMode>,
);
