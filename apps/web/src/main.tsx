import "@raystack/apsara/style-no-fonts.css";
import { Theme, Toast } from "@raystack/apsara";
import React from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router-dom";
import { AppShell } from "./App";
import "./tailwind.css";
import "./styles.css";

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(
    <React.StrictMode>
      <Theme value={{ appearance: "light", accentColor: "indigo", grayColor: "gray", radius: "medium" }}>
        <Toast.Provider position="top-center">
          <BrowserRouter>
            <AppShell />
          </BrowserRouter>
        </Toast.Provider>
      </Theme>
    </React.StrictMode>,
  );
}
