import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@raystack/apsara/style-no-fonts.css";
import "./styles.css";
import "./globals.css";
import { App } from "./App";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
