import React from "react";
import { createRoot } from "react-dom/client";

export function AppBootstrap() {
  return <div>SOP Studio Workbench Initializing...</div>;
}

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(
    <React.StrictMode>
      <AppBootstrap />
    </React.StrictMode>,
  );
}
